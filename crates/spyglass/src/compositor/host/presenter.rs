use std::time::{Duration, Instant};
use std::{ffi::c_void, sync::Arc};

use imgui::MouseButton;
use imgui_glow_renderer::AutoRenderer;
use rgb::Rgba;
use smithay::backend::egl::EGLDevice;
use smithay::backend::egl::display::EGLDisplayHandle;
use smithay::backend::egl::native::{EGLNativeDisplay, EGLNativeSurface, EGLPlatform};
use smithay::backend::egl::{EGLContext, EGLDisplay, EGLError, EGLSurface, ffi, wrap_egl_call_ptr};
use smithay::backend::renderer::gles::GlesTarget;
use smithay::backend::renderer::glow::GlowRenderer;
use smithay::backend::renderer::{Bind, Color32F, Frame, Renderer};
use smithay::egl_platform;
use smithay::utils::{Logical, Point, Rectangle, Scale, Size, Transform};
use wayland_client::{Connection, Proxy, protocol::wl_surface::WlSurface};
use wayland_egl::WlEglSurface;

use crate::compositor::{APP_ID, colour::premultiply};
use crate::error::SpyglassError;

#[derive(Default)]
pub struct ImguiInputState {
    pub pos: Option<Point<f64, Logical>>,
    pub buttons: Vec<(
        // button key code
        u32,
        // is pressed or released
        bool,
    )>,
    pub scroll: (f32, f32),
}

pub struct HostPresenter {
    pub egl_surface: EGLSurface,
    pub renderer: GlowRenderer,
    // glow_context: glow::Context,
    /// device the renderer allocates on
    pub(crate) main_device: Option<u64>,

    imgui_context: imgui::Context,
    imgui_renderer: imgui_glow_renderer::AutoRenderer,

    // used to derive delta time
    last_frame: Instant,

    pub(crate) state: ImguiInputState,
}

impl HostPresenter {
    pub fn new(surface: &WlSurface, connection: &Connection) -> Result<Self, SpyglassError> {
        let egl_window = WlEglSurface::new(surface.id(), 1, 1)?;

        let wl_display = connection.backend().display_ptr().cast();
        let egl_display = unsafe { EGLDisplay::new(WaylandNativeDisplay(wl_display))? };

        let context = EGLContext::new_with_config(
            &egl_display,
            smithay::backend::egl::context::GlAttributes {
                version: (2, 0),
                profile: None,
                debug: false,
                vsync: false,
            },
            smithay::backend::egl::context::PixelFormatRequirements::_8_bit(),
        )?;
        let egl_surface = unsafe {
            EGLSurface::new(
                &egl_display,
                context.pixel_format().unwrap(),
                context.config_id(),
                WlEglWindow(egl_window),
            )?
        };

        // the device dmabufs must be allocated on for multigpu systems
        let main_device = EGLDevice::device_for_display(&egl_display)
            .ok()
            .and_then(|device| device.try_get_render_node().ok().flatten())
            .map(|node| node.dev_id());

        let renderer = unsafe { GlowRenderer::new(context)? };

        // `GlowRenderer::new` unbinds the EGL context? To construct `glow::Context` we
        // need to re-bind it
        unsafe {
            renderer
                .egl_context()
                .make_current_with_surface(&egl_surface)?;
        }

        let glow_context = unsafe {
            glow::Context::from_loader_function(|s| {
                smithay::backend::egl::get_proc_address(s).cast()
            })
        };

        let mut imgui_context = imgui::Context::create();
        imgui_context.set_ini_filename(None);

        let imgui_renderer = AutoRenderer::new(glow_context, &mut imgui_context)?;

        Ok(Self {
            // glow_context,
            egl_surface,
            renderer,
            main_device,
            imgui_context,
            imgui_renderer,
            last_frame: Instant::now(),
            state: ImguiInputState::default(),
        })
    }

    pub fn resize(&self, width: i32, height: i32) {
        self.egl_surface.resize(width, height, 0, 0);
    }

    pub fn get_set_delta_time(&mut self) -> Duration {
        let last = self.last_frame;
        self.last_frame = Instant::now();

        self.last_frame.duration_since(last)
    }

    /// Gets & Sets the restored timestamp and will affect deltatime
    /// Consumes the current input state
    fn update_imgui_io(&mut self, size: Size<f64, Logical>) {
        let dt = self.get_set_delta_time();

        let io = self.imgui_context.io_mut();
        io.display_size = [size.w as f32, size.h as f32];
        io.display_framebuffer_scale = [1.0, 1.0];
        io.delta_time = dt.as_secs_f32();

        match self.state.pos {
            Some(point) => io.add_mouse_pos_event([point.x as f32, point.y as f32]),
            // unavailable sentinel
            None => io.add_mouse_pos_event([f32::MAX, f32::MAX]),
        }

        for (button, down) in self.state.buttons.drain(..) {
            let button = match button {
                input_event_codes::BTN_LEFT!() => MouseButton::Left,
                input_event_codes::BTN_RIGHT!() => MouseButton::Right,
                input_event_codes::BTN_MIDDLE!() => MouseButton::Middle,
                input_event_codes::BTN_SIDE!() => MouseButton::Extra1,
                input_event_codes::BTN_EXTRA!() => MouseButton::Extra2,
                // eat unknown value
                _ => continue,
            };

            io.add_mouse_button_event(button, down);
        }

        io.add_mouse_wheel_event(self.state.scroll.into());
        self.state.scroll = (0.0, 0.0);
    }

    #[expect(clippy::cast_possible_truncation)]
    pub(crate) fn draw(
        &mut self,
        size: Size<i32, Logical>,
        bg_colour: Rgba<u8>,
        draw: impl FnOnce(&mut GlowRenderer, &mut GlesTarget),
    ) -> Result<(), SpyglassError> {
        self.update_imgui_io(size.to_f64());

        let size = size.to_physical(Scale::from(1));

        let mut target = self.renderer.bind(&mut self.egl_surface)?;

        {
            let mut frame = self.renderer.render(&mut target, size, Transform::Normal)?;
            frame.clear(to_color(bg_colour), &[Rectangle::from_size(size)])?;
            drop(frame.finish()?);
        }

        draw(&mut self.renderer, &mut target);

        let draw_data = {
            let ui = self.imgui_context.new_frame();
            ui.window("hello world")
                .size([300.0, 100.0], imgui::Condition::FirstUseEver)
                .build(|| {
                    ui.text("hii");
                });

            self.imgui_context.render()
        };

        self.imgui_renderer
            .render(draw_data)
            .map_err(SpyglassError::ImguiRenderError)?;

        drop(target);

        self.egl_surface.swap_buffers(None)?;

        Ok(())
    }
}

struct WaylandNativeDisplay(*mut c_void);

unsafe impl Send for WaylandNativeDisplay {}

impl EGLNativeDisplay for WaylandNativeDisplay {
    fn supported_platforms(&self) -> Vec<EGLPlatform<'_>> {
        vec![
            // see: https://www.khronos.org/registry/EGL/extensions/KHR/EGL_KHR_platform_wayland.txt
            egl_platform!(PLATFORM_WAYLAND_KHR, self.0, &["EGL_KHR_platform_wayland"]),
            // see: https://www.khronos.org/registry/EGL/extensions/EXT/EGL_EXT_platform_wayland.txt
            egl_platform!(PLATFORM_WAYLAND_EXT, self.0, &["EGL_EXT_platform_wayland"]),
        ]
    }
}

struct WlEglWindow(WlEglSurface);

unsafe impl EGLNativeSurface for WlEglWindow {
    unsafe fn create(
        &self,
        display: &Arc<EGLDisplayHandle>,
        config_id: ffi::egl::types::EGLConfig,
    ) -> Result<*const c_void, EGLError> {
        // Same surface attributes as Smithay's winit backend.
        static ATTRIBUTES: [ffi::EGLint; 3] = [
            ffi::egl::RENDER_BUFFER.cast_signed(),
            ffi::egl::BACK_BUFFER.cast_signed(),
            ffi::egl::NONE.cast_signed(),
        ];

        wrap_egl_call_ptr(|| unsafe {
            ffi::egl::CreatePlatformWindowSurfaceEXT(
                display.handle,
                config_id,
                self.0.ptr().cast_mut(),
                ATTRIBUTES.as_ptr(),
            )
        })
    }

    fn resize(&self, width: i32, height: i32, dx: i32, dy: i32) -> bool {
        self.0.resize(width, height, dx, dy);
        true
    }

    fn identifier(&self) -> Option<String> {
        Some(APP_ID.to_string())
    }
}

fn to_color(colour: Rgba<u8>) -> Color32F {
    let colour = premultiply(colour);

    Color32F::new(
        f32::from(colour.r) / 255.0,
        f32::from(colour.g) / 255.0,
        f32::from(colour.b) / 255.0,
        f32::from(colour.a) / 255.0,
    )
}
