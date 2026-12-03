use std::{
    fmt::Display,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::Context;
use miette::{LabeledSpan, SourceCode};
use tracing::{info, instrument};
use wasmtime::{
    Engine, Store,
    component::{Component, HasSelf, Instance, Linker, TypedFunc},
};
use wasmtime_wasi::{FsPerms, ResourceTable, WasiCtx, WasiCtxView, WasiView};

use crate::{cli::ConfigPlugin, xkb_state::XkbState};

wasmtime::component::bindgen!({
    world: "backend",
    path: "../../wit",
});

pub struct ConfigEngine {
    _instance: Instance,
    store: Store<ConfigEngineState>,
    pub(crate) initial: Initial,
    tick_func: TypedFunc<(), (Result<(), String>,)>,

    pub(crate) xkb_state: Arc<Mutex<XkbState>>,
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

impl miette::Diagnostic for Diagnostic {
    fn code<'a>(&'a self) -> Option<Box<dyn Display + 'a>> {
        self.code.as_ref().map(|c| Box::new(c) as Box<dyn Display>)
    }
    fn help<'a>(&'a self) -> Option<Box<dyn Display + 'a>> {
        self.help.as_ref().map(|h| Box::new(h) as Box<dyn Display>)
    }
    fn url<'a>(&'a self) -> Option<Box<dyn Display + 'a>> {
        self.url.as_ref().map(|u| Box::new(u) as Box<dyn Display>)
    }
    fn severity(&self) -> Option<miette::Severity> {
        self.severity.map(|severity| match severity {
            Severity::Advice => miette::Severity::Advice,
            Severity::Warning => miette::Severity::Warning,
            Severity::Error => miette::Severity::Error,
        })
    }
    fn source_code(&self) -> Option<&dyn SourceCode> {
        // self.source.as_ref().map(|s| s as &dyn SourceCode)
        None
    }
    fn labels(&self) -> Option<Box<dyn Iterator<Item = LabeledSpan> + '_>> {
        // todo: fix
        // Some(Box::new(self.labels.iter().cloned()))
        None
    }
    fn related<'a>(&'a self) -> Option<Box<dyn Iterator<Item = &'a dyn miette::Diagnostic> + 'a>> {
        // Some(Box::new(self.related.iter().map(|d| d as &dyn Diagnostic)))
        None
    }
}

impl ConfigEngine {
    #[instrument(ret)]
    pub(crate) fn resolve_config_plugin(plugin: ConfigPlugin) -> anyhow::Result<PathBuf> {
        match plugin {
            ConfigPlugin::Custom(str) => Ok(PathBuf::from(str)),
            _ => unimplemented!("builtin paths are not implemented yet :("),
        }
    }

    #[instrument(ret)]
    pub(crate) fn get_ensure_user_config_directory() -> anyhow::Result<PathBuf> {
        let xdg_dirs = xdg::BaseDirectories::with_prefix("spyglass");
        let config_dir = xdg_dirs.get_config_home().context("could not get HOME")?;
        std::fs::create_dir_all(&config_dir).context("creating config directory")?;

        Ok(config_dir)
    }

    #[instrument()]
    pub(crate) fn new(plugin: ConfigPlugin) -> anyhow::Result<Self> {
        let engine = Engine::default();

        let component = Component::from_file(&engine, Self::resolve_config_plugin(plugin)?)?;
        let mut linker = Linker::<ConfigEngineState>::new(&engine);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker)?;

        Backend::add_to_linker::<_, HasSelf<_>>(&mut linker, |state: &mut ConfigEngineState| {
            state
        })?;

        let mut builder = WasiCtx::builder();

        builder.preopened_dir(
            Self::get_ensure_user_config_directory().expect("could not get HOME"),
            "/config",
            FsPerms::ReadWrite,
        )?;

        let mut store = Store::new(
            &engine,
            ConfigEngineState {
                ctx: builder.build(),
                table: ResourceTable::new(),
            },
        );

        let instance = linker.instantiate(&mut store, &component)?;

        let tick_func: TypedFunc<(), (Result<(), String>,)> =
            instance.get_typed_func(&mut store, "tick")?;

        let init_func: TypedFunc<
            (),
            (Result<spyglass::config::types::Initial, spyglass::config::types::Diagnostic>,),
        > = instance.get_typed_func(&mut store, "init")?;

        let result = init_func
            .call(&mut store, ())?
            .0
            .map_err(|err| anyhow::anyhow!("config init failed: {err}"))?;

        info!(init_ret = ?result);

        Ok(Self {
            _instance: instance,
            store,
            tick_func,
            initial: result,
            xkb_state: Arc::new(Mutex::new(XkbState::new())),
        })
    }

    pub(crate) fn tick(
        &mut self,
    ) -> Result<(std::result::Result<(), std::string::String>,), wasmtime::Error> {
        self.tick_func.call(&mut self.store, ())
    }
}
