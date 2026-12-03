# Sourced by the VHS tapes in this directory. Starts a clean zsh with abx loaded and the
# abbreviations from the given config, so a recording shows no personal setup.
#   source docs/tapes/demo-env.zsh docs/tapes/<name>.toml
emulate -L zsh
local repo=${0:A:h:h:h} config=${1:A}
local root=$(mktemp -d)
mkdir -p $root/home/.config/abx $root/bin $root/home/src/shop/app $root/home/src/engine
cp $config $root/home/.config/abx/config.toml
ln -s ${ABX_BIN:-$repo/target/release/abx} $root/bin/abx
[[ -n $2 ]] && cp ${2:A} $root/home/.zsh_history
cat > $root/home/.zshrc <<ZSHRC
export PATH=$root/bin:\$PATH
PROMPT='%F{blue}%~%f %F{magenta}❯%f '
HISTFILE=\$HOME/.zsh_history
bindkey -e
eval "\$(abx init zsh --print-loader)"
ZSHRC
cd $root/home
HOME=$root/home ZDOTDIR=$root/home XDG_CONFIG_HOME=$root/home/.config \
  XDG_CACHE_HOME=$root/home/.cache exec zsh -i
