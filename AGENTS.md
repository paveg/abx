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
- **One source of truth for line rules.** `SEPARATORS`, `CONTROL_OPERATORS`, `PRECOMMANDS` and
  `KEYWORDS` in `src/line.rs` are emitted into the zsh script. Change them there, never in the zsh
  template. `_abx_cmdpos` in `src/zsh.rs` walks the words of zsh's lexer, `${(z)LBUFFER}`, and
  `at_command_position` in `src/line.rs` walks the same states over the words of `Lexer`,
  which splits the line the way that lexer does, `(` and `((` included, which it reads
  differently in command position. A change to one needs the same change to the other and an entry
  in `cmdpos_cases` in `tests/e2e/run.zsh`, which checks that `abx expand` and the widget agree.
- **Off costs nothing.** An `[options]` setting that is off generates no code. The highlight
  hook is installed only when a highlight option is on, and the `chpwd` hook (`_abx_chdir`) only
  when an entry has a `dir`.
- **Directories never touch the keystroke path.** Entries with a `dir` are layered over the
  rest in Rust (`abbr::layered`), and the script holds one set of tables per directory.
  `_abx_chdir` copies the set for `$PWD` into the tables `_abx_expand` reads, once per `cd` and
  only when the set changes. `abx expand` layers the same way for `$PWD` or `--dir`.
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
- **The loader replaces an older cache.** A cache without `_abx_id` comes from an abx before the
  identity check, and its hook misses a Nix upgrade. `LOADER` rebuilds it at startup, unless the
  `abx` on `PATH` resolves to the `_abx_bin` that built it, which would write the same kind of
  cache again at every startup. Any later cache format must keep setting `_abx_id`.
- **The plugin ends with the loader.** `abx.plugin.zsh` ends with `LOADER` from `src/zsh.rs`,
  byte for byte, and `tests/cli.rs` fails otherwise. Change the loader there, then copy it.
- **The hook and `zsh::identity` write the same identity.** `_abx_sync` (`SYNC` in
  `src/zsh.rs`) and `zsh::file_id` both join the same `zstat`/`stat` fields of the `abx` on
  `PATH` and the config, with `-` for a missing file. The cache records it on line 1,
  `# abx <generation> <identity>`, and in `_abx_id`, outside the generation's hash. `abx doctor`
  compares the same string. A change to one side needs the same change to the other and a case
  in `tests/e2e/run.zsh`. The hook's fast path is a `PATH` lookup and three `zstat` calls, the third for the cache's inode: keep
  any new work behind the identity comparison, and keep comments out of the emitted script,
  which zsh parses at every startup.
- **`_abx_gen`, `_abx_pid` and `_abx_exe` stay exported.** The generated script exports `_abx_gen`, the
  generation it was built from, and `_abx_pid`, the PID of the shell that sourced it, in the one
  `typeset -gx` statement it already had. The precmd hook exports `_abx_exe`, the `abx` it
  found, only when it changes. Every process that shell starts inherits all three, so `abx
  doctor` and `abx init` trust them only when their parent process is that shell. Run from any
  other process, such as `zsh -f` or vim's `:!`, the shell check is `skip` and the `abx` on
  `PATH` counts.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test                        # zsh end-to-end tests skip when zsh is missing
ABX_REQUIRE_ZSH=1 cargo test      # make a missing zsh a failure, as CI does
cargo build --release
zsh -f bench/bench.zsh target/release/abx
nix flake check                   # build the package, run its tests, check the home-manager module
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
| `src/suggest.rs` | History parsing, candidate ranking and key proposals for `abx suggest`. |
| `src/setup.rs` | `abx setup` and `abx doctor`. |
| `src/zshrc.rs` | Reading `.zshrc`: the loader block, where abx loads, and lines that rebind its keys. |
| `src/ui.rs` | Color, status marks, the error renderer, and the guide that bare `abx` prints. |
| `src/main.rs` | CLI, JSON output, and human output for `ls` and edits. |
| `tests/cli.rs` | Tests that run the binary. |
| `tests/e2e/run.zsh` | zpty tests that type into a real interactive zsh, and `abx.plugin.zsh` tests. |
| `abx.plugin.zsh` | The entry file for zsh plugin managers. |
| `flake.nix`, `nix/` | The Nix package, overlay, app and home-manager module (`nix/home-manager.nix`), and the checks: one builds the package, `home-manager` evaluates the module and starts zsh from the files it writes. |
| `.goreleaser.yaml` | Release builds, archives, changelog and the Homebrew cask. |
| `.github/actions/release-tools` | The pinned zig, cargo-zigbuild and GoReleaser versions. |

## Release

Open a PR that sets `version` in `Cargo.toml` to `X.Y.Z` and runs `cargo build` to update
`Cargo.lock`. When it merges, `.github/workflows/tag.yml` tags the merge commit `vX.Y.Z` and
starts `release.yml` on that tag. Nothing else is needed; a merge that leaves the version
unchanged tags nothing. A tag pushed by hand also starts `release.yml`.

The release notes are the changelog: GoReleaser groups the commits since the previous tag by
their conventional-commit type (Features, Bug fixes, Performance, Other changes) and leaves out
`chore`, `ci`, `docs`, `style` and `test`. Write PR titles accordingly, since squash merges use
them as the commit subject.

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
Every PR runs `goreleaser check`, a snapshot build, a check that each archive unpacks into one
directory named after it, and `nix flake check`, once with builds and once for all systems without.
A macOS job runs both snapshot macOS binaries, the x86_64 one under Rosetta. It also checks that
each binary's minimum macOS is rustc's default for its target: 11.0 on arm64 and 10.12 on x86_64.
`.goreleaser.yaml` sets `MACOSX_DEPLOYMENT_TARGET` to those versions, because zig would otherwise
link for macOS 13.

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
| `no_history_path` | `abx suggest` got no FILE and found none of `HISTFILE`, `ZDOTDIR` and `HOME`. |
| `io` | A file could not be read or written. |
| `config_syntax` | The config is not valid TOML or has an unknown field. |
| `config_invalid` | Bad key, bad expansion, or duplicate key in one scope. |
| `config_unsupported` | An edit needs `[[abbr]]` tables, but the file uses another form. |
| `config_in_store` | An edit or `setup` would write a config that is, or links to, a file in the Nix store (`$NIX_STORE_DIR` or `/nix/store`), such as one home-manager links from `programs.abx.settings` or a `programs.abx.configFile` in the store. |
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

Command scope first, then global, each sorted by key in byte order. Entries with a `dir` follow,
by directory path, each with `"dir"` as the config wrote it for that directory (when entries spell
one directory differently, the first spelling).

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

It uses the abbreviations that apply in the current directory, `$PWD` when that names it, or in
`--dir DIR`.

`cursor` counts characters in `line`, as zsh's `$CURSOR` does. `reason` is `no_word`,
`no_match`, `not_command_position` or `quoted`.

### `suggest [FILE]`

```json
{"history": "/home/me/.zsh_history", "entries": 18234, "suggestions": [{"key": "gcm", "expand": "git commit -m", "count": 412, "saved": 3708}]}
```

`entries` counts history commands after multi-line entries are joined; entries that are not UTF-8
are left out. `expand` is the raw form (`%%` for a literal `%`). `count` is how many entries start
with the expansion's text, and `saved` is `count × (length of that text − length of key − 1)`, in
characters.
Suggestions are sorted by `saved`, then by `expand`, and cut to `--limit`. `--commands` changes
human output only. `key` is free in both scopes, not a zsh builtin, not a program on `PATH` and not
a word the history runs as a command. `--limit` is at least 1.

### `check`

```json
{"config": "/path/config.toml", "abbreviations": 12, "warnings": [{"code": "shadows_command", "key": "ls", "scope": "command", "message": "...", "path": "/usr/bin/ls"}]}
```

`code` is `shadows_command` (with `path`) or `duplicate_across_scopes`. Warnings are sorted by
key, and `shadows_command` comes before `duplicate_across_scopes` for the same key. Warnings for
entries with a `dir` follow, by directory, and carry `dir`. `abbreviations` counts every entry.

### `init zsh`

| Flags | JSON |
| --- | --- |
| none | `{"script": "..."}` |
| `--output FILE` | `{"output": "/abs/FILE", "config": "/path/config.toml", "generation": "16 hex digits", "abbreviations": 12}` |
| `--print-loader` | `{"loader": "..."}` |

Without `--json`, `--output` prints nothing on success. On a config error it exits 1 and leaves
the cache as it is. The precmd hook that ran it prints the error once and keeps the last good
abbreviations. It writes the identity it failed on to `<cache>.failed`, so neither it nor any
other shell runs abx again until the `abx` on `PATH` or the config changes.
The cache records the identity of the `abx` that typing `abx` runs, such as a wrapper or a shim,
not the running binary's: the `_abx_exe` that the precmd hook exports, when the shell that
exported it is abx's parent process, else the first `abx` on `PATH`. The hook passes it through
the environment, not an option, so an older abx can still rebuild the cache after a rollback.

### `setup`

```json
{"config": {"path": "/path/config.toml", "change": "created"}, "zshrc": {"path": "/home/me/.zshrc", "loader": "added"}, "block": "# >>> abx >>>\n...# <<< abx <<<\n", "zsh_abbr": {"path": "/home/me/.config/zsh-abbr/user-abbreviations", "abbreviations": 14, "new": 12, "conflicts": 1}}
```

- `config.change` is `created` (the file was missing and now holds commented examples) or
  `unchanged`.
- `zshrc.path` is `${ZDOTDIR:-$HOME}/.zshrc`. `zshrc.loader` is `present` (it already loads abx,
  through the marker block, a line that runs `abx init zsh`, or a line that sources
  `abx.plugin.zsh`), `missing` (no loader and no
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
| `cache` | Fail: `${XDG_CACHE_HOME:-$HOME/.cache}/abx/init.zsh` is missing or unreadable; or an older abx built it, with no identity on its first line; or the identity on its first line differs from that of the `abx` the shell runs (as `init --output` picks it, else the running binary) and the config, the same comparison the precmd hook makes; or, when doctor runs as the `abx` on `PATH`, its generation differs from the script this config would make. The hint gives the `abx init zsh --output` command, which makes the check pass. Skip: the config does not parse. |
| `zshrc` | Fail: `${ZDOTDIR:-$HOME}/.zshrc` cannot be read or does not load abx. Warn instead, with no hint, when it has no loader but doctor runs in a shell that loaded abx: a file it sources may load abx. |
| `shell` | Fail: `_abx_gen` is not in the environment. Skip: `_abx_pid` is not doctor's parent process, so doctor cannot tell. Warn: `_abx_gen` differs from the cache's generation. |
| `commands` | Warn, once per key: a command abbreviation hides a program on `PATH`. |
| `scopes` | Warn, once per key: the key is in both scopes. |
| `bindings` | Warn: a command on a `.zshrc` line after the loader, such as `[[ -o interactive ]] && bindkey ' ' magic-space`, binds or removes Space, `;`, `\|` or `&` in `main`, `emacs` or `viins`, or loads oh-my-zsh. |
| `syntax_highlighting` | Warn: a `.zshrc` line before the loader loads zsh-syntax-highlighting, which must load after abx's widgets. |

### `schema`

The JSON Schema, with or without `--json`.
