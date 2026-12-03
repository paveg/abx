# How abx works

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

