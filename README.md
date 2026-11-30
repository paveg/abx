# abx

Type `gs`, press Space, and abx rewrites the line to `git status` before you run it, so your
history keeps the full command.

![Typing gs and Space in zsh turns the line into git status](docs/demo.gif)

The demo was recorded with VHS in a real zsh on CI.

## Why abx

- **MIT license.** abx is written from scratch in Rust. zsh-abbr, which abx replaces, does not
  allow commercial use.
- **No process on a keypress.** abx compiles your abbreviations into a zsh script. A trigger key
  runs zsh builtins and parameter expansion only.
- **Low cost.** `bench/bench.zsh` measures the cost in CI, on Linux x86_64 with 100
  abbreviations:

| What | Cost |
| --- | --- |
| One trigger key: Space, `;`, `\|`, `&` or Enter | 20 to 68 µs |
| Shell startup | +0.8 ms |

## Install

abx needs zsh. Install the `abx` binary one of these ways, then follow the
[quick start](#quick-start). Homebrew and the release archives are available from the first
release.

### Homebrew

```sh
brew install paveg/tap/abx
```

The cask installs the `abx` from the [release archive](#release-archive) for your system.

### Nix

Run abx from the flake, or install it into your profile:

```sh
nix run github:paveg/abx -- --version
nix profile add github:paveg/abx
```

The flake also exports `overlays.default`, which adds `pkgs.abx`, and a home-manager module:

```nix
# flake.nix: inputs.abx.url = "github:paveg/abx";
# home-manager: imports = [ inputs.abx.homeModules.default ];
programs.zsh.enable = true;
programs.abx = {
  enable = true;
  settings.abbr = [
    { key = "gs"; expand = "git status"; }
  ];
};
```

The module loads abx in `.zshrc` after the default `initContent` and before
zsh-syntax-highlighting, so skip `abx setup --write`. `settings` becomes a read-only
`abx/config.toml` under `xdg.configHome`, checked at build time, and `abx add` cannot edit it.
The module exports `ABX_CONFIG` with that path in `.zshrc`, so abx reads it whatever
`XDG_CONFIG_HOME` holds. Leave `settings` out to keep a config that `abx add` edits. After
`home-manager switch` changes abx or `settings`, the next new shell rebuilds the cache, and open
shells load that cache at their next prompt.
`homeManagerModules.default` is the same module.

### Cargo

abx is not on crates.io yet. Build it with a Rust toolchain:

```sh
cargo install --git https://github.com/paveg/abx
```

### Release archive

Each [release](https://github.com/paveg/abx/releases) has a `.tar.gz` for Linux (static, x86_64
and arm64) and macOS (x86_64 and arm64), and a checksums file. An archive holds `abx`,
`abx.plugin.zsh`, `README.md` and `LICENSE`. Put `abx` in a directory on your `PATH`, or unpack
the archive anywhere and source its `abx.plugin.zsh`, which finds the `abx` next to it. The macOS
`abx` needs macOS 11 or later on Apple silicon, and macOS 10.12 or later on Intel.

Each archive carries build provenance from the release workflow. Check one with
`gh attestation verify abx_X.Y.Z_linux_amd64.tar.gz -R paveg/abx`.

### Plugin managers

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

## Quick start

1. Create the config and load abx from your `.zshrc`:

   ```sh
   abx setup --write
   ```

   This creates `~/.config/abx/config.toml` with commented examples. It adds the loader to
   `${ZDOTDIR:-$HOME}/.zshrc` between `# >>> abx >>>` and `# <<< abx <<<`. Without `--write`,
   `abx setup` prints the block for you to add. A second run changes nothing.

2. Start a new shell:

   ```sh
   exec zsh
   ```

3. Add an abbreviation:

   ```sh
   abx add gs 'git status'
   ```

   At the next prompt, type `gs` and press Space. Every open shell picks up the change at its
   next prompt.

If an abbreviation does not expand, run `abx doctor`.

## Configuration

abx reads `$ABX_CONFIG`, else `$XDG_CONFIG_HOME/abx/config.toml`, else
`~/.config/abx/config.toml`. A missing file means no abbreviations. `abx add` and `abx rm` edit
the file in place and keep your comments. They write through symlinks, so a config in a dotfiles
repository stays linked. `abx schema` prints the JSON Schema of the file.

### Abbreviations

Each `[[abbr]]` table is one abbreviation:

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

| Field | Meaning |
| --- | --- |
| `key` | The word you type. It cannot be empty or contain whitespace, control characters, or any of `;` `\|` `&` `(` `)` `<` `>` `'` `"` `` ` `` `\`. A key appears once per scope. |
| `expand` | The text that replaces the key. |
| `global` | `true` expands the key anywhere on the line. The default, `false`, expands it only in command position. |

### Cursor marker

The first lone `%` in `expand` marks where the cursor lands. The trigger key is then not
inserted, so Space adds no space and Enter does not run the line. Write `%%` for a literal `%`. A
second lone `%` is an error, so write `date +%%F`, not `date +%F`. `abx ls` colors the marker.

### Command and global scope

A command abbreviation expands only in command position: at the start of the line, or after `;`,
`|`, `&`, `&&`, `||`, `(` or a newline. Assignments such as `FOO=1`, keywords such as `if` and
`time`, and precommands such as `sudo -u root` and `env -i` keep command position. A global
abbreviation expands in any position. When a key is in both scopes, the command abbreviation
wins in command position and the global one wins elsewhere.

### Options

The `[options]` table turns on highlighting while you type. Each option is off by default, and
an option that is off adds no code to the script.

```toml
[options]
highlight_pending = true          # underline a word while Space would expand it
highlight_expanded = "fg=green"   # color what an expansion inserted, until the next key
```

| Option | `true` means | Effect |
| --- | --- | --- |
| `highlight_pending` | `underline` | Highlight the word left of the cursor while Space would expand it. |
| `highlight_expanded` | `bold` | Highlight the text that Space, `;`, `\|` or `&` just inserted, until the next key. |

Each option takes `true`, `false`, or a zle highlight style such as `fg=cyan,bold`. `man zshzle`
lists the attributes under "Character Highlighting". Highlighting needs zsh 5.9 or later and
works next to zsh-syntax-highlighting.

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
| `abx expand LINE` | Show how the last word of LINE would expand. |
| `abx check` | Validate the config. Warn when a key hides a program on `PATH` or is in both scopes. |
| `abx import zsh-abbr [FILE] [--force] [--dry-run]` | Import zsh-abbr user abbreviations from FILE, or from stdin. |
| `abx import aliases [--force] [--dry-run]` | Import `alias -L` output from stdin. |
| `abx init zsh [--output FILE \| --print-loader]` | Print the zsh script, write it to a cache file, or print the loader. `--output` also writes `FILE.stamp`, which has the mtime of `abx`, for the startup check. |
| `abx schema` | Print the JSON Schema of the config. |
| `abx` | Print a short guide. |

| Flag | Effect |
| --- | --- |
| `--json` | Print one JSON document on stdout. [AGENTS.md](AGENTS.md) documents each one. |
| `--color auto\|always\|never` | Color human output. `auto` colors a terminal unless `NO_COLOR` is non-empty. Put it before the command, as in `abx --color always ls`, so that `abx add ll --color` adds an expansion. |

The exit code is 0 on success, 1 for a user or config error or a failed `doctor` check, and 2 for
a usage error. A config error names the file, line and column and shows the line. Where abx knows
the fix, a `hint:` line gives it.

## How it works

abx runs no background process. `abx init zsh` reads the config and prints a zsh script. The
script holds your abbreviations in associative arrays, one per scope, and defines the widgets
that expand them.

- **Keypress.** A trigger key runs `_abx_expand`. It finds the word with one pattern removal and
  looks it up in one or two arrays. Only on a match does it check command position and ask zsh's
  lexer whether the word is inside a quote. No process starts.
- **Startup.** The loader sources a cached script of about 9 KB for 100 abbreviations and copies
  the main keymap. The script then checks, with zsh builtins only, that the shell would run the
  same `abx` file and read the same config file as the ones that built the cache. It finds `abx`
  as running it would, works out the config path by the rules under
  [Configuration](#configuration), and compares both files by device and inode. It also compares
  the mtime of `abx` with `FILE.stamp`, so an archive unpacked over `abx` counts as a change. So
  a new shell picks up an upgrade or a home-manager switch, even when the new files keep an old
  mtime. The check takes about 30 µs with 5 directories on `PATH`, 50 µs with 30 and 100 µs with
  100, when `abx` comes near the end: zsh tests each directory before the one that holds `abx`.
  Startup runs `abx` only when the cache does not exist or a check fails, and then once,
  because the rebuild records the new files.
- **Reload.** Before each prompt, a `precmd` hook compares file times with the zsh `-nt` test.
  When the config or the `abx` binary is newer than the cache, or an upgrade has deleted the
  `abx` that built it, the hook rebuilds the cache once. It runs the `abx` that built the cache,
  or the `abx` on `PATH` when that one is gone, with the config the cache was built from. Every
  open shell then sources the new cache at its next prompt.

| Key | Effect |
| --- | --- |
| Space | Expand the word before the cursor, then insert a space. |
| `;` `\|` `&` | Expand the word before the cursor, then insert the character. |
| Enter | Expand the word before the cursor, then run the line. |
| Ctrl+Space | Insert a space without expanding. |

When nothing expands, a trigger key runs what it ran before abx loaded, such as `magic-space`.
So load abx after `bindkey -e` or `bindkey -v`, after your own bindings of these keys, and after
frameworks such as oh-my-zsh. Load abx before zsh-syntax-highlighting. `abx doctor` warns when a
`.zshrc` line after the loader binds a trigger key, or a line before it loads
zsh-syntax-highlighting. `abx setup --write` adds the loader at the end of `.zshrc`, so it tells
you when to move a zsh-syntax-highlighting line below it.

Run `abx expand 'sudo gs'` to see what a line would become without opening zsh.

## Limitations

- A long option with a separate argument ends command position: `sudo --user root gs` does not
  expand. Write `sudo --user=root gs` or `sudo -u root gs`.
- Command position splits words on blanks, so `FOO="a b" gs` does not expand.
- abx binds its keys in the `emacs` and `viins` keymaps. A key binding made after abx loads
  replaces abx for that key.
- `highlight_expanded` does not mark an expansion made by Enter.
- After `\` and a newline, zsh starts a fresh line, so the first word there counts as command
  position.
- `abx expand` approximates zsh's lexer. It knows quotes and backslashes but not `$(` or `${`.
  The zsh widget uses zsh's own lexer.
- Shells that read different configs, through `ABX_CONFIG` or `XDG_CONFIG_HOME`, share one cache.
  Each new shell rebuilds it for its own config, and open shells load that build at their next
  prompt.
- A relative `ABX_CONFIG` names a file in the directory where the shell started. A `cd` does not
  change which file that shell reads.
- When `abx` on `PATH` is a wrapper or a version manager's shim, abx records the shim. A switch to
  another version behind the same shim shows only after the next config edit or rebuild.
- An open shell keeps the `abx` and config it recorded. After a `PATH` or `ABX_CONFIG` change, or
  a home-manager switch that keeps every mtime, a new shell picks up the change.
- Live reload compares file times. On a file system with one-second timestamps, an edit in the
  same second as the cache write waits for the next edit. When the cache's file system cannot
  hold the exact mtime of `abx`, the startup check does not see an `abx` replaced in place.
- `abx add` and `abx rm` edit only `[[abbr]]` tables. They read an `abbr = [...]` inline array
  but do not edit it.

## License

MIT. See [LICENSE](LICENSE).
