# abx

Fish-style abbreviations for zsh. Type `gs`, press Space, and the line reads `git status `.
The history keeps what actually ran, not the shorthand.

abx is MIT-licensed and written from scratch in Rust. It is a permissive alternative to
existing zsh abbreviation plugins, built for low keypress latency and fast startup.

## How it works

abx is a compiler, not a daemon. `abx init zsh` reads your config and prints a self-contained
zsh script. The script holds your abbreviations in two associative arrays, one per scope, and
defines the widgets that expand them.

When you press a trigger key, zsh looks up the word in those arrays with builtins and parameter
expansion only. No process starts, no subshell runs, and no external command executes. The
`abx` binary runs only when the script must be regenerated.

## Install

```sh
cargo install --git https://github.com/paveg/abx
```

## Set up zsh

Append the loader to your `.zshrc`:

```sh
abx init zsh --print-loader >> ~/.zshrc
```

The loader looks like this:

```zsh
() {
  local cache=${XDG_CACHE_HOME:-$HOME/.cache}/abx/init.zsh
  [[ -r $cache ]] || abx init zsh --output $cache || return
  source $cache
}
```

At startup it sources the cached script and runs `abx` only when the cache does not exist. The
cached script adds a `precmd` hook. Before each prompt, the hook compares file times with the
zsh `-nt` test, which needs no fork. When the config or the `abx` binary is newer than the cache,
the hook runs `abx` once to regenerate the cache. Every open shell then reloads the new cache at
its next prompt. So `abx add` in one terminal takes effect in all of them.

Load abx after `bindkey -e` or `bindkey -v`, after your own bindings of Space, `;`, `|` and `&`,
and after any framework that binds them, such as oh-my-zsh. abx records what these keys run when
it loads, and a key that does not expand still runs it. Load abx before zsh-syntax-highlighting.

## Configure

abx reads `$ABX_CONFIG`, else `$XDG_CONFIG_HOME/abx/config.toml`, else
`~/.config/abx/config.toml`. A missing file means no abbreviations.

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
global = true                    # expand anywhere, not only as a command
```

- `key` is the word you type. It cannot be empty or contain whitespace, control characters, or
  any of these characters: `;` `|` `&` `(` `)` `<` `>` `'` `"` `` ` `` `\`.
- `expand` is the replacement text. The first lone `%` marks where the cursor goes. Write `%%`
  for a literal `%`. A second lone `%` is an error, so `date +%F` must be written `date +%%F`.
- `global = true` lets the abbreviation expand in any position. Without it, the abbreviation
  expands only in command position.
- A key may appear once per scope. A duplicate is an error that names both lines.

`abx add` and `abx rm` edit the file in place and keep your comments and formatting. They write
through symlinks, so a config managed by a dotfiles repository stays linked. `abx schema` prints
the JSON Schema of the file.

### Options

The `[options]` table turns on visual feedback while you type. Every option is off by default.
An option that is off adds no code to the keystroke path and installs no hook.

```toml
[options]
highlight_pending = true          # underline a word while Space would expand it
highlight_expanded = "fg=green"   # color what an expansion inserted, until the next key
```

| Option | `true` means | Effect |
| --- | --- | --- |
| `highlight_pending` | `underline` | Highlight the word left of the cursor while it is an abbreviation that Space would expand there. |
| `highlight_expanded` | `bold` | Highlight the text that Space, `;`, `\|` or `&` just inserted. The highlight ends at the next key. |

Each option takes `true`, `false`, or a zle highlight style. A style is a list of attributes
joined by commas, such as `bold`, `underline`, `standout`, `fg=COLOR` and `bg=COLOR`. A color is
a name, a number from 0 to 255, or `#rrggbb`. `man zshzle` lists them under "Character
Highlighting".

Highlighting needs zsh 5.9 or later. It runs from a `zle-line-pre-redraw` hook added with
`add-zle-hook-widget`, so other hooks keep running. abx marks its `region_highlight` entries with
`memo=abx` and removes only those, so it works next to zsh-syntax-highlighting.

## Expansion rules

| Key | Effect |
| --- | --- |
| Space | Expand the word before the cursor, then insert a space. When nothing expands, run what Space ran before abx loaded, such as `magic-space`. |
| `;` `\|` `&` | Expand the word before the cursor, then insert the character. When nothing expands, run what the key ran before abx loaded. |
| Enter | Expand the word before the cursor, then run the line. |
| Ctrl+Space | Insert a space without expanding. |

- The word is the text after the last whitespace or separator (`;`, `|`, `&` or `(`) before the
  cursor, so `ls;gs` expands `gs`.
- A word is in command position at the start of the line or after `;`, `|`, `&`, `&&`, `||`,
  `(` or a newline. These words before it keep it in command position:
  - Variable assignments, as in `FOO=1 gs` and `A=1 B+=2 gs`.
  - The keywords `if`, `then`, `else`, `elif`, `do`, `while`, `until`, `!`, `{` and `time`.
  - The precommands `sudo`, `env`, `exec`, `command`, `builtin`, `nocorrect` and `noglob`, with
    their options. So `sudo gs`, `sudo -E gs`, `sudo -u root gs` and `env -i gs` all expand. In
    `sudo -u gs`, the word `gs` is the argument of `-u`, so it does not expand.
- When a key exists in both scopes, the command abbreviation wins in command position and the
  global one wins elsewhere.
- A word inside an open quote, or glued to the previous word by an escaped space, does not
  expand. The zsh side asks zsh's own lexer through `${(z)LBUFFER}`.
- When the expansion has a cursor marker, the trigger key is consumed. Space inserts no space,
  and Enter does not run the line, so you can type the commit message first.

Run `abx expand 'sudo gs'` to see what a line would become without opening zsh.

## Commands

| Command | Purpose |
| --- | --- |
| `abx init zsh` | Print the zsh script. |
| `abx init zsh --output FILE` | Write the script to FILE and enable live reload. |
| `abx init zsh --print-loader` | Print the `.zshrc` loader. |
| `abx add KEY EXPANSION [--global] [--force] [--dry-run]` | Add an abbreviation. Adding an identical one again succeeds and changes nothing. |
| `abx rm KEY [--global] [--dry-run]` | Remove an abbreviation. Removing a missing one succeeds. |
| `abx ls` | List abbreviations, command scope first, each sorted by key. |
| `abx expand LINE` | Show how the last word of LINE would expand. |
| `abx check` | Validate the config. Warn when a command key hides a program on `PATH`, or a key is in both scopes. |
| `abx schema` | Print the config's JSON Schema. |
| `abx import zsh-abbr [FILE] [--force] [--dry-run]` | Import lines like `abbr "gs"="git status"` and `abbr -g "G"="\| grep"`. Reads stdin without FILE. |
| `abx import aliases [--force] [--dry-run]` | Import `alias` output from stdin. |

Every command accepts `--json`. The exit code is 0 on success, 1 for a user or config error,
and 2 for a usage error. [AGENTS.md](AGENTS.md) documents the JSON output.

### Import

```sh
abx import zsh-abbr ~/.config/zsh-abbr/user-abbreviations
alias -L | abx import aliases
```

Import adds every entry or none. An entry that conflicts with a different existing expansion
stops the import unless you pass `--force`. Imported text is literal, so a `%` in an alias is
stored as `%%`. Use `alias -L` rather than `alias`, because plain `alias` output does not mark
global aliases. Suffix aliases are skipped.

## Performance

The keypress path is the generated zsh function `_abx_expand`. It does one pattern removal to
find the word and one or two hash lookups. Only when a key matches does it check command
position and run zsh's lexer on the line. A word that is not a key costs the lookup and nothing
else.

With a highlight option on, the `zle-line-pre-redraw` hook runs before every redraw. It does the
same lookup as a trigger key and touches `region_highlight` only when abx has an entry to add or
remove.

The precmd hook costs up to five `stat` calls and one short read of the cache's first line.
Startup costs one `source` of a script of about 9 KB for 100 abbreviations. In an interactive
shell, abx also copies the main keymap (`bindkey -N`). The first Space, `;`, `|` or `&` that
does not expand reads from that copy what the key ran before, once per shell, through a temp
file and without starting a process.

Measured on Linux, x86_64, with 100 abbreviations:

| What | Result |
| --- | --- |
| Release binary size | 1.16 MB |
| `abx init zsh --output`, including process spawn | 2.4 ms median of 51 runs. A bare `/bin/true` spawn is 1.1 ms. |

CI runs `bench/bench.zsh` on every push and posts per-call expansion cost, highlight hook cost,
precmd cost and added startup time to the job summary. Run it yourself with
`zsh -f bench/bench.zsh target/release/abx`.

## Limitations

- abx knows which short options of `sudo`, `env` and `exec` take an argument, from a table in
  `src/line.rs`. A long option with a separate argument, as in `sudo --user root gs`, ends command
  position. Write `sudo --user=root gs` or `sudo -u root gs`.
- Command position splits words on blanks. An assignment whose quoted value holds a blank, as in
  `FOO="a b" gs`, ends command position.
- abx binds Space, `;`, `|`, `&` and Ctrl+Space in the `emacs` and `viins` keymaps. A key that
  does not expand runs the widget it had in the `main` keymap when abx loaded. A builtin widget
  runs without wrappers, so `magic-space` runs as `.magic-space`. A binding made after abx loads
  replaces abx for that key. Enter is handled by wrapping the `accept-line` widget, so other
  wrappers keep working.
- `highlight_expanded` marks expansions made by Space, `;`, `|` and `&`. An expansion made by
  Enter is not highlighted. On zsh older than 5.9, both highlight options do nothing.
- After `\` and a newline, zsh starts a fresh line, so the first word there counts as command
  position.
- `abx expand` approximates zsh's lexer. It knows quotes and backslashes but not `$(` or
  `${`. The zsh widget uses zsh's own lexer.
- The cache records the config path it was built from. After you change `ABX_CONFIG`, delete the
  cache or run `abx init zsh --output` on it.
- Live reload compares file modification times. On a file system with one-second timestamps, an
  edit in the same second as the cache write can wait until the next edit.
- `abx add` and `abx rm` edit only `[[abbr]]` tables. An `abbr = [...]` inline array is read but
  not edited.

## License

MIT. See [LICENSE](LICENSE).
