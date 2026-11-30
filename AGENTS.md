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
  without writing. Config and cache writes are atomic renames.
- **JSON ignores presentation.** `--color`, `NO_COLOR` and whether stdout is a terminal change
  human output only. `--json` output is the same bytes either way. Human rendering lives in
  `src/ui.rs` and in the `*_human` functions.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test                        # zsh end-to-end tests skip when zsh is missing
ABX_REQUIRE_ZSH=1 cargo test      # make a missing zsh a failure, as CI does
cargo build --release
zsh -f bench/bench.zsh target/release/abx
```

| Path | Contents |
| --- | --- |
| `src/abbr.rs` | Domain types and the `%` cursor syntax. |
| `src/config.rs` | Config path, TOML parsing with line numbers, format-preserving edits, atomic writes. |
| `src/line.rs` | Word split, command position, quote detection, and `expand`. |
| `src/error.rs` | Every user-facing error, its JSON code, its file location (`Snippet`) and its hint. |
| `src/zsh.rs` | Quoting, the generated script, the loader. |
| `src/import.rs` | zsh-abbr and `alias` importers. |
| `src/ui.rs` | Color, status marks, and the error renderer. |
| `src/main.rs` | CLI, JSON output, and human output for `ls` and edits. |
| `tests/cli.rs` | Tests that run the binary. |
| `tests/e2e/run.zsh` | zpty tests that type into a real interactive zsh. |

## Config schema

`abx schema` prints the JSON Schema, generated from `RawConfig` in `src/config.rs`. The parser
deserializes into the same type, so the schema and the parser cannot disagree.

## CLI contract

Pass `--json` to any command. stdout then holds exactly one JSON document, on success and on
failure. Object keys may come in any order. Arrays are ordered as stated below. `--color` has no
effect on JSON.

### Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success. Includes `expand` with no expansion and `check` with warnings. |
| 1 | User or config error. The JSON is an error object. |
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

### `schema`

The JSON Schema, with or without `--json`.
