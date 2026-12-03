<div align="center">

# abx

**Fish-style abbreviations for zsh.**<br>
Type `gs`, press Space, get `git status`. Your history keeps the full command.

[![CI](https://github.com/paveg/abx/actions/workflows/ci.yml/badge.svg)](https://github.com/paveg/abx/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/paveg/abx)](https://github.com/paveg/abx/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

![Typing gs, gcm, dcu and G in zsh expands each into the full command](docs/demo.gif)

[Website](https://paveg.github.io/abx/) · [Install](#install) · [Quick start](#quick-start) · [Features](#features) ·
[Migrate from zsh-abbr](#migrating-from-zsh-abbr) · [CLI](#cli-reference) · [Docs](#documentation)

</div>

## Why abx

|  |  |
| --- | --- |
| ⚡ **Nothing runs on a keypress** | abx compiles your abbreviations into a zsh script. Expanding costs 20 to 68 µs and starts no process. |
| 🔍 **Finds abbreviations for you** | `abx suggest` reads your history and ranks the commands worth shortening. |
| 📁 **Per-project abbreviations** | The same key can expand to `make test` in one repository and `cargo nextest run` in another. |
| 🩺 **Tells you what is wrong** | `abx doctor` checks your config, cache and `.zshrc`. A config error points at the file and line, with a hint when abx knows the fix. |
| 🔁 **Moves over from zsh-abbr** | `abx import zsh-abbr` brings your existing abbreviations in one command. |
| 📜 **MIT licensed** | Written from scratch in Rust. zsh-abbr, which abx replaces, does not allow commercial use. |

## Install

```sh
brew install paveg/tap/abx                         # Homebrew
nix profile add github:paveg/abx                   # Nix
cargo install --git https://github.com/paveg/abx   # From source
```

Release archives for Linux and macOS, a home-manager module and plugin manager setups
(sheldon, zinit, antidote, oh-my-zsh) are in [docs/install.md](docs/install.md).

## Quick start

```sh
abx setup --write          # create ~/.config/abx/config.toml and load abx from .zshrc
exec zsh                   # start a new shell
abx add gs 'git status'    # add your first abbreviation
```

Type `gs` and press Space. Every open shell picks up a change at its next prompt, so there is
nothing to reload.

`abx setup --write` creates `~/.config/abx/config.toml` with commented examples and adds the
loader to `${ZDOTDIR:-$HOME}/.zshrc` between `# >>> abx >>>` and `# <<< abx <<<`. Without
`--write`, it prints the block for you to add. A second run changes nothing. abx should load
after your key bindings and frameworks such as oh-my-zsh, and before zsh-syntax-highlighting;
`abx doctor` warns when it does not. If an abbreviation does not expand, run `abx doctor`.

## Features

### Expand as you type

A trigger key expands the word before the cursor:

| Key | Effect |
| --- | --- |
| Space | Expand, then insert a space. |
| `;` `\|` `&` | Expand, then insert the character. |
| Enter | Expand, then run the line. |

Abbreviations live in `~/.config/abx/config.toml`:

```toml
[[abbr]]
key = "gs"
expand = "git status"

[[abbr]]
key = "gcm"
expand = "git commit -m \"%\""   # the cursor lands where % is

[[abbr]]
key = "G"
expand = "| grep"
global = true                    # expand anywhere, not only as the command
```

A command abbreviation expands only where a command goes: at the start of the line, after `;`,
`|` or `&&`, or after `sudo`, `env` and similar. A global abbreviation expands anywhere.
[docs/configuration.md](docs/configuration.md) has every rule and field.

### Find abbreviations in your history

![abx suggest ranks commands from history, then abx add saves one and it expands](docs/suggest.gif)

`abx suggest` ranks the commands you type often by how many characters an abbreviation would
save, and proposes a key for each. It only reads; nothing changes until you run `abx add`.

```sh
abx suggest "$HISTFILE"             # zsh does not export HISTFILE, so pass it
abx suggest "$HISTFILE" --commands  # print one abx add line per suggestion
```

<details>
<summary>How suggestions are picked</summary>

```console
$ abx suggest "$HISTFILE"
key    uses  saved  expansion
gcm     412   3708  git commit -m
dcud    198   2970  docker compose up -d
kgp     150   1800  kubectl get pods

from 18234 commands in /home/me/.zsh_history; saved counts characters
add one with abx add gcm 'git commit -m', or list them with --commands
```

It counts whole commands and their leading words, so `git commit -m` surfaces even though no two
messages match. A prefix stops before the first quoted, glob or expansion word, and before
`|`, `;` and other syntax. Each key is the initials of the expansion. When those are already a key
in your config, a zsh builtin, a program on `PATH` or a word your history runs as a command (an
alias or a function), abx appends a digit. Expansions already in your config are left out, as are
the words before the `%` of one with a cursor marker. `--commands` prints one `abx add` line per suggestion to copy, `--limit
N` shows more or fewer (20 by default), and `--min-count N` drops commands used fewer than N times
(3 by default).

zsh does not export `HISTFILE`, so pass it as above. Without an argument, abx reads `$HISTFILE` if
it is exported, else `${ZDOTDIR:-$HOME}/.zsh_history`. Plain and `EXTENDED_HISTORY` files both
work. `suggest` only reads; nothing changes until you run `abx add`.


</details>

### Per-project abbreviations

![The key t expands to make test, bin/rails test or cargo nextest run depending on the directory](docs/dir.gif)

`dir` limits an abbreviation to a directory and everything below it. The innermost match wins,
then the entry without `dir`:

```toml
[[abbr]]
key = "t"
expand = "make test"

[[abbr]]
key = "t"
expand = "bin/rails test"
dir = "~/src/shop"
```

Switching directories costs nothing per keystroke: a `chpwd` hook picks the table for `$PWD`
when you `cd`. See [Per-directory abbreviations](docs/configuration.md#per-directory-abbreviations).

### Highlighting

Turn on highlighting in `[options]` to see what will expand and what just did. Each option is off
by default, and an option that is off adds no code.

```toml
[options]
highlight_pending = true          # underline a word while Space would expand it
highlight_expanded = "fg=green"   # color what an expansion inserted, until the next key
```

### Check before you type

```sh
abx expand 'sudo gs'      # see what a line becomes without opening zsh
abx ls                    # list abbreviations, grouped by scope and directory
abx doctor                # check the config, cache, .zshrc and key bindings
```

## Migrating from zsh-abbr

`abx setup` looks for your zsh-abbr user file at `$ABBR_USER_ABBREVIATIONS_FILE`, else
`$XDG_CONFIG_HOME/zsh-abbr/user-abbreviations`, else
`~/.config/zsh-abbr/user-abbreviations`. If it finds one, it prints how many abbreviations an
import would add and the command that imports them.

1. Preview the import:

   ```sh
   abx import zsh-abbr --dry-run ~/.config/zsh-abbr/user-abbreviations
   ```

2. Import:

   ```sh
   abx import zsh-abbr ~/.config/zsh-abbr/user-abbreviations
   ```

   The import adds every entry or none. If a key exists in abx with a different expansion, the
   import stops. Pass `--force` to replace those keys.

3. Remove zsh-abbr from your `.zshrc`. Both tools bind Space, so only one of them can expand.

Imported text is literal, so a `%` from zsh-abbr is stored as `%%`.

To turn shell aliases into abbreviations, run `alias -L | abx import aliases`. Use `alias -L`,
because plain `alias` output does not mark global aliases. Suffix aliases are skipped.

## CLI reference

| Command | What it does |
| --- | --- |
| `abx setup [--write]` | Create the config if it is missing. Print the `.zshrc` loader, or add it with `--write`. Offer to import a zsh-abbr file. |
| `abx doctor` | Check the config, the cache, `.zshrc`, the current shell, shadowed commands, and key bindings that come after abx. Exit 1 when a check fails. |
| `abx add KEY EXPANSION [--global] [--force] [--dry-run]` | Add an abbreviation. Adding an identical one again changes nothing. |
| `abx rm KEY [--global] [--dry-run]` | Remove an abbreviation. Removing a missing one succeeds. |
| `abx ls` | List abbreviations, command scope first. |
| `abx expand LINE [--dir DIR]` | Show how the last word of LINE would expand, in the current directory or DIR. |
| `abx suggest [FILE] [--limit N] [--min-count N] [--commands]` | Rank commands in the zsh history by the characters an abbreviation would save, with a proposed key. |
| `abx check` | Validate the config. Warn when a key hides a program on `PATH` or is in both scopes. |
| `abx import zsh-abbr [FILE] [--force] [--dry-run]` | Import zsh-abbr user abbreviations from FILE, or from stdin. |
| `abx import aliases [--force] [--dry-run]` | Import `alias -L` output from stdin. |
| `abx init zsh [--output FILE \| --print-loader]` | Print the zsh script, write it to a cache file, or print the loader. |
| `abx schema` | Print the JSON Schema of the config. |
| `abx` | Print a short guide. |

| Flag | Effect |
| --- | --- |
| `--json` | Print one JSON document on stdout. [AGENTS.md](AGENTS.md) documents each one. |
| `--color auto\|always\|never` | Color human output. `auto` colors a terminal unless `NO_COLOR` is non-empty. Put it before the command, as in `abx --color always ls`, so that `abx add ll --color` adds an expansion. |

The exit code is 0 on success, 1 for a user or config error or a failed `doctor` check, and 2 for
a usage error. A config error names the file, line and column and shows the line. Where abx knows
the fix, a `hint:` line gives it.

## Performance

`bench/bench.zsh` measures the cost in CI, on Linux x86_64 with 100 abbreviations:

| What | Cost |
| --- | --- |
| One trigger key: Space, `;`, `\|`, `&` or Enter | 20 to 68 µs |
| Shell startup | +0.8 ms |

abx runs no background process. A trigger key runs zsh builtins and parameter expansion only,
and a `precmd` hook rebuilds the cached script only when the config or `abx` changed.
[docs/how-it-works.md](docs/how-it-works.md) explains the design.

## Documentation

| Page | What is in it |
| --- | --- |
| [Install](docs/install.md) | Homebrew, Nix and home-manager, Cargo, release archives, plugin managers |
| [Configuration](docs/configuration.md) | Config file, scopes, per-directory abbreviations, cursor marker, options |
| [How it works](docs/how-it-works.md) | Keypress, startup and reload, key bindings, known limitations |
| [AGENTS.md](AGENTS.md) | For AI agents: `--json` output of each command and code invariants |
| [llms.txt](llms.txt) | A short index of this documentation for LLMs |

The GIFs are recorded with [VHS](https://github.com/charmbracelet/vhs) from the tapes in
[docs/tapes](docs/tapes).

## License

MIT. See [LICENSE](LICENSE).
