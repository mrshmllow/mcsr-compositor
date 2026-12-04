#[must_use]
pub fn wasm_config() -> wasmtime::Config {
    let mut c = wasmtime::Config::new();

    c.wasm_component_model(true);

    c.target("x86_64-unknown-linux-gnu").unwrap();

    c
}
