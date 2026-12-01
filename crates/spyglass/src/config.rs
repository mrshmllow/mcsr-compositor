use std::path::PathBuf;

use anyhow::Context;
use tracing::{info, instrument};
use wasmtime::{
    Engine, Store,
    component::{Component, Instance, Linker, TypedFunc},
};
use wasmtime_wasi::{FsPerms, ResourceTable, WasiCtx, WasiCtxView, WasiView};

use crate::cli::ConfigPlugin;

wasmtime::component::bindgen!({
    world: "backend",
    path: "../../wit",
});

pub struct ConfigEngine {
    _instance: Instance,
    store: Store<MyState>,
    pub(crate) initial: Initial,
    tick_func: TypedFunc<(), (Result<Scene, String>,)>,
}

struct MyState {
    ctx: WasiCtx,
    table: ResourceTable,
}

impl WasiView for MyState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.ctx,
            table: &mut self.table,
        }
    }
}

impl spyglass::config::host::Host for ConfigEngine {
    fn set(&mut self, _key: String, _value: spyglass::config::host::Value) {
        // self.config.insert(key, value);
    }

    fn log(&mut self, msg: String) {
        info!("backend: {msg}");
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
        let mut linker = Linker::<MyState>::new(&engine);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker)?;

        let mut builder = WasiCtx::builder();

        builder.preopened_dir(
            Self::get_ensure_user_config_directory().expect("could not get HOME"),
            "/config",
            FsPerms::ReadWrite,
        )?;

        let mut store = Store::new(
            &engine,
            MyState {
                ctx: builder.build(),
                table: ResourceTable::new(),
            },
        );

        let instance = linker.instantiate(&mut store, &component)?;

        let tick_func: TypedFunc<(), (Result<spyglass::config::types::Scene, String>,)> =
            instance.get_typed_func(&mut store, "tick")?;

        let init_func: TypedFunc<(), (Result<spyglass::config::types::Initial, String>,)> =
            instance.get_typed_func(&mut store, "init")?;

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
        })
    }

    pub(crate) fn tick(
        &mut self,
    ) -> Result<
        (std::result::Result<spyglass::config::types::Scene, std::string::String>,),
        wasmtime::Error,
    > {
        self.tick_func.call(&mut self.store, ())
    }
}
