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

  # Without abx on PATH, the plugin runs the abx next to it, so link one there.
  postInstall = ''
    install -Dm644 abx.plugin.zsh $out/share/zsh/plugins/abx/abx.plugin.zsh
    ln -s $out/bin/abx $out/share/zsh/plugins/abx/abx
  '';

  # The installed plugin, sourced with nothing on PATH, must load abx and print nothing.
  doInstallCheck = true;
  nativeInstallCheckInputs = [ zsh ];
  installCheckPhase = ''
    runHook preInstallCheck
    env -i HOME=$TMPDIR XDG_CACHE_HOME=$TMPDIR/abx-cache PATH=/var/empty "$(command -v zsh)" -fc \
      'source $0 && (( ''${+functions[_abx_expand]} ))' \
      $out/share/zsh/plugins/abx/abx.plugin.zsh 2>$TMPDIR/plugin.err
    if [[ -s $TMPDIR/plugin.err ]]; then
      cat $TMPDIR/plugin.err
      exit 1
    fi
    runHook postInstallCheck
  '';

  meta = {
    inherit (manifest) description;
    homepage = manifest.repository;
    license = lib.licenses.mit;
    mainProgram = "abx";
    platforms = lib.platforms.unix;
  };
}
