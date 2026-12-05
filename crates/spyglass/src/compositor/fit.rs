use smithay::utils::{Logical, Physical, Point, Rectangle, Size};

pub struct Fit<T> {
    pub dst: Rectangle<i32, Physical>,

    guest: Size<f64, T>,
}

impl<T> Fit<T> {
    /// Takes the host size and the guest's size, and centres the guest scaled to fit inside the
    /// host
    #[expect(clippy::cast_possible_truncation)]
    pub fn translate_size(host: Size<i32, T>, guest: Size<i32, T>) -> Self {
        let (ow, oh, iw, ih) = (
            i64::from(host.w),
            i64::from(host.h),
            i64::from(guest.w),
            i64::from(guest.h),
        );

        let (w, h) = if ow * ih <= oh * iw {
            // width-limited
            (ow, (ih * ow + iw / 2) / iw)
        } else {
            // height-limited
            ((iw * oh + ih / 2) / ih, oh)
        };

        Self {
            dst: Rectangle::<i32, Physical>::new(
                Point::new(((ow - w) / 2) as i32, ((oh - h) / 2) as i32),
                Size::new(w as i32, h as i32),
            ),
            guest: guest.to_f64(),
        }
    }

    /// Translate host-local pointer motion to guest local motion
    ///
    /// Returns None if the motion lies in the letterboxing
    pub fn host_motion_to_guest(&self, motion: Point<f64, Logical>) -> Option<Point<f64, Logical>> {
        let dst = self.dst.to_f64();

        let u = (motion.x - dst.loc.x) * (self.guest.w / dst.size.w);
        let v = (motion.y - dst.loc.y) * (self.guest.h / dst.size.h);

        // outside of the guest, aka inside a letterboxing bar, so just ignore
        if !((0.0..self.guest.w).contains(&u)) || !((0.0..self.guest.h).contains(&v)) {
            return None;
        }

        Some(Point::new(u, v))
    }

    pub(crate) fn guest_motion_to_guest(&self, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        let dst = self.dst.to_f64();

        let u = pos.x.clamp(0.0, self.guest.w);
        let v = pos.y.clamp(0.0, self.guest.h);

        Point::from((
            dst.loc.x + u * dst.size.w / self.guest.w,
            dst.loc.y + v * dst.size.h / self.guest.h,
        ))
    }
}
