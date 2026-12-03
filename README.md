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

The flake also exports `overlays.default`, which adds `pkgs.abx`.

#### home-manager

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

### Cargo

abx is not on crates.io yet. Build it with a Rust toolchain:

```sh
cargo install --git https://github.com/paveg/abx
```

### Release archive

Each [release](https://github.com/paveg/abx/releases) has a `.tar.gz` for Linux (static, x86_64 and
arm64) and macOS (x86_64 and arm64), and a checksums file. An archive unpacks into a directory
named after it, such as `abx_X.Y.Z_linux_amd64/`, that holds `abx`, `abx.plugin.zsh`, `README.md`
and `LICENSE`. Put `abx` in a directory on your `PATH`, or unpack the archive anywhere and source
the `abx.plugin.zsh` in that directory, which finds the `abx` next to it. The macOS `abx` needs
macOS 11 or later on Apple silicon, and macOS 10.12 or later on Intel.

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

### Find abbreviations in your history

`abx suggest` reads your zsh history and ranks the commands you type often by how many
characters an abbreviation would save:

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

## Configuration

abx reads `$ABX_CONFIG`, else `$XDG_CONFIG_HOME/abx/config.toml`, else
`~/.config/abx/config.toml`. A relative `ABX_CONFIG` names a file in the directory where the
shell loaded abx, and the shell makes it absolute at its first prompt, so `abx` commands run
after a `cd` read the same file. A missing file means no abbreviations. `abx add` and `abx rm`
edit the file in place and keep your comments. They write through symlinks, so a config in a
dotfiles repository stays linked. `abx schema` prints the JSON Schema of the file.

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
| `dir` | Expand only in this directory and the directories inside it. See [Per-directory abbreviations](#per-directory-abbreviations). |

### Per-directory abbreviations

Some abbreviations only make sense in one project. `dir` limits an entry to a directory and
everything below it:

```toml
[[abbr]]
key = "t"
expand = "make test"

[[abbr]]
key = "t"
expand = "bin/rails test"
dir = "~/src/shop"

[[abbr]]
key = "t"
expand = "cargo nextest run"
dir = "~/src/engine"
```

In `~/src/shop/app`, `t` expands to `bin/rails test`. Outside both projects it expands to `make
test`. `dir` is an absolute path, or starts with `~/` for your home directory. A key appears once
per scope and directory. When several entries for a key match the current directory, the
innermost directory wins, then the entry without `dir`.

The directory is compared with `$PWD` as text, so a symlinked directory matches by the path you
`cd` into, as zsh shows it. Switching costs nothing per keystroke: the script keeps one table per
directory, and a `chpwd` hook picks the one for `$PWD` when you `cd`, without starting a
process. A config without `dir` entries installs no hook. `abx ls` lists these entries under
their directory, `abx check` checks them too, and `abx expand LINE --dir DIR` shows how LINE
would expand in DIR. `abx add` and `abx rm` edit only entries without `dir`; write entries with
`dir` by hand.

### Cursor marker

The first lone `%` in `expand` marks where the cursor lands. The trigger key is then not
inserted, so Space adds no space and Enter does not run the line. Write `%%` for a literal `%`. A
second lone `%` is an error, so write `date +%%F`, not `date +%F`. `abx ls` colors the marker.

### Command and global scope

A command abbreviation expands only in command position: at the start of the line, or after `;`,
`|`, `&`, `&&`, `||`, a subshell's `(`, a function's `()` or a newline. Assignments such as
`FOO=1`, `FOO=$(pwd)` or `arr=(a b)`, redirections such as `>out`, keywords such as `if`, `time`
and `coproc`, and precommands such as `sudo -u root` and `env -i` keep command position. A
redirection's file, a word inside `[[ ]]`, `(( ))`, `arr=( )` or an unfinished `$(`, and a word
after `builtin`, `command -v` or `-V`, or `sudo -e`, `-l`, `-v` or `-K` are not commands. A
global abbreviation expands in any position. When a key is in both scopes, the command
abbreviation wins in command position and the global one wins elsewhere.

Either scope expands only when the word ends at the cursor, with nothing, whitespace, `;`, `|`,
`&` or `)` to its right, and only at the primary prompt. Moving the cursor back with Ctrl+A to type in front of a word leaves
it alone, and so does a continuation line, such as the body of a heredoc, a line inside an open
quote or the line after a trailing `\` or `|`, and `vared`. There a trigger key runs what it ran
before abx loaded.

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

## How it works

abx runs no background process. `abx init zsh` reads the config and prints a zsh script. The
script holds your abbreviations in associative arrays, one per scope, and defines the widgets
that expand them.

- **Keypress.** A trigger key runs `_abx_expand`. It finds the word with one pattern removal and
  looks it up in one or two arrays. Only on a match does it check command position and ask zsh's
  lexer whether the word is inside a quote. No process starts.
- **Startup.** The loader sources a cached script of about 9 KB for 100 abbreviations and copies
  the main keymap. It runs `abx` only when the cache does not exist, or when an abx from before
  the `precmd` hook below wrote it.
- **Reload.** Before each prompt, the first one included, a `precmd` hook stats two files: the
  `abx` that the shell finds on `PATH`, and the config that abx reads, through an exported
  `ABX_CONFIG` or `XDG_CONFIG_HOME` or else `~/.config`. It compares their inode, size, mode,
  owner and modification and change times with those of the files the cache was built from.
  When anything differs, because you edited, created, removed or replaced the config, upgraded
  or moved `abx`, or exported another `ABX_CONFIG`, the hook runs that `abx` once to rebuild the
  cache, or only sources it when another shell has already rebuilt it. Every open shell then
  sources the new cache at its next prompt, and so it does after you rebuild the cache with
  `abx init zsh --output`. A rebuild that fails, for example on a config error, prints the error
  once, in the first shell that tries it, and every shell keeps the last good abbreviations and
  runs no `abx` until a file changes again. When nothing changed,
  the hook costs a `PATH` lookup and three `stat` calls, and starts no process.

| Key | Effect |
| --- | --- |
| Space | Expand the word before the cursor, then insert a space. |
| `;` `\|` `&` | Expand the word before the cursor, then insert the character. |
| Enter | Expand the word before the cursor, then run the line. |

abx binds no key to insert a space without expanding, so Ctrl+Space keeps its own binding, such
as `set-mark-command` in the `emacs` keymap. To get one, bind the `abx-literal-space` widget after
the loader, for example `bindkey '^ ' abx-literal-space`.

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
- The shell that loads abx exports `_abx_gen`, `_abx_pid` and `_abx_exe`, so every command it
  starts sees them in its environment. `abx doctor` reads them to check the shell it runs in.
- abx binds its keys in the `emacs` and `viins` keymaps. A key binding made after abx loads
  replaces abx for that key.
- `highlight_expanded` does not mark an expansion made by Enter.
- Nothing expands on a continuation line, the line zsh reads after Enter when a command is not
  finished, such as the next line of a `for` loop or of a line ended by `\` or `|`.
- A command of several lines brought back into one buffer, by Esc+Q (`push-line-or-edit`),
  history or Ctrl+V Ctrl+J, is one line at the primary prompt. There a word in a heredoc body
  can expand.
- `abx expand` approximates zsh's lexer: quotes, escapes, `$(`, `${`, `$[`, `<(`, `case` inside
  `$(`, glob groups and operators. The zsh widget uses zsh's own lexer, so a line that is not valid shell syntax can
  get different answers from the two.
- Nothing expands inside an unfinished `$(`, `<(` or `${`, such as `echo $(gs`.
- `abx expand` treats LINE as a whole line at the primary prompt with the cursor at its end. It
  does not see the cursor, the lines of an unfinished command or `vared`, which the widget checks.
- The `precmd` hook compares times to the second. A config or `abx` rewritten in place, keeping
  its inode and size, in the same second as its previous change goes unnoticed until the next
  change. A rewrite a second later is noticed, even with the old modification time restored,
  and so is a new file renamed over the old one, as most editors and installers do.
- A version manager's shim, such as one from mise or asdf, stays the same file when you switch
  versions, so the hook does not notice the switch. Run
  `abx init zsh --output "${XDG_CACHE_HOME:-$HOME/.cache}/abx/init.zsh"` after one.
- A `.zshrc` loader from an older abx keeps the cache that abx wrote, and that cache's hook
  compares modification times, which can miss a Nix upgrade. `abx doctor` reports such a cache.
  Run the command it gives once; `abx setup --write` updates a loader that setup added.
- The hook needs the `zsh/stat` module, which zsh ships. Without it, the hook checks nothing:
  run the command above, then start a new shell.
- Shells that read different configs, through different `ABX_CONFIG` values, share one cache
  file. A new shell whose config is not the one the cache was last built for rebuilds it at its
  first prompt. Give each its own `XDG_CACHE_HOME` to avoid that.
- `abx add` and `abx rm` edit only `[[abbr]]` tables. They read an `abbr = [...]` inline array
  but do not edit it.

## License

MIT. See [LICENSE](LICENSE).
