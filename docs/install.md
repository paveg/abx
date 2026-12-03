# Install abx

abx needs zsh. Install the `abx` binary one of these ways, then follow the
[quick start](../README.md#quick-start).

## Homebrew

```sh
brew install paveg/tap/abx
```

The cask installs the `abx` from the [release archive](#release-archive) for your system.

## Nix

Run abx from the flake, or install it into your profile:

```sh
nix run github:paveg/abx -- --version
nix profile add github:paveg/abx
```

The flake also exports `overlays.default`, which adds `pkgs.abx`.

### home-manager

The flake exports a home-manager module, `homeModules.default` (also `homeManagerModules.default`):

```nix
# flake.nix: inputs.abx.url = "github:paveg/abx";
# home-manager: imports = [ inputs.abx.homeModules.default ];
programs.zsh.enable = true;
programs.abx = {
  enable = true;
  # Optional: settings, or configFile, or neither. See below.
  settings.abbr = [
    { key = "gs"; expand = "git status"; }
    { key = "G"; expand = "| grep"; global = true; }
  ];
};
```

The module installs abx and loads it in `.zshrc` after compinit, plugins, oh-my-zsh and your
default `initContent`, and before zsh-syntax-highlighting, so skip `abx setup --write`. After
`home-manager switch`, the first prompt of each shell, open or new, rebuilds the cache when abx
or the config changed; no activation step is needed.

- **With `settings`**, the module writes them to `abx/config.toml` under `xdg.configHome`, checks
  them with `abx check` at build time, and exports `ABX_CONFIG` with that path in `.zshrc`, so
  abx reads it whatever `XDG_CONFIG_HOME` holds. The file links into the Nix store, so `abx add`
  and `abx rm` refuse to edit it: change `settings` instead.
- **With `configFile`**, the module links that file to `abx/config.toml` under `xdg.configHome`
  and exports `ABX_CONFIG` as with `settings`, but checks nothing at build time. Link a file in
  your dotfiles checkout out of the store, and `abx add` and `abx rm` edit it there, so a new
  abbreviation is one commit away:

  ```nix
  programs.abx.configFile =
    config.lib.file.mkOutOfStoreSymlink "${config.home.homeDirectory}/dotfiles/abx/config.toml";
  ```

  Setting both `settings` and `configFile` fails evaluation.
- **With neither**, the module writes no config and exports no `ABX_CONFIG`. abx reads and
  edits its usual file, `$XDG_CONFIG_HOME/abx/config.toml` or `~/.config/abx/config.toml`.

When you remove `settings` or `configFile`, shells that were open keep the `ABX_CONFIG` the old
`.zshrc` exported. Their next prompt drops the abbreviations from that file, and `abx add` there
creates a file at that path, `abx/config.toml` under `xdg.configHome`. New shells read the same
file when `xdg.configHome` is `~/.config` or when `XDG_CONFIG_HOME` names it, as
`xdg.enable = true` makes it. Otherwise they read `~/.config/abx/config.toml`, so open a new
shell, or run `unset ABX_CONFIG`, before you run `abx add`.

If home-manager does not write your `.zshrc`, for example because it is a hand-written file in
your dotfiles, set `enableZshIntegration = false` and load abx yourself. The module links the
plugin to `abx/abx.plugin.zsh` under `xdg.dataHome`, a path that stays the same across
upgrades:

```zsh
# After your key bindings and before zsh-syntax-highlighting.
source "${XDG_DATA_HOME:-$HOME/.local/share}/abx/abx.plugin.zsh"
```

Without the zsh integration nothing exports `ABX_CONFIG`, so abx reads
`abx/config.toml` under the `XDG_CONFIG_HOME` the shell has, which is where `settings` and
`configFile` put it when that matches `xdg.configHome`.

## Cargo

abx is not on crates.io yet. Build it with a Rust toolchain:

```sh
cargo install --git https://github.com/paveg/abx
```

## Release archive

Each [release](https://github.com/paveg/abx/releases) has a `.tar.gz` for Linux (static, x86_64 and
arm64) and macOS (x86_64 and arm64), and a checksums file. An archive unpacks into a directory
named after it, such as `abx_X.Y.Z_linux_amd64/`, that holds `abx`, `abx.plugin.zsh`, `README.md`,
the pages under `docs/` and `LICENSE`. Put `abx` in a directory on your `PATH`, or unpack the archive anywhere and source
the `abx.plugin.zsh` in that directory, which finds the `abx` next to it. The macOS `abx` needs
macOS 11 or later on Apple silicon, and macOS 10.12 or later on Intel.

Each archive carries build provenance from the release workflow. Check one with
`gh attestation verify abx_X.Y.Z_linux_amd64.tar.gz -R paveg/abx`.

## Plugin managers

A plugin manager can load abx through `abx.plugin.zsh` instead of the `.zshrc` loader. The plugin
runs the `abx` on your `PATH`, so install the binary first. List abx after plugins that bind
keys and before zsh-syntax-highlighting.

| Manager | Add abx |
| --- | --- |
| sheldon | `[plugins.abx]` with `github = "paveg/abx"` in `plugins.toml` |
| zinit | `zinit light paveg/abx` |
| antidote | `paveg/abx` in `.zsh_plugins.txt` |
| oh-my-zsh | Clone the repository to `$ZSH_CUSTOM/plugins/abx` and add `abx` to `plugins` |

Then run `abx setup` without `--write`: it creates the config, and the plugin replaces the
loader. `abx doctor` reports `zshrc` as a warning, because `.zshrc` has no loader line.

