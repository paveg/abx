# AGENTS.md

This file is for AI agents that operate abx or change its code. Read the README first for what
abx does.

## Invariants

- **No fork on the keystroke path.** The widgets in `src/zsh.rs` may use zsh builtins and
  parameter expansion only. Never add `$(...)`, a pipeline, a subshell or an external command to
  `_abx_expand`, `_abx_cmdpos`, `_abx_redraw` or the `_abx_widget_*` functions. The `precmd`
  hook may run `abx` only when the cache is stale. Loading only copies the main keymap; the first
  non-expanding trigger key reads the previous bindings once, through a temp file (`$(<file)` and
  `zf_rm`), never a subshell.
- **No fork at startup while the cache is fresh.** A cache's script ends its function with
  `CHECK` from `src/zsh.rs`, which runs when a new shell sources the cache. With zsh builtins
  only, it finds `abx` with `=abx` under `no_hash_dirs`, works out the config path by the rules
  of `config::default_path`, and compares both by device and inode (`-ef`) with the `abx` and
  config file the cache records. It also compares the mtime of `abx` with `<cache>.stamp`. It runs
  `abx` only when one differs, and passes `--bin` so the rebuild records the `abx` the shell runs,
  which makes the next shell trust it. `write_cache` in `src/main.rs` renames the stamp into place
  only after the cache is written, so a failed write leaves no stamp that vouches for the new
  `abx`. A reload, by the check or by the `precmd` hook, sets `_abx_reload` and skips the check,
  so open shells with different variables never rebuild for each other. The check is not part of
  the generation, so a rebuild that changes only the check reloads no open shell. zsh parses
  every byte of it at each start, so it names paths through `_abx_conf`, `_abx_bin` and
  `_abx_cache` instead of repeating them.
- **One place decides each path.** The loader names the cache. `config::default_path` names the
  config, and `CHECK` repeats its rules in zsh. A change to one needs the same change to the
  other and a case in `tests/e2e/run.zsh`. The `precmd` hook reads the config the cache records,
  so a `cd` never changes it. The home-manager module only exports `ABX_CONFIG` and has no
  activation step.
- **One source of truth for line rules.** `SEPARATORS`, `PRECOMMANDS` and `KEYWORDS` in
  `src/line.rs` are emitted into the zsh script. Change them there, never in the zsh template.
  `at_command_position` in `src/line.rs` and `_abx_cmdpos` in `src/zsh.rs` walk the same states.
  A change to one needs the same change to the other and a case in `tests/e2e/run.zsh`.
- **Off costs nothing.** An `[options]` setting that is off generates no code. The highlight
  hook is installed only when a highlight option is on.
- **Parse at the boundary.** Config text, CLI arguments and import input become `Key`,
  `Expansion` and `Scope` (`src/abbr.rs`) as soon as they arrive. Code past that point trusts
  those types.
- **Clean room.** zsh-abbr has a non-commercial license. Do not read, fetch, copy or paraphrase
  its source code. `abx import zsh-abbr` is inferred from the format of user abbreviation files
  only.
- **Idempotent edits.** Adding an identical abbreviation or removing a missing one succeeds
  without writing. Config and cache writes are atomic renames. `.zshrc` is edited in place, so
  its mode, owner, hard links and symlinks stay. No write replaces a symlink: a write goes to the
  end of the link chain, and a link into a missing directory is an error. `abx setup` plans every
  step before it writes, and a second run changes nothing.
- **JSON ignores presentation.** `--color`, `NO_COLOR` and whether stdout is a terminal change
  human output only. `--json` output is the same bytes either way. Human rendering lives in
  `src/ui.rs` and in the `*_human` functions.
- **The plugin ends with the loader.** `abx.plugin.zsh` ends with `LOADER` from `src/zsh.rs`,
  byte for byte, and `tests/cli.rs` fails otherwise. Change the loader there, then copy it.
- **`_abx_gen` and `_abx_pid` stay exported.** The generated script exports `_abx_gen`, the
  generation it was built from, and `_abx_pid`, the PID of the shell that sourced it, in the one
  `typeset -gx` statement it already had. Every process that shell starts inherits both, so
  `abx doctor` trusts them only when its parent process is that shell. Run from any other
  process, such as `zsh -f` or vim's `:!`, the shell check is `skip`.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test                        # zsh end-to-end tests skip when zsh is missing
ABX_REQUIRE_ZSH=1 cargo test      # make a missing zsh a failure, as CI does
cargo build --release
zsh -f bench/bench.zsh target/release/abx
nix flake check                   # the package with its tests, and the home-manager module
nix flake check --all-systems --no-build   # every system's outputs evaluate without a build
goreleaser release --snapshot --clean   # needs zig and cargo-zigbuild; writes dist/
```

| Path | Contents |
| --- | --- |
| `src/abbr.rs` | Domain types and the `%` cursor syntax. |
| `src/config.rs` | Config path, TOML parsing with line numbers, format-preserving edits, atomic writes. |
| `src/line.rs` | Word split, command position, quote detection, and `expand`. |
| `src/error.rs` | Every user-facing error, its JSON code, its file location (`Snippet`) and its hint. |
| `src/zsh.rs` | Quoting, the generated script, the loader, the cache path. |
| `src/import.rs` | zsh-abbr and `alias` importers. |
| `src/setup.rs` | `abx setup` and `abx doctor`. |
| `src/zshrc.rs` | Reading `.zshrc`: the loader block, where abx loads, and lines that rebind its keys. |
| `src/ui.rs` | Color, status marks, the error renderer, and the guide that bare `abx` prints. |
| `src/main.rs` | CLI, JSON output, and human output for `ls` and edits. |
| `tests/cli.rs` | Tests that run the binary. |
| `tests/e2e/run.zsh` | zpty tests that type into a real interactive zsh, and `abx.plugin.zsh` tests. |
| `abx.plugin.zsh` | The entry file for zsh plugin managers. |
| `flake.nix`, `nix/` | The Nix package, overlay, app and home-manager module, and their checks. |
| `.goreleaser.yaml` | Release builds, archives, changelog and the Homebrew cask. |
| `.github/actions/release-tools` | The pinned zig, cargo-zigbuild and GoReleaser versions. |

## Release

1. Set `version` in `Cargo.toml` to `X.Y.Z`, run `cargo build` to update `Cargo.lock`, and
   merge the change to `main`.
2. Tag the merge commit on `main` and push the tag:

   ```sh
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```

`.github/workflows/release.yml` stops when the tag is not `v` followed by the `Cargo.toml`
version, because `abx --version` prints that version. Otherwise GoReleaser builds static Linux
binaries and macOS binaries for x86_64 and arm64, then publishes the archives, a checksums file
and a changelog grouped by commit type. It signs build provenance for the archives and
`Casks/abx.rb` (keyless, through the workflow's OIDC token) and attaches the cask to the release.
A tag with a prerelease suffix, such as `v0.2.0-rc.1`, makes a prerelease.

The workflow uses no secret beyond its own `GITHUB_TOKEN`, and nothing here can write to
`paveg/homebrew-tap`. The tap pulls instead: its hourly `sync.yml` takes `abx.rb` from the latest
non-prerelease release, checks it with `gh attestation verify` against this repository's
`release.yml` and the release tag, and commits it. Run that workflow by hand to publish sooner.

Every action is pinned to a commit SHA with its version in a comment; Dependabot updates both.
Every PR runs `goreleaser check`, a snapshot build, and `nix flake check`, once with builds and
once for all systems without. A macOS job runs both snapshot macOS binaries, the x86_64 one under
Rosetta. It also checks that each binary's minimum macOS is rustc's default for its target: 11.0
on arm64 and 10.12 on x86_64. `.goreleaser.yaml` sets `MACOSX_DEPLOYMENT_TARGET` to those
versions, because zig would otherwise link for macOS 13.

## Config schema

`abx schema` prints the JSON Schema, generated from `RawConfig` in `src/config.rs`. The parser
deserializes into the same type, so the schema and the parser cannot disagree.

## CLI contract

Pass `--json` to any command. stdout then holds exactly one JSON document, on success and on
failure. Object keys may come in any order. Arrays are ordered as stated below. `--color` has no
effect on JSON. `abx --json` with no command is a usage error.

### Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success. Includes `expand` with no expansion, `check` with warnings, and `doctor` with warnings. |
| 1 | User or config error, and the JSON is an error object. Or a `doctor` check failed, and the JSON is the doctor report. |
| 2 | Usage error from argument parsing. With `--json`, the error code is `usage`. |

### Error object

```json
{"error": {"code": "config_invalid", "message": "duplicate command key \"gs\", first defined on line 2", "path": "/home/me/.config/abx/config.toml", "line": 6}}
```

`path` and `line` appear when known. A `conflict` error adds
`"conflicts": [{"key", "scope", "existing", "requested"}]`. Branch on `code`, not `message`.

| Code | Cause |
| --- | --- |
| `usage` | Bad arguments. |
| `no_config_path` | No `ABX_CONFIG`, `XDG_CONFIG_HOME` or `HOME`. |
| `no_zshrc_path` | `abx setup` found neither `ZDOTDIR` nor `HOME`. |
| `io` | A file could not be read or written. |
| `config_syntax` | The config is not valid TOML or has an unknown field. |
| `config_invalid` | Bad key, bad expansion, or duplicate key in one scope. |
| `config_unsupported` | An edit needs `[[abbr]]` tables, but the file uses another form. |
| `invalid_key` | A `KEY` argument breaks the key rules. |
| `invalid_expansion` | An `EXPANSION` argument has two cursor markers or a NUL. |
| `conflict` | The key exists with a different expansion and `--force` was not given. |
| `import_syntax` | An import line could not be read. `line` names it. |

### Shared shapes

- `scope` is `"command"` or `"global"`.
- `expand` is the raw config form: a lone `%` is the cursor marker and `%%` is a literal `%`.
  Passing it back to `abx add` reproduces the same abbreviation.

### `ls`

```json
{"config": "/path/config.toml", "abbreviations": [{"key": "gs", "scope": "command", "expand": "git status"}]}
```

Command scope first, then global, each sorted by key in byte order.

### `add`, `rm`, `import zsh-abbr`, `import aliases`

```json
{"config": "/path/config.toml", "dry_run": false, "results": [{"key": "gs", "scope": "command", "change": "added", "expand": "git status"}]}
```

`change` is `added`, `updated`, `unchanged`, `removed` or `absent`. `rm` results have no
`expand`. Import results follow input order, after a later line for the same key and scope
replaces an earlier one. With `dry_run: true`, nothing was written.

### `expand LINE`

```json
{"input": "sudo gcm", "expanded": true, "key": "gcm", "scope": "command", "line": "sudo git commit -m \"\"", "cursor": 20}
{"input": "echo gcm", "expanded": false, "reason": "not_command_position"}
```

`cursor` counts characters in `line`, as zsh's `$CURSOR` does. `reason` is `no_word`,
`no_match`, `not_command_position` or `quoted`.

### `check`

```json
{"config": "/path/config.toml", "abbreviations": 12, "warnings": [{"code": "shadows_command", "key": "ls", "scope": "command", "message": "...", "path": "/usr/bin/ls"}]}
```

`code` is `shadows_command` (with `path`) or `duplicate_across_scopes`. Warnings are sorted by
key, and `shadows_command` comes before `duplicate_across_scopes` for the same key.

### `init zsh`

| Flags | JSON |
| --- | --- |
| none | `{"script": "..."}` |
| `--output FILE` | `{"output": "/abs/FILE", "config": "/path/config.toml", "generation": "16 hex digits", "abbreviations": 12}` |
| `--print-loader` | `{"loader": "..."}` |

Without `--json`, `--output` prints nothing on success. On a config error it marks an existing
cache as fresh, so the precmd hook reports the error once and keeps the last good abbreviations.

### `setup`

```json
{"config": {"path": "/path/config.toml", "change": "created"}, "zshrc": {"path": "/home/me/.zshrc", "loader": "added"}, "block": "# >>> abx >>>\n...# <<< abx <<<\n", "zsh_abbr": {"path": "/home/me/.config/zsh-abbr/user-abbreviations", "abbreviations": 14, "new": 12, "conflicts": 1}}
```

- `config.change` is `created` (the file was missing and now holds commented examples) or
  `unchanged`.
- `zshrc.path` is `${ZDOTDIR:-$HOME}/.zshrc`. `zshrc.loader` is `present` (it already loads abx,
  through the marker block or a line that runs `abx init zsh`), `missing` (no loader and no
  `--write`), `added` or `updated` (`--write` replaced an older or commented-out marker block).
  Comments never count as a loader, nor does an `alias` that names `abx init zsh`, and a marker
  block counts only when a line in it is not a comment.
- `block` is the text that `--write` adds: the loader between `# >>> abx >>>` and
  `# <<< abx <<<`.
- `zsh_abbr` is `null` when `${ABBR_USER_ABBREVIATIONS_FILE:-${XDG_CONFIG_HOME:-$HOME/.config}/zsh-abbr/user-abbreviations}`
  does not exist. Otherwise it counts what `abx import zsh-abbr` would do, without writing:
  `abbreviations` after a later line replaces an earlier one, `new` keys, and `conflicts` with a
  different expansion in abx. When the file cannot be read or parsed, it holds `path` and
  `error`, an error object, and setup still succeeds.

### `doctor`

```json
{"ok": false, "checks": [{"name": "config", "status": "pass", "message": "..."}, {"name": "shell", "status": "fail", "message": "abx is not loaded in this shell", "hint": "open a new zsh with `exec zsh`"}]}
```

`ok` is false when any check has `status: "fail"`, and then the exit code is 1. A file that
cannot be read fails its own check, and doctor still prints every check. `status` is
`pass`, `warn`, `fail` or `skip`. `hint` appears when there is a next step. Checks come in this
order. `commands` and `scopes` appear once as `pass` or once per warning, and not at all when the
config does not parse. `bindings` appears only when `.zshrc` loads abx, and
`syntax_highlighting` only when it warns.

| `name` | Fails or warns when |
| --- | --- |
| `config` | Fail: the config does not parse. Warn: the file does not exist. |
| `cache` | Fail: `${XDG_CACHE_HOME:-$HOME/.cache}/abx/init.zsh` is missing or unreadable, or its generation differs from the script this config and the `abx` binary the cache records would write. The hint says whether the precmd hook rebuilds it at the next prompt. Skip: the config does not parse, or another version of abx built the cache and still exists. |
| `zshrc` | Fail: `${ZDOTDIR:-$HOME}/.zshrc` cannot be read or does not load abx. Warn instead, with no hint, when it has no loader but doctor runs in a shell that loaded abx: a file it sources may load abx. |
| `shell` | Fail: `_abx_gen` is not in the environment. Skip: `_abx_pid` is not doctor's parent process, so doctor cannot tell. Warn: `_abx_gen` differs from the cache's generation. |
| `commands` | Warn, once per key: a command abbreviation hides a program on `PATH`. |
| `scopes` | Warn, once per key: the key is in both scopes. |
| `bindings` | Warn: a command on a `.zshrc` line after the loader, such as `[[ -o interactive ]] && bindkey ' ' magic-space`, binds or removes Space, `;`, `\|` or `&` in `main`, `emacs` or `viins`, or loads oh-my-zsh. |
| `syntax_highlighting` | Warn: a `.zshrc` line before the loader loads zsh-syntax-highlighting, which must load after abx's widgets. |

### `schema`

The JSON Schema, with or without `--json`.
