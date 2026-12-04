fn main() -> anyhow::Result<()> {
    let mut value = std::env::args().skip(1);

    let (input, output) = (value.next().unwrap(), value.next().unwrap());

    let engine = wasmtime::Engine::new(&wasm_config::wasm_config())?;

    let bytes = engine.precompile_component(&std::fs::read(input)?).unwrap();

    std::fs::write(output, bytes)?;

    Ok(())
}
