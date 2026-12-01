# abx.plugin.zsh: loads abx from a zsh plugin manager, or from `source /path/to/abx.plugin.zsh`.
# Load it after your key bindings and before zsh-syntax-highlighting.
#
# It runs the abx on PATH, else the abx next to this file, where a release archive and the Nix
# package put it.
# Without either, it prints one line to stderr and does nothing else.
() {
  emulate -L zsh
  # whence -p finds the abx that running abx would find. no_hash_dirs stops it from reading the
  # PATH directories before abx's into the command hash table. $commands would read all of them.
  setopt no_hash_dirs
  whence -p abx >/dev/null && return
  local dir=${${(%):-%x}:A:h}
  if [[ -f $dir/abx && -x $dir/abx ]]; then
    path+=($dir)
  else
    print -ru2 -- 'abx: abx is not on PATH; see https://github.com/paveg/abx#install'
    return 1
  fi
} || return 0

# The loader below is the one `abx init zsh --print-loader` prints. tests/cli.rs keeps them equal.
# abx: fish-style abbreviations. Sources the cached script and runs abx only
# when the cache is missing or older; the script regenerates itself when the config changes.
() {
  emulate -L zsh -o no_hash_dirs -o no_nomatch
  local cache=${XDG_CACHE_HOME:-$HOME/.cache}/abx/init.zsh exe==abx
  [[ -r $cache ]] || abx init zsh --output $cache || return
  source $cache
  (( ${+_abx_id} )) || [[ $exe == '=abx' || $exe:A == ${_abx_bin-} ]] ||
    { abx init zsh --output $cache && source $cache }
}
