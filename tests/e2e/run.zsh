#!/usr/bin/env zsh
# End-to-end tests: start an interactive zsh under zsh/zpty with the abx loader in its .zshrc,
# type keys, and check what abx's widgets left in the line.
#
#   ABX_BIN=/path/to/abx zsh -f tests/e2e/run.zsh
#
# The child shell reports through files, not terminal output: ^Xr writes $BUFFER, $CURSOR and
# region_highlight and clears the line, preexec writes the line about to run, and zle-line-init
# marks each new prompt so keys are only sent while ZLE is reading. Output is TAP.

emulate -R zsh
zmodload zsh/zpty zsh/zselect zsh/datetime zsh/mapfile || exit 1

if [[ ! -x ${ABX_BIN-} ]]; then
  print -u2 -r -- "ABX_BIN must point to the abx binary"
  exit 1
fi
ABX_BIN=${ABX_BIN:A}
repo=${0:A:h:h:h}
T=$(mktemp -d "${TMPDIR:-/tmp}/abx-e2e.XXXXXX") || exit 1
T=${T:A}
trap 'zpty -d abx 2>/dev/null; rm -rf -- $T' EXIT

export HOME=$T/home ZDOTDIR=$T/home XDG_CONFIG_HOME=$T/config XDG_CACHE_HOME=$T/cache
export ABX_CONFIG=$T/config/abx/config.toml TERM=xterm COLUMNS=200 LINES=50
path=(${ABX_BIN:h} $path)
mkdir -p $HOME || exit 1

cfg() {
  $ABX_BIN "$@" >/dev/null || { print -u2 -r -- "setup failed: abx $*"; exit 1; }
}

# Quotes, $, backticks, backslash, history characters, %%, a tab and a newline.
special_raw='echo '\''it'\''"'\''"'\''s'\'' "$HOME" `id` $(x) \ !! 100%% done'$'\t''tab'$'\n''line2 ;|&'
special_want=${special_raw//\%\%/%}

cfg add gs 'git status'
cfg add gcm 'git commit -m "%"'
cfg add G '| grep' --global
cfg add .. 'cd ..'
cfg add 'g*' 'echo glob'
cfg add sp $special_raw

{
  print -r -- "typeset -g T=${(q)T}"
  cat <<'EOF'
PS1='abx-e2e> '
bindkey -e
# A user accept-line wrapper defined before abx loads; abx must keep calling it.
_t_user_accept() { : >| $T/user-accept; zle .accept-line; }
zle -N accept-line _t_user_accept
# Bindings made before abx loads. abx must run them when the key does not expand.
bindkey ' ' magic-space
_t_amp() { : >| $T/amp; zle .self-insert; }
zle -N _t_amp
bindkey '&' _t_amp
# Another plugin's pre-redraw hook that owns one region_highlight entry. abx must chain with it
# and leave its entry alone.
autoload -Uz add-zle-hook-widget
_t_redraw() {
  : >| $T/user-redraw
  region_highlight=("${(@)region_highlight:#*memo=t}" "0 1 bold memo=t")
}
zle -N _t_redraw
add-zle-hook-widget line-pre-redraw _t_redraw
EOF
} > $HOME/.zshrc
# abx setup appends the loader in its marker block, as a user would add it.
$ABX_BIN setup --write >/dev/null || { print -u2 -r -- "setup failed: abx setup --write"; exit 1; }
{
  cat <<'EOF'
typeset -gi _t_n=0 _t_inits=0
_t_report() {
  (( ++_t_n ))
  print -rn -- $BUFFER >| $T/r$_t_n.buf
  print -rn -- $CURSOR >| $T/r$_t_n.cur
  # Unowned entries, then the test hook's, then abx's: a fixed order that needs no sort.
  local -a hl=(${region_highlight:#*memo=(t|abx)} ${(M)region_highlight:#*memo=t}
    ${(M)region_highlight:#*memo=abx})
  print -rn -- ${(j:;:)hl} >| $T/r$_t_n.hl
  : >| $T/r$_t_n.done
  BUFFER=
}
zle -N _t_report
bindkey '^Xr' _t_report
_t_line_init() { : >| $T/init$(( ++_t_inits )); }
zle -N zle-line-init _t_line_init
preexec() {
  (( ++_t_n ))
  print -rn -- ${1%$'\n'} >| $T/r$_t_n.buf
  print -rn -- -1 >| $T/r$_t_n.cur
  : >| $T/r$_t_n.hl
  : >| $T/r$_t_n.done
}
git() { :; }
EOF
} >> $HOME/.zshrc

integer n=0 inits=0 fails=0 total=0

t_drain() {
  local chunk
  while zpty -rt abx chunk 2>/dev/null; do :; done
  return 0
}

# Wait up to 10 s for file $1, draining the terminal meanwhile.
t_wait_file() {
  float deadline=$(( EPOCHREALTIME + 10 ))
  until [[ -e $1 ]]; do
    t_drain
    (( EPOCHREALTIME < deadline )) || return 1
    zselect -t 1
  done
  return 0
}

t_ready() {
  (( ++inits ))
  if ! t_wait_file $T/init$inits; then
    print -r -- "Bail out! zle did not start reading line $inits"
    exit 1
  fi
}

t_result() {
  local name=$1
  shift
  (( ++total ))
  if (( $1 )); then
    print -r -- "ok $total - $name"
  else
    print -r -- "not ok $total - $name"
    shift
    local line
    for line in "$@"; do print -r -- "#   $line"; done
    (( ++fails ))
  fi
}

# t_expect NAME WANT [CURSOR [HIGHLIGHT]]: check the next report against WANT and, if given,
# CURSOR and HIGHLIGHT, the region_highlight entries joined by ";".
t_expect() {
  local name=$1 want=$2 want_cursor=${3-} want_hl=${4-}
  integer check_hl=$(( $# >= 4 ))
  (( ++n ))
  if ! t_wait_file $T/r$n.done; then
    t_result $name 0 "no report from the shell"
    return
  fi
  local got=$mapfile[$T/r$n.buf] cursor=$mapfile[$T/r$n.cur] hl=$mapfile[$T/r$n.hl]
  integer pass=0
  [[ $got == "$want" && ( -z $want_cursor || $cursor == $want_cursor ) ]] &&
    { (( ! check_hl )) || [[ $hl == "$want_hl" ]]; } && pass=1
  local want_desc="want: ${(qqqq)want} cursor ${want_cursor:-any}"
  (( check_hl )) && want_desc+=" highlight ${(qqqq)want_hl}"
  t_result $name $pass $want_desc "got:  ${(qqqq)got} cursor $cursor highlight ${(qqqq)hl}"
}

t_type() {
  zpty -w -n abx "$1"
}

# t_line NAME KEYS WANT [CURSOR [HIGHLIGHT]]: type KEYS, then ^Xr to report the line.
t_line() {
  t_type "$2"$'\x18r'
  t_expect "$1" "${@[3,-1]}"
}

# exec: otherwise a forked copy of this script waits on zsh and, when zpty -d ends it, runs the
# EXIT trap above, which deletes $T under the tests that follow.
if ! zpty abx "exec ${(q)commands[zsh]:-zsh} -d -i"; then
  print -r -- "Bail out! cannot start zsh under zpty"
  exit 1
fi
t_ready

t_line 'command abbreviation expands on space' 'gs ' 'git status ' 11
t_line 'command abbreviation stays put in argument position' 'echo gs ' 'echo gs ' 8
t_line 'global abbreviation expands in argument position' 'ls G ' 'ls | grep ' 10
t_line 'expands after sudo' 'sudo gs ' 'sudo git status ' 16
t_line 'expands after a pipe' 'ls | gs ' 'ls | git status ' 16
t_line 'expands after &&' 'make && gs ' 'make && git status ' 19
t_line 'expands after an assignment' 'FOO=1 gs ' 'FOO=1 git status ' 17
t_line 'expands after two assignments' 'A=1 B=2 gs ' 'A=1 B=2 git status ' 19
t_line 'expands after a sudo option and its argument' 'sudo -u root gs ' 'sudo -u root git status ' 24
t_line 'expands after a sudo flag' 'sudo -E gs ' 'sudo -E git status ' 19
t_line 'expands after an env flag' 'env -i gs ' 'env -i git status ' 18
t_line 'an option argument is not in command position' 'sudo -u gs ' 'sudo -u gs ' 11
t_line 'expands after if' 'if gs ' 'if git status ' 14
t_line 'expands after do' 'while true; do gs ' 'while true; do git status ' 26
t_line 'expands after !' '! gs ' '! git status ' 13
t_line 'expands after {' '{ gs ' '{ git status ' 13
t_line 'expands after time' 'time gs ' 'time git status ' 16
t_line 'semicolon triggers expansion' 'gs;' 'git status;' 11
t_line 'pipe triggers expansion' 'gs|' 'git status|' 11
t_line 'ampersand triggers expansion' 'gs&' 'git status&' 11
t_line 'expands right after a semicolon' 'ls;gs ' 'ls;git status ' 14
t_line 'expands right after &&' 'a&&gs ' 'a&&git status ' 14
t_line 'expands right after a pipe' 'a|gs ' 'a|git status ' 13
t_line 'cursor marker places the cursor and drops the space' 'gcm ' 'git commit -m ""' 15
t_line 'typing continues at the cursor marker' 'gcm fix' 'git commit -m "fix"' 18
t_line 'ctrl+space inserts a space without expanding' 'gs'$'\0' 'gs ' 3
t_line 'no expansion inside an open quote' 'echo "a G ' 'echo "a G ' 10
t_line 'keys may contain dots' '.. ' 'cd .. ' 6
t_line 'keys may contain glob characters' 'g* ' 'echo glob ' 10
t_line 'special characters round-trip exactly' 'sp ' "$special_want " $(( ${#special_want} + 1 ))

t_line 'enter at a cursor marker expands without running the line' 'gcm'$'\r' 'git commit -m ""' 15

t_type 'gs'$'\r'
t_expect 'enter expands, then runs the line' 'git status'
t_ready
integer wrapped=0
[[ -e $T/user-accept ]] && wrapped=1
t_result "a user's accept-line wrapper still runs" $wrapped
t_line 'space that does not expand still runs magic-space' 'echo !! ' 'echo git status ' 16

rm -f -- $T/amp
t_line 'a key that does not expand runs its previous widget' 'x&' 'x&' 2
integer amp=0
[[ -e $T/amp ]] && amp=1
t_result 'the widget bound to & before abx ran' $amp
rm -f -- $T/amp
t_line 'a key that expands inserts itself' 'gs&' 'git status&' 11
amp=0
[[ -e $T/amp ]] && amp=1
t_result 'the widget bound to & before abx did not run after an expansion' $(( ! amp ))

# Coarse file timestamps: make the config edit land in a later second than the cache write.
zselect -t 110
cfg add newkey 'new expansion'
cfg rm gs
print -r -- $'\n[options]\nhighlight_pending = true\nhighlight_expanded = "standout"' >> $ABX_CONFIG
t_type 'true'$'\r'
t_expect 'a command runs after the config changes' 'true'
t_ready
t_line 'abx add takes effect at the next prompt' 'newkey ' 'new expansion ' 14
t_line 'abx rm takes effect at the next prompt' 'gs ' 'gs ' 3

# Highlighting, turned on by the reload above. 0 1 bold memo=t belongs to the other hook.
rm -f -- $T/user-redraw
t_line 'highlight_pending marks a command abbreviation' 'newkey' 'newkey' 6 \
  '0 1 bold memo=t;0 6 underline memo=abx'
integer redraw=0
[[ -e $T/user-redraw ]] && redraw=1
t_result 'a pre-redraw hook added before abx still runs' $redraw
t_line 'highlight_pending marks a global abbreviation' 'ls G' 'ls G' 4 \
  '0 1 bold memo=t;3 4 underline memo=abx'
t_line 'highlight_pending skips a command abbreviation in argument position' 'echo newkey' \
  'echo newkey' 11 '0 1 bold memo=t'
t_line 'highlight_expanded marks the expansion' 'newkey ' 'new expansion ' 14 \
  '0 1 bold memo=t;0 13 standout memo=abx'
t_line 'highlight_expanded clears at the next key' 'newkey x' 'new expansion x' 15 '0 1 bold memo=t'

# abx doctor, run from the shell, sees the generation the script exports and finds every piece.
t_type 'abx doctor --json >| $T/doctor.json'$'\r'
t_expect 'doctor runs in a shell that loaded abx' 'abx doctor --json >| $T/doctor.json'
t_ready
doctor=${mapfile[$T/doctor.json]-}
integer shell_ok=0 all_ok=0
[[ $doctor =~ '"name": "shell",[[:space:]]+"status": "pass"' ]] && shell_ok=1
[[ $doctor =~ '"ok": true' ]] && all_ok=1
t_result 'doctor sees abx loaded in the shell' $shell_ok "got: $doctor"
t_result 'doctor passes every check in a shell set up by abx setup' $all_ok "got: $doctor"

# A shell started from the loaded one inherits _abx_gen without loading abx, so doctor run from
# it cannot tell. The trailing : keeps zsh -c from replacing itself with abx.
t_type 'zsh -fc "abx doctor --json >| $T/doctor-child.json; :"'$'\r'
t_expect 'doctor runs in a child shell' 'zsh -fc "abx doctor --json >| $T/doctor-child.json; :"'
t_ready
doctor=${mapfile[$T/doctor-child.json]-}
integer shell_skip=0
[[ $doctor =~ '"name": "shell",[[:space:]]+"status": "skip"' ]] && shell_skip=1
t_result 'doctor in a child shell does not claim abx is loaded there' $shell_skip "got: $doctor"

# An upgrade that deletes the abx which built the cache: the next prompt rebuilds the cache with
# the abx on PATH. First another copy builds it, and the shell reloads it at the next prompt.
cache=$XDG_CACHE_HOME/abx/init.zsh
cp -- $ABX_BIN $T/abx-old && $T/abx-old init zsh --output $cache || exit 1
t_type 'true'$'\r'
t_expect 'a command runs after another abx rebuilt the cache' 'true'
t_ready
rm -f -- $T/abx-old
t_type 'true'$'\r'
t_expect 'a command runs after the abx that built the cache is gone' 'true'
t_ready
integer rebuilt=0
[[ $mapfile[$cache] == *" _abx_bin=${(qq)ABX_BIN}"* ]] && rebuilt=1
t_result 'the next prompt rebuilds a cache whose abx is gone' $rebuilt \
  "got: ${(M)${(f)mapfile[$cache]}:#*_abx_bin=*}"

zpty -d abx

# abx.plugin.zsh, sourced by `zsh -f` with only the PATH given. $2 is the plugin file. The shell
# prints 1 when the abx functions exist, then the abx it found.
t_plugin() {
  PATH=$1 XDG_CACHE_HOME=$T/plugin-cache ${commands[zsh]:-zsh} -fc \
    'source $0; print -rn -- ${+functions[_abx_expand]} ${commands[abx]-}' $2 >| $T/plugin.out 2>| $T/plugin.err
  t_plugin_status=$?
  t_plugin_desc="status $t_plugin_status, stdout ${(qqqq)mapfile[$T/plugin.out]}, stderr ${(qqqq)mapfile[$T/plugin.err]}"
}
mkdir -p $T/nobin $T/archive $T/counted || exit 1

t_plugin $T/nobin $repo/abx.plugin.zsh
integer ok=0
err=$mapfile[$T/plugin.err]
[[ $t_plugin_status == 0 && $mapfile[$T/plugin.out] == 0 && $err == 'abx: '*$'\n' && $err != *$'\n'?* ]] && ok=1
t_result 'the plugin without abx prints one line to stderr and loads nothing' $ok $t_plugin_desc

cp -- $repo/abx.plugin.zsh $ABX_BIN $T/archive/ || exit 1
t_plugin $T/nobin $T/archive/abx.plugin.zsh
ok=0
[[ $t_plugin_status == 0 && $mapfile[$T/plugin.out] == "1 $T/archive/abx" && -z $mapfile[$T/plugin.err] &&
  -r $T/plugin-cache/abx/init.zsh ]] && ok=1
t_result 'the plugin uses the abx next to it, as a release archive unpacks it' $ok $t_plugin_desc

# Once a load has built the cache, the next load of the same plugin must not run abx. This abx
# counts its runs.
cp -- $repo/abx.plugin.zsh $T/counted/ &&
  print -r -- $'#!/bin/sh\n: >>"$0.runs"\nexec '${(q)ABX_BIN}' "$@"' >| $T/counted/abx &&
  chmod +x $T/counted/abx || exit 1
t_plugin $T/nobin $T/counted/abx.plugin.zsh
rm -f -- $T/counted/abx.runs
t_plugin $T/nobin $T/counted/abx.plugin.zsh
ok=0
[[ $t_plugin_status == 0 && $mapfile[$T/plugin.out] == "1 $T/counted/abx" && ! -e $T/counted/abx.runs ]] && ok=1
t_result 'the plugin runs no abx when the cache is fresh' $ok $t_plugin_desc

# Options and paths the plugin and the loader must survive.
mkdir -p "$T/arch dir" $T/noexec || exit 1
cp -- $repo/abx.plugin.zsh $ABX_BIN "$T/arch dir/" && cp -- $ABX_BIN $T/noexec/abx && chmod -x $T/noexec/abx ||
  exit 1
PATH=$T/nobin XDG_CACHE_HOME=$T/ws-cache ${commands[zsh]:-zsh} -fc \
  'setopt sh_word_split; source "$0"; print -rn -- ${+functions[_abx_expand]}' "$T/arch dir/abx.plugin.zsh" \
  >| $T/plugin.out 2>| $T/plugin.err
ok=$(( $? == 0 ))
[[ $mapfile[$T/plugin.out] == 1 ]] || ok=0
t_result 'the plugin loads from a directory with a space under sh_word_split' $ok "stderr: $mapfile[$T/plugin.err]"
$ABX_BIN init zsh --print-loader >| $T/loader.zsh || exit 1
PATH=${ABX_BIN:h} XDG_CACHE_HOME="$T/ws cache" ${commands[zsh]:-zsh} -fc \
  'setopt sh_word_split; source $0; print -rn -- ${+functions[_abx_expand]}' $T/loader.zsh \
  >| $T/plugin.out 2>| $T/plugin.err
ok=0
[[ $mapfile[$T/plugin.out] == 1 && -r "$T/ws cache/abx/init.zsh" ]] && ok=1
t_result 'the loader writes a cache path with a space under sh_word_split' $ok "stderr: $mapfile[$T/plugin.err]"
(cd $T/archive && PATH=. XDG_CACHE_HOME=$T/rel-cache ${commands[zsh]:-zsh} -fc \
  'source $0; print -rn -- ${+functions[_abx_expand]}' $repo/abx.plugin.zsh) >| $T/plugin.out 2>| $T/plugin.err
ok=0
[[ $mapfile[$T/plugin.out] == 1 ]] && ok=1
t_result 'the plugin finds abx through a relative PATH entry' $ok "stderr: $mapfile[$T/plugin.err]"
PATH=$T/noexec XDG_CACHE_HOME=$T/noexec-cache ${commands[zsh]:-zsh} -fc \
  'source $0; print -rn -- ${+functions[_abx_expand]}' $T/archive/abx.plugin.zsh >| $T/plugin.out 2>| $T/plugin.err
ok=0
[[ $mapfile[$T/plugin.out] == 1 && -z $mapfile[$T/plugin.err] ]] && ok=1
t_result 'the plugin passes over an abx on PATH that cannot run' $ok "stderr: $mapfile[$T/plugin.err]"
# Looking abx up must not read every PATH directory into the command hash table. The test above
# built the cache, so loading runs no command; an interactive shell hashes directories.
PATH=$T/noexec:${ABX_BIN:h}:/usr/bin:/bin XDG_CACHE_HOME=$T/noexec-cache ${commands[zsh]:-zsh} -fic \
  'source $0; hash' $repo/abx.plugin.zsh </dev/null >| $T/plugin.out 2>| $T/plugin.err
hashed=(${(f)mapfile[$T/plugin.out]})
t_result 'the plugin hashes no more than abx' $(( ${#hashed} <= 1 )) \
  "${#hashed} hashed commands, first ${(qqqq)hashed[1]-}, stderr: ${(qqqq)mapfile[$T/plugin.err]}"

# A new shell trusts a cache only while it would run the same abx and read the same config. Each
# shell below starts with only the environment given. $1 is PATH; the rest are more variables.
# It prints what gs expands to and the abx that built the cache it loaded. T_POST runs after the
# loader, as commands at the prompt would.
t_new() {
  env -i HOME=$T/id/home TERM=dumb PATH=$1 "${@[2,-1]}" ${commands[zsh]:-zsh} -fc \
    'eval "${T_PRE-}"; source $0; eval "${T_POST-}"; print -rn -- "${_abx_cmd[gs]-}|${_abx_bin-}"' \
    $T/loader.zsh >| $T/new.out 2>| $T/new.err
  t_new_out=$mapfile[$T/new.out]
  t_new_desc="stdout ${(qqqq)t_new_out}, stderr ${(qqqq)mapfile[$T/new.err]}"
}
# t_abbr FILE KEY EXPANSION: write a config with one abbreviation.
t_abbr() {
  mkdir -p ${1:h} && print -r -- "[[abbr]]"$'\n'"key = \"$2\""$'\n'"expand = \"$3\"" >| $1 || exit 1
}
id=$T/id
mkdir -p $id/home $id/v1 $id/v2 $id/prof $id/arch $id/conf $id/rec || exit 1
cp -- $ABX_BIN $id/v1/abx && cp -- $ABX_BIN $id/v2/abx && cp -- $ABX_BIN $id/arch/abx || exit 1
touch -t 200001010000 $id/v1/abx $id/v2/abx && touch -t 200101010000 $id/arch/abx || exit 1
t_abbr $id/c.toml gs 'git status'

# nix profile, Homebrew and home-manager switch a symlink to an abx that keeps an old mtime.
ln -s $id/v1/abx $id/prof/abx || exit 1
t_new $id/prof ABX_CONFIG=$id/c.toml XDG_CACHE_HOME=$id/cache1
ln -sf $id/v2/abx $id/prof/abx || exit 1
t_new $id/prof ABX_CONFIG=$id/c.toml XDG_CACHE_HOME=$id/cache1
ok=0
[[ $t_new_out == "git status|$id/v2/abx" ]] && ok=1
t_result 'a new shell rebuilds the cache when the abx on PATH leads to another file' $ok $t_new_desc

# An archive unpacked over the old abx gives the new one the release's mtime, which can be older.
# This new abx leaves a file when it runs.
t_new $id/arch ABX_CONFIG=$id/c.toml XDG_CACHE_HOME=$id/cache2
print -r -- $'#!/bin/sh\n: >"$0.ran"\nexec '${(q)ABX_BIN}' "$@"' >| $id/abx.new && chmod +x $id/abx.new &&
  touch -t 200001010000 $id/abx.new && mv -f $id/abx.new $id/arch/abx || exit 1
t_new $id/arch ABX_CONFIG=$id/c.toml XDG_CACHE_HOME=$id/cache2
ok=0
[[ $t_new_out == "git status|"* && -e $id/arch/abx.ran ]] && ok=1
t_result 'a new shell rebuilds the cache when its abx was replaced by one with an older mtime' $ok $t_new_desc
rm -f -- $id/arch/abx.ran
t_new $id/arch ABX_CONFIG=$id/c.toml XDG_CACHE_HOME=$id/cache2
ok=0
[[ $t_new_out == "git status|"* && ! -e $id/arch/abx.ran ]] && ok=1
t_result 'a cache rebuilt by a wrapper script is fresh for the next shell' $ok $t_new_desc

# home-manager points the config at another file in the Nix store, where every mtime is the same.
t_abbr $id/store1/c.toml gs 'git status'
t_abbr $id/store2/c.toml gs 'git switch'
touch -t 200001010000 $id/store1/c.toml $id/store2/c.toml && ln -s $id/store1/c.toml $id/conf/c.toml || exit 1
t_new $id/prof ABX_CONFIG=$id/conf/c.toml XDG_CACHE_HOME=$id/cache3
ln -sf $id/store2/c.toml $id/conf/c.toml || exit 1
t_new $id/prof ABX_CONFIG=$id/conf/c.toml XDG_CACHE_HOME=$id/cache3
ok=0
[[ $t_new_out == "git switch|"* ]] && ok=1
t_result 'a new shell rebuilds the cache when the config path leads to another file' $ok $t_new_desc

# The variables that choose the config: a shell started with others reads another config.
t_abbr $id/x1/abx/config.toml gs one
t_abbr $id/x2/abx/config.toml gs two
t_new $id/prof XDG_CONFIG_HOME=$id/x1 XDG_CACHE_HOME=$id/cache4
t_new $id/prof XDG_CONFIG_HOME=$id/x2 XDG_CACHE_HOME=$id/cache4
ok=0
[[ $t_new_out == "two|"* ]] && ok=1
t_result 'a new shell rebuilds the cache when XDG_CONFIG_HOME changed' $ok $t_new_desc
t_new $id/prof XDG_CONFIG_HOME=$id/x2 ABX_CONFIG=$id/c.toml XDG_CACHE_HOME=$id/cache4
ok=0
[[ $t_new_out == "git status|"* ]] && ok=1
t_result 'a new shell rebuilds the cache when ABX_CONFIG changed' $ok $t_new_desc

# A fresh cache runs no abx, however the config is reached. This abx counts its runs.
print -r -- $'#!/bin/sh\n: >>"$0.runs"\nexec '${(q)ABX_BIN}' "$@"' >| $id/rec/abx && chmod +x $id/rec/abx || exit 1
for pre in '' 'XDG_CONFIG_HOME=$T_X' 'XDG_CONFIG_HOME=$T_X; ABX_CONFIG=$T_C'; do
  t_new $id/rec T_PRE=$pre T_X=$id/x1 T_C=$id/conf/c.toml XDG_CACHE_HOME=$id/cache5
  rm -f -- $id/rec/abx.runs
  t_new $id/rec T_PRE=$pre T_X=$id/x1 T_C=$id/conf/c.toml XDG_CACHE_HOME=$id/cache5
  t_new $id/rec T_PRE=$pre T_X=$id/x1 T_C=$id/conf/c.toml XDG_CACHE_HOME=$id/cache5
  ok=0
  [[ $t_new_out == *'|'?* && ! -e $id/rec/abx.runs ]] && ok=1
  t_result "a fresh cache runs no abx, with ${${pre:+unexported $pre}:-nothing} set in the shell" $ok $t_new_desc
done
t_abbr "$id/it's x/abx/config.toml" gs quoted
t_new $id/rec XDG_CONFIG_HOME="$id/it's x" XDG_CACHE_HOME="$id/it's cache"
rm -f -- $id/rec/abx.runs
t_new $id/rec XDG_CONFIG_HOME="$id/it's x" XDG_CACHE_HOME="$id/it's cache"
ok=0
[[ $t_new_out == "quoted|"* && ! -e $id/rec/abx.runs ]] && ok=1
t_result 'a fresh cache runs no abx when its paths hold a quote and a space' $ok $t_new_desc

# A shell that was open across an upgrade: the next config edit rebuilds with the abx on PATH,
# not with the one that built the cache.
ln -sf $id/v1/abx $id/prof/abx || exit 1
t_abbr $id/c6.toml gs 'git status'
t_new $id/prof:$PATH ABX_CONFIG=$id/c6.toml XDG_CACHE_HOME=$id/cache6 V2=$id/v2/abx T_POST='
  ln -sf $V2 ${commands[abx]}; touch -t 200001010000 $_abx_cache; abx add gd "git diff" >/dev/null; _abx_sync'
ok=0
[[ $t_new_out == "git status|$id/v2/abx" ]] && ok=1
t_result 'the precmd hook rebuilds with the abx on PATH' $ok $t_new_desc

print -r -- "1..$total"
exit $(( fails > 0 ))
