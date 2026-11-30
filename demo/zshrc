# Minimal interactive zsh for the demo recording.
setopt interactive_comments
PROMPT='%F{blue}%~%f %# '
export ABX_CONFIG=$PWD/demo/config.toml
export XDG_CACHE_HOME=$PWD/demo/.cache
path=($PWD/target/release $path)
() {
  local cache=${XDG_CACHE_HOME:-$HOME/.cache}/abx/init.zsh
  [[ -r $cache ]] || abx init zsh --output $cache || return
  source $cache
}
