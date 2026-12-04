use std::rc::Rc;
use std::{fmt::Display, path::PathBuf, sync::Mutex};

use miette::{Context, IntoDiagnostic, LabeledSpan, NamedSource, SourceCode};
use tracing::{info, instrument};
use wasmtime::{
    Engine, Store,
    component::{Component, HasSelf, Instance, Linker, TypedFunc},
};
use wasmtime_wasi::{FsPerms, ResourceTable, WasiCtx, WasiCtxView, WasiView};

use crate::{cli::ConfigPlugin, error::SpyglassError, xkb_state::XkbState};

wasmtime::component::bindgen!({
    world: "backend",
    path: "../../wit",
});

pub struct ConfigEngine {
    _instance: Instance,
    store: Store<ConfigEngineState>,
    pub(crate) initial: Initial,
    tick_func: TypedFunc<(), (Result<(), String>,)>,

    pub(crate) on_key_pressed_func: TypedFunc<
        (spyglass::config::types::Binding,),
        (Result<bool, spyglass::config::types::DiagnosticTree>,),
    >,
    pub(crate) on_key_released_func: TypedFunc<
        (spyglass::config::types::Binding,),
        (Result<bool, spyglass::config::types::DiagnosticTree>,),
    >,

    pub(crate) xkb_state: Rc<Mutex<XkbState>>,
}

struct ConfigEngineState {
    ctx: WasiCtx,
    table: ResourceTable,
}

impl WasiView for ConfigEngineState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.ctx,
            table: &mut self.table,
        }
    }
}

impl spyglass::config::types::Host for ConfigEngineState {}

impl spyglass::config::host::Host for ConfigEngineState {
    fn log(&mut self, msg: String) {
        info!("backend: {msg}");
    }

    fn deserialize_binding(
        &mut self,
        s: wasmtime::component::__internal::String,
    ) -> Result<spyglass::config::host::Binding, wasmtime::component::__internal::String> {
        Binding::deserialize_binding(&s)
    }

    fn serialize_binding(
        &mut self,
        b: spyglass::config::host::Binding,
    ) -> wasmtime::component::__internal::String {
        b.to_string()
    }
}

/// A miette diagnostic converted from the wasm's `diagnostic-tree`.
///
/// Because wit does not have recursive types, we allocate an area.
#[derive(Debug)]
pub struct WitDiagnostic {
    diagnostic: Diagnostic,
    related: Vec<Self>,
    source: Option<NamedSource<String>>,
}

impl WitDiagnostic {
    fn new(tree: DiagnosticTree) -> Self {
        let mut arena: Vec<_> = tree
            .diagnostics
            .into_iter()
            .map(Self::from_record)
            .map(Some)
            .collect();

        Self::resolve(&mut arena, tree.top_level as usize)
    }

    fn from_record(diagnostic: Diagnostic) -> Self {
        let source = diagnostic
            .source_name
            .clone()
            .zip(diagnostic.source_text.clone())
            .map(|(name, text)| NamedSource::new(name, text));

        Self {
            diagnostic,
            related: Vec::new(),
            source,
        }
    }

    /// Recursively resolves a node and its `related` diagnostics out of the arena, by index.
    fn resolve(arena: &mut [Option<Self>], index: usize) -> Self {
        let Self {
            diagnostic, source, ..
        } = arena[index]
            .take()
            .expect("diagnostic tree to contain its stated indexes");

        let related = diagnostic
            .related
            .iter()
            .map(|&index| Self::resolve(arena, index as usize))
            .collect();

        Self {
            diagnostic,
            related,
            source,
        }
    }
}

impl miette::Diagnostic for WitDiagnostic {
    fn code<'a>(&'a self) -> Option<Box<dyn Display + 'a>> {
        self.diagnostic
            .code
            .as_ref()
            .map(|c| Box::new(c) as Box<dyn Display>)
    }
    fn help<'a>(&'a self) -> Option<Box<dyn Display + 'a>> {
        self.diagnostic
            .help
            .as_ref()
            .map(|h| Box::new(h) as Box<dyn Display>)
    }
    fn url<'a>(&'a self) -> Option<Box<dyn Display + 'a>> {
        self.diagnostic
            .url
            .as_ref()
            .map(|u| Box::new(u) as Box<dyn Display>)
    }
    fn severity(&self) -> Option<miette::Severity> {
        self.diagnostic.severity.map(|severity| match severity {
            Severity::Advice => miette::Severity::Advice,
            Severity::Warning => miette::Severity::Warning,
            Severity::Error => miette::Severity::Error,
        })
    }
    fn source_code(&self) -> Option<&dyn SourceCode> {
        self.source.as_ref().map(|src| src as &dyn SourceCode)
    }
    fn labels(&self) -> Option<Box<dyn Iterator<Item = LabeledSpan> + '_>> {
        let labels = self.diagnostic.labels.as_slice();
        if labels.is_empty() {
            return None;
        }

        Some(Box::new(labels.iter().map(|label| {
            LabeledSpan::new(
                label.text.clone(),
                label.offset as usize,
                label.len as usize,
            )
        })))
    }
    fn related<'a>(&'a self) -> Option<Box<dyn Iterator<Item = &'a dyn miette::Diagnostic> + 'a>> {
        if self.related.is_empty() {
            return None;
        }

        Some(Box::new(
            self.related.iter().map(|d| d as &dyn miette::Diagnostic),
        ))
    }
}

impl std::fmt::Display for WitDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.diagnostic.message)
    }
}

impl std::error::Error for WitDiagnostic {}

impl ConfigEngine {
    #[instrument(ret)]
    pub(crate) fn resolve_config_plugin(
        plugin: ConfigPlugin,
    ) -> miette::Result<PathBuf, SpyglassError> {
        match plugin {
            ConfigPlugin::Custom(str) => Ok(PathBuf::from(str)),
            ConfigPlugin::BuiltinKdl => unimplemented!("builtin paths are not implemented yet :("),
        }
    }

    #[instrument(ret)]
    pub(crate) fn get_ensure_user_config_directory() -> miette::Result<PathBuf> {
        let xdg_dirs = xdg::BaseDirectories::with_prefix("spyglass");
        let config_dir = xdg_dirs
            .get_config_home()
            .ok_or_else(|| miette::miette!("could not get HOME"))?;
        std::fs::create_dir_all(&config_dir)
            .into_diagnostic()
            .wrap_err("creating config directory")?;

        Ok(config_dir)
    }

    #[instrument()]
    pub(crate) fn new(plugin: ConfigPlugin) -> miette::Result<Self, SpyglassError> {
        let engine = Engine::default();

        let component = Component::from_file(&engine, Self::resolve_config_plugin(plugin)?)
            .map_err(SpyglassError::WasmError)?;
        let mut linker = Linker::<ConfigEngineState>::new(&engine);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker).map_err(SpyglassError::WasmError)?;

        Backend::add_to_linker::<_, HasSelf<_>>(&mut linker, |state: &mut ConfigEngineState| state)
            .map_err(SpyglassError::WasmError)?;

        let mut builder = WasiCtx::builder();

        builder
            .preopened_dir(
                Self::get_ensure_user_config_directory().expect("could not get HOME"),
                "/config",
                FsPerms::ReadWrite,
            )
            .map_err(SpyglassError::WasmError)?;

        let mut store = Store::new(
            &engine,
            ConfigEngineState {
                ctx: builder.build(),
                table: ResourceTable::new(),
            },
        );

        let instance = linker
            .instantiate(&mut store, &component)
            .map_err(SpyglassError::WasmError)?;

        let tick_func: TypedFunc<(), (Result<(), String>,)> = instance
            .get_typed_func(&mut store, "tick")
            .map_err(SpyglassError::WasmError)?;

        let init_func: TypedFunc<
            (),
            (Result<spyglass::config::types::Initial, spyglass::config::types::DiagnosticTree>,),
        > = instance
            .get_typed_func(&mut store, "init")
            .map_err(SpyglassError::WasmError)?;

        let on_key_pressed_func: TypedFunc<_, _> = instance
            .get_typed_func(&mut store, "on-key-pressed")
            .map_err(SpyglassError::WasmError)?;

        let on_key_released_func: TypedFunc<_, _> = instance
            .get_typed_func(&mut store, "on-key-released")
            .map_err(SpyglassError::WasmError)?;

        let result = init_func
            .call(&mut store, ())
            .map_err(SpyglassError::WasmError)?
            .0
            .map_err(WitDiagnostic::new)
            .map_err(Box::new)?;

        info!(init_ret = ?result);

        Ok(Self {
            _instance: instance,
            store,
            tick_func,
            initial: result,
            xkb_state: Rc::new(Mutex::new(XkbState::new())),
            on_key_pressed_func,
            on_key_released_func,
        })
    }

    pub(crate) fn on_key_pressed(
        &mut self,
        binding: spyglass::config::types::Binding,
    ) -> miette::Result<bool, SpyglassError> {
        Ok(self
            .on_key_pressed_func
            .call(&mut self.store, (binding,))
            .map_err(SpyglassError::CallingWasmFuncError)?
            .0
            .map_err(WitDiagnostic::new)
            .map_err(Box::new)?)
    }

    pub(crate) fn on_key_released(
        &mut self,
        binding: spyglass::config::types::Binding,
    ) -> miette::Result<bool, SpyglassError> {
        Ok(self
            .on_key_released_func
            .call(&mut self.store, (binding,))
            .map_err(SpyglassError::CallingWasmFuncError)?
            .0
            .map_err(WitDiagnostic::new)
            .map_err(Box::new)?)
    }

    pub(crate) fn tick(
        &mut self,
    ) -> Result<(std::result::Result<(), std::string::String>,), wasmtime::Error> {
        self.tick_func.call(&mut self.store, ())
    }
}
