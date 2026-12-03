{
  perSystem =
    {
      config,
      lib,
      craneLib,
      pkgs,
      craneIndividualCrateArgs,
      craneFileSetForCrate,
      kdl-wasm-path,
      self',
      ...
    }:
    let
      spyglass = craneLib.buildPackage (
        craneIndividualCrateArgs
        // {
          pname = "spyglass";
          cargoExtraArgs = "-p spyglass";
          src = craneFileSetForCrate ./.;

          nativeBuildInputs = [
            pkgs.pkg-config
          ];

          buildInputs = [
            pkgs.libdrm
            pkgs.libgbm
            pkgs.libGL
            pkgs.libxkbcommon
            pkgs.wayland

            self'.packages.backend-kdl
          ];

          env.SPYGLASS_KDL_WASM = kdl-wasm-path;
        }
      );

    in
    {
      checks.spyglass = spyglass;
      packages.spyglass = spyglass;
    };
}
