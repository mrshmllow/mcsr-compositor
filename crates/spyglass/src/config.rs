use std::rc::Rc;
use std::{fmt::Display, path::PathBuf, sync::Mutex};

use miette::{Context, IntoDiagnostic, LabeledSpan, NamedSource, SourceCode};
use tracing::{info, instrument};
use wasmtime::Precompiled;
use wasmtime::component::{HasSelf, ResourceAny};
use wasmtime::{
    Engine, Store,
    component::{Component, Linker},
};
use wasmtime_wasi::{FsPerms, ResourceTable, WasiCtx, WasiCtxView, WasiView};

use crate::config::spyglass::config::types::{
    Binding, Diagnostic, DiagnosticTree, Initial, Severity,
};
use crate::{cli::ConfigPlugin, error::SpyglassError, xkb_state::XkbState};

static BUILTIN_KDL_CWASM: &[u8] = include_bytes!(env!("SPYGLASS_KDL_CWASM"));

wasmtime::component::bindgen!({
    world: "backend",
    path: "../../wit",
});

pub struct ConfigEngine {
    store: Store<ConfigEngineState>,
    engine: ResourceAny,
    bindings: Backend,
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

impl spyglass::config::types::Host for ConfigEngineState {}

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
        let engine = Engine::new(&wasm_config::wasm_config())?;

        let component = match plugin {
            ConfigPlugin::Custom(path) => {
                Component::from_file(&engine, path).map_err(SpyglassError::WasmError)?
            }
            ConfigPlugin::BuiltinKdl => {
                debug_assert!(matches!(
                    Engine::detect_precompiled(BUILTIN_KDL_CWASM),
                    Some(Precompiled::Component)
                ));

                unsafe { Component::deserialize(&engine, BUILTIN_KDL_CWASM)? }
            }
        };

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

        let bindings = Backend::instantiate(&mut store, &component, &linker)?;

        let engine = bindings
            .spyglass_config_plugin()
            .engine()
            .call_constructor(&mut store)?
            .map_err(WitDiagnostic::new)
            .map_err(Box::new)?;

        Ok(Self {
            engine,
            bindings,
            store,
            xkb_state: Rc::new(Mutex::new(XkbState::new())),
        })
    }

    pub(crate) fn on_key_pressed(
        &mut self,
        binding: spyglass::config::types::Binding,
    ) -> miette::Result<bool, SpyglassError> {
        Ok(self
            .bindings
            .spyglass_config_plugin()
            .engine()
            .call_on_key_pressed(&mut self.store, self.engine, binding)?
            .map_err(WitDiagnostic::new)
            .map_err(Box::new)?)
    }

    pub(crate) fn on_key_released(
        &mut self,
        binding: spyglass::config::types::Binding,
    ) -> miette::Result<bool, SpyglassError> {
        Ok(self
            .bindings
            .spyglass_config_plugin()
            .engine()
            .call_on_key_released(&mut self.store, self.engine, binding)?
            .map_err(WitDiagnostic::new)
            .map_err(Box::new)?)
    }

    pub(crate) fn tick(&mut self) -> miette::Result<(), SpyglassError> {
        Ok(self
            .bindings
            .spyglass_config_plugin()
            .engine()
            .call_tick(&mut self.store, self.engine)?
            .map_err(WitDiagnostic::new)
            .map_err(Box::new)?)
    }

    pub(crate) fn init(&mut self) -> miette::Result<Initial, SpyglassError> {
        Ok(self
            .bindings
            .spyglass_config_plugin()
            .engine()
            .call_init(&mut self.store, self.engine)?
            .map_err(WitDiagnostic::new)
            .map_err(Box::new)?)
    }
}
