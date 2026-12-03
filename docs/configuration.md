# Configure abx

abx reads `$ABX_CONFIG`, else `$XDG_CONFIG_HOME/abx/config.toml`, else
`~/.config/abx/config.toml`. A relative `ABX_CONFIG` names a file in the directory where the
shell loaded abx, and the shell makes it absolute at its first prompt, so `abx` commands run
after a `cd` read the same file. A missing file means no abbreviations. `abx add` and `abx rm`
edit the file in place and keep your comments. They write through symlinks, so a config in a
dotfiles repository stays linked. `abx schema` prints the JSON Schema of the file.

## Abbreviations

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

## Per-directory abbreviations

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

## Cursor marker

The first lone `%` in `expand` marks where the cursor lands. The trigger key is then not
inserted, so Space adds no space and Enter does not run the line. Write `%%` for a literal `%`. A
second lone `%` is an error, so write `date +%%F`, not `date +%F`. `abx ls` colors the marker.

## Command and global scope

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

## Options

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

