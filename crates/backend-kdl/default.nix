{
  perSystem =
    {
      config,
      lib,
      craneLib,
      pkgs,
      craneIndividualCrateArgs,
      craneFileSetForCrate,
      ...
    }:
    let
      backend-kdl = craneLib.buildPackage (
        craneIndividualCrateArgs
        // {
          pname = "backend-kdl";
          cargoExtraArgs = "-p backend-kdl";
          src = craneFileSetForCrate ./.;

          env = {
            CARGO_BUILD_TARGET = "wasm32-wasip2";
            CARGO_TARGET_WASM32_WASIP2_RUNNER = lib.getExe pkgs.wasmtime;
            XDG_CACHE_HOME = "/build/cache";
          };

          doCheck = false;

          nativeCheckInputs = [ pkgs.wasmtime ];
        }

      );
    in
    {
      _module.args.kdl-wasm-path = "${backend-kdl}/lib/backend_kdl.wasm";

      checks.backend-kdl = backend-kdl;
      packages.backend-kdl = backend-kdl;
    };
}
