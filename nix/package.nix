{
  lib,
  rustPlatform,
  zsh,
}:

let
  manifest = (lib.importTOML ../Cargo.toml).package;
in
rustPlatform.buildRustPackage {
  pname = manifest.name;
  inherit (manifest) version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../src
      ../tests
      # Read by tests/cli.rs.
      ../README.md
      ../abx.plugin.zsh
    ];
  };

  cargoLock.lockFile = ../Cargo.lock;

  # tests/e2e/run.zsh types into a real zsh. Without zsh it would skip; this makes that a failure.
  nativeCheckInputs = [ zsh ];
  preCheck = ''
    export ABX_REQUIRE_ZSH=1
  '';

  postInstall = ''
    install -Dm644 abx.plugin.zsh $out/share/zsh/plugins/abx/abx.plugin.zsh
  '';

  meta = {
    inherit (manifest) description;
    homepage = manifest.repository;
    license = lib.licenses.mit;
    mainProgram = "abx";
    platforms = lib.platforms.unix;
  };
}
