#!/usr/bin/env zsh
# Experiment: which part of the generated script costs startup time.
# usage: zsh -f exp/startup.zsh NEW_ABX OLD_ABX
emulate -R zsh
zmodload zsh/mathfunc
zmodload zsh/datetime
NEW=$1 OLD=$2
T=$(mktemp -d) ; export HOME=$T XDG_CACHE_HOME=$T/cache ABX_CONFIG=$T/config.toml
for (( i = 1; i <= 90; i++ )); do print -r -- "[[abbr]]"$'\n'"key = \"c$i\""$'\n'"expand = \"command-$i --flag value\""$'\n'; done > $ABX_CONFIG
for (( i = 1; i <= 10; i++ )); do print -r -- "[[abbr]]"$'\n'"key = \"G$i\""$'\n'"expand = \"| grep -e pattern-$i\""$'\n'"global = true"$'\n'; done >> $ABX_CONFIG
$NEW init zsh --output $T/new.zsh
$OLD init zsh --output $T/old.zsh
# Variants of the new script.
sed '/zmodload -F zsh\/files/d' $T/new.zsh > $T/new-nozf.zsh
awk '/typeset -gA _abx_next/{skip=1} skip&&/for km in emacs viins/{skip=0} !skip' $T/new.zsh > $T/new-nobind.zsh
sed 's/^  _abx_sync$/  :/; /precmd_functions+=(_abx_sync)/d' $T/new.zsh > $T/new-nosync.zsh
sed 's/^  _abx_sync$/  :/; /precmd_functions+=(_abx_sync)/d' $T/old.zsh > $T/old-nosync.zsh
typeset -A dirs
variants=(none old new new-nozf new-nobind new-nosync old-nosync)
for v in $variants; do
  mkdir -p $T/d-$v
  if [[ $v == none ]]; then : > $T/d-$v/.zshrc; else print -r -- "source $T/$v.zsh" > $T/d-$v/.zshrc; fi
done
typeset -A samples
for (( r = 1; r <= 31; r++ )); do
  for v in $variants; do
    float t0=$EPOCHREALTIME
    ZDOTDIR=$T/d-$v zsh -d -i -c exit </dev/null >/dev/null 2>&1
    integer us=$(( (EPOCHREALTIME - t0) * 1000000 )); samples[$v]+=" $us"
  done
done
for v in $variants; do
  s=(${(n)=samples[$v]}); print -r -- "$v median_us=${s[16]} min=${s[1]} max=${s[-1]}"
done
wc -c $T/new.zsh $T/old.zsh
grep -n "_abx_sync$\|precmd_functions" $T/new.zsh | head
