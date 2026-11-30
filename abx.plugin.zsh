# abx.plugin.zsh: loads abx from a zsh plugin manager, or from `source /path/to/abx.plugin.zsh`.
# Load it after your key bindings and before zsh-syntax-highlighting.
#
# It runs the abx on PATH, else the abx next to this file, where a release archive puts it.
# Without either, it prints one line to stderr and does nothing else.
if (( ! ${+commands[abx]} )); then
  if [[ -x ${${(%):-%x}:A:h}/abx ]]; then
    path+=(${${(%):-%x}:A:h})
  else
    print -ru2 -- 'abx: abx is not on PATH; see https://github.com/paveg/abx#install'
    return 0
  fi
fi

# The loader below is the one `abx init zsh --print-loader` prints. tests/cli.rs keeps them equal.
# abx: fish-style abbreviations. Sources the cached script and runs abx only
# when the cache is missing; the script regenerates itself when the config changes.
() {
  local cache=${XDG_CACHE_HOME:-$HOME/.cache}/abx/init.zsh
  [[ -r $cache ]] || abx init zsh --output $cache || return
  source $cache
}
