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
# abx binds no key to abx-literal-space; a user binds one after the loader.
bindkey '^Xl' abx-literal-space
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
t_line 'global abbreviation stays inside an open process substitution' 'diff <(sort a G ' 'diff <(sort a G ' 16
t_line 'global abbreviation stays inside an open for ((' 'for (( i=0; G ' 'for (( i=0; G ' 14
t_line 'a backslash-newline glues the next word to sudo' $'a; sudo\\\x16\nG ' $'a; sudo\\\nG ' 11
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

# Command position, typed and as `abx expand` reports it: the widget walks zsh's lexer words and
# abx expand walks its own split of the line, so both must agree. Each entry is the text typed
# before gs, then 1 when gs expands there.
cmdpos_cases=(
  'repeat 3 ' 1
  'echo repeat 3 ' 0
  'if [[ a ]] { (' 1
  'if [[ a ]] { for x (a b) ' 1
  'for (( i=0; i<3; i++ )) do for x (a b) ' 1
  'if [[ -n $a ]] { [[ -n $b && ' 0
  'while (( 1 )) { A=(a; ' 0
  'if (( a )) { (( b && ' 0
  'if [[ x ]] then ' 1
  'for x (a b) (' 0
  'repeat 3 A=(a; ' 0
  $'[[ -n $x &&\n' 0
  'case x in c) ( < f ls | ' 1
  '2>/dev/null <-> x [[ ; ' 1
  $'echo a(> b\n' 1
  'for x (a; b) ' 1
  'echo; for x (a; b) ' 1
  'for x (a; ' 0
  'for x (a b) for y (c d) ' 1
  'for x (a;b) for y (c;d) for z (e;f) ' 1
  'coproc for x (a b) ' 1
  'for x in a b; do ' 1
  'for x in ' 0
  'ls (a > /dev/null | ' 1
  'repeat 3 ( ' 1
  'if [[ -n $x ]] ( ' 1
  'while (( i < 3 )) ( ' 1
  'for f (a b) ' 1
  'for f (' 0
  'echo for f (' 0
  'assoc[key]=(a b) ' 1
  $'case x in a) ls; x=(\ny=(b)\n' 0
  'x=$(if true; then case x in a) echo;; esac; fi) ' 1
  'x=$(case x in a) esac) ' 1
  'x=$({ case x in a) echo;; esac }) ' 1
  'echo $(ls(case)); ' 1
  $'x=(\n(a) ' 0
  $'x=(a\n(b|c) ' 0
  $'path=(\n  /usr/bin\n  (/opt|/usr/local)/bin(N)\n  ' 0
  $'x=(a\ny=(b) ' 0
  $'x=(a\n(b))\n' 1
  '{x=1 ' 1
  '{sudo ' 1
  'if true; then {command ' 1
  'x=*.<-> ' 1
  '<1-10>.txt ' 0
  "echo \\\\\$'a\\'b'; " 1
  'cat $(ls case.txt); ' 1
  'cd $(dirname tests/case/x) && ' 1
  'echo "$(echo case)"; ' 1
  'diff <(sort case.txt) b && ' 1
  'vim =(cat case.md); ' 1
  'for (( ' 0
  'for (( i = 0; ' 0
  'for (( i = 0; i < 3; i++ )); do ' 1
  '(( ' 0
  'echo $(( 1 + ' 0
  'print data >| ' 0
  'print data >& ' 0
  'print data &> ' 0
  'print data >>| ' 0
  'cat <<< ' 0
  '> out ' 1
  '2>/dev/null ' 1
  'ls 2>&1 | ' 1
  'arr=(' 0
  'arr=( a ' 0
  'arr+=(' 0
  'arr=(a b) ' 1
  'x=1 arr=(a) ' 1
  '[[ a -eq 1 || ' 0
  '[[ x ]] ' 0
  '[[ -n x ]] && ' 1
  'echo [[ a || ' 1
  'command -v ' 0
  'command -V ' 0
  'command -p ' 1
  'sudo -e ' 0
  'sudo -El ' 0
  'sudo --list ' 0
  'sudo -u root -E ' 1
  'sudo -k ' 1
  'builtin ' 0
  '( ' 1
  'echo ( ' 0
  'echo "a; b" ' 0
  'echo "a; b"; ' 1
  'FOO="a b" ' 1
  'FOO=$(pwd) ' 1
  'FOO=${x:-a b} ' 1
  'x=$((1+2)) ' 1
  'x=<(ls) ' 1
  'sudo -u $(whoami) ' 1
  '> $(echo x) ' 1
  'arr=($(ls)); ' 1
  'files=(*(.)); ' 1
  'arr=("${(@)x}"); ' 1
  'x=(a(b)); ' 1
  'arr=(a (b) ' 0
  '((echo hi) && ' 1
  'ls -d ((#i)readme)*; ' 1
  '>&- ' 1
  '2>&- ' 1
  '<&- ' 1
  '12> out ' 0
  'f() ( ' 1
  'f () ' 1
  'f() { ' 1
  'echo $( ' 0
  'echo $(ls; ' 0
  'diff <(' 0
  'x=$(' 0
  'echo ${x ' 0
  '[[ ( a || ' 0
  '(x=(a b)) && ' 1
  '(cd /tmp && arr=(*.txt)) | ' 1
  'FOO="$(echo "a b")" ' 1
  'FOO="${x:-"y z"}" ' 1
  'echo "$(echo "it'\''s")" && ' 1
  'x=$(case a in a) echo b;; esac) ' 1
  'x=$(echo ${y//)/}) ' 1
  'x=$[ 1 + 2 ] ' 1
  'echo \$'\''a\'\'' >/dev/null; ' 1
  'diff =(ls; ' 0
  'echo $[a; ' 0
  'local arr=() ' 0
  'typeset -a files=() ' 0
  'arr=() ' 1
  'coproc ( ' 1
)
local before want got
for before want in $cmdpos_cases; do
  got=$($ABX_BIN expand "${before}gs")
  integer agrees=0
  [[ $got == "${before}git status" ]] && (( want )) && agrees=1
  [[ $got == 'not expanded:'* ]] && (( ! want )) && agrees=1
  t_result "abx expand agrees on ${(qqqq)before}" $agrees "got: ${(qqqq)got}"
  # Ctrl+V before a newline inserts it instead of accepting the line.
  typed=${before//$'\n'/$'\x16\n'}
  if (( want )); then
    t_line "expands after ${(qqqq)before}" "${typed}gs " "${before}git status "
  else
    t_line "stays put after ${(qqqq)before}" "${typed}gs " "${before}gs "
  fi
done
t_line 'cursor marker places the cursor and drops the space' 'gcm ' 'git commit -m ""' 15
t_line 'typing continues at the cursor marker' 'gcm fix' 'git commit -m "fix"' 18
t_line 'abx-literal-space inserts a space without expanding' 'gs'$'\x18''l' 'gs ' 3
# Ctrl+Space keeps set-mark-command: mark after hello, go to the start, swap point and mark.
t_line 'ctrl+space still sets the mark' 'echo hello'$'\0\x01\x18\x18''X' 'echo helloX' 11
t_line 'no expansion inside an open quote' 'echo "a G ' 'echo "a G ' 10
t_line 'keys may contain dots' '.. ' 'cd .. ' 6
t_line 'keys may contain glob characters' 'g* ' 'echo glob ' 10
t_line 'special characters round-trip exactly' 'sp ' "$special_want " $(( ${#special_want} + 1 ))

# The word must end at the cursor: Ctrl+A moves to the start of a line already typed.
t_line 'no expansion with text right of the cursor' 'x'$'\x01''gs ' 'gs x' 3
t_type ':'$'\x01''gs'$'\r'
t_expect 'enter does not expand with text right of the cursor' 'gs:'
t_ready
t_line 'expands with a blank right of the cursor' ' x'$'\x01''gs ' 'git status  x' 11
t_line 'expands with a separator right of the cursor' ';ls'$'\x01''gs ' 'git status ;ls' 11
t_line 'no expansion with an opening parenthesis right of the cursor' '()'$'\x01''gs ' 'gs ()' 3
t_line 'expands with a closing parenthesis right of the cursor' '()'$'\x02''gs ' '(git status )' 12
t_type ';true'$'\x01''gs'$'\r'
t_expect 'enter expands with a separator right of the cursor' 'git status;true'
t_ready
t_line 'expands with a newline right of the cursor' 'gs'$'\x16\x0a''x'$'\x02\x02'' ' 'git status '$'\n''x' 11

# A continuation line belongs to a heredoc, a quote or a command that is not finished.
t_type 'cat <<E >/dev/null'$'\r'
t_ready
t_type 'gs '$'\r'
t_ready
t_type 'E'$'\r'
t_expect 'no expansion on a heredoc line' 'cat <<E >/dev/null'$'\n''gs '$'\n''E'
t_ready
t_type 'echo "a'$'\r'
t_ready
t_type 'gs'$'\r'
t_ready
t_type '" >/dev/null'$'\r'
t_expect 'no expansion when enter ends a line inside an open quote' 'echo "a'$'\n''gs'$'\n''" >/dev/null'
t_ready

# vared edits a parameter, not a command line.
t_type 'x=; vared x; print -rn -- $x >| $T/vared'$'\r'
t_expect 'vared starts' 'x=; vared x; print -rn -- $x >| $T/vared'
t_ready
t_type 'gs'$'\r'
t_ready
integer vared=0
[[ ${mapfile[$T/vared]-} == gs ]] && vared=1
t_result 'no expansion in vared' $vared "got: ${(qqqq)mapfile[$T/vared]-}"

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

# An abbreviation with a dir expands in that directory and below, and the table switches on cd.
mkdir -p $T/proj/sub $T/projx || exit 1
print -r -- $'\n[[abbr]]\nkey = "pt"\nexpand = "proj test"\ndir = "'$T/proj$'"' >> $ABX_CONFIG
t_type 'cd $T/proj/sub'$'\r'
t_expect 'cd into a directory with its own abbreviations' 'cd $T/proj/sub'
t_ready
t_line 'an abbreviation with a dir expands below its directory' 'pt ' 'proj test ' 10
t_type 'cd $T/projx'$'\r'
t_expect 'cd out of it' 'cd $T/projx'
t_ready
t_line 'and not in a directory that only shares its prefix' 'pt ' 'pt ' 3
t_type 'cd $T/proj'$'\r'
t_expect 'cd back into it' 'cd $T/proj'
t_ready
t_line 'and again in the directory itself' 'pt ' 'proj test ' 10

zpty -d abx

# abx.plugin.zsh, sourced by `zsh -f` with only the PATH given. $2 is the plugin file. The shell
# prints 1 when the abx functions exist, then the abx it found.
t_plugin() {
  PATH=$1 XDG_CACHE_HOME=$T/plugin-cache ${commands[zsh]:-zsh} -fc \
    'source $0; print -rn -- ${+functions[_abx_expand]} ${commands[abx]-}' $2 >| $T/plugin.out 2>| $T/plugin.err
  t_plugin_status=$?
  t_plugin_desc="status $t_plugin_status, stdout ${(qqqq)mapfile[$T/plugin.out]}, stderr ${(qqqq)mapfile[$T/plugin.err]}"
}
mkdir -p $T/nobin $T/archive $T/fakebin || exit 1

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

# A directory named abx next to the plugin is not the binary. PATH must stay as it was.
mkdir -p $T/dirabx/abx && cp -- $repo/abx.plugin.zsh $T/dirabx/ || exit 1
PATH=$T/nobin XDG_CACHE_HOME=$T/dirabx-cache ${commands[zsh]:-zsh} -fc \
  'source $0; print -rn -- $? ${+functions[_abx_expand]} $PATH' $T/dirabx/abx.plugin.zsh \
  >| $T/plugin.out 2>| $T/plugin.err
ok=0
[[ $mapfile[$T/plugin.out] == "0 0 $T/nobin" &&
  $mapfile[$T/plugin.err] == $'abx: abx is not on PATH; see https://github.com/paveg/abx#install\n' ]] && ok=1
t_result 'the plugin passes over a directory named abx next to it' $ok \
  "stdout ${(qqqq)mapfile[$T/plugin.out]}, stderr ${(qqqq)mapfile[$T/plugin.err]}"

# The test above built the cache, so loading must not run abx. This abx leaves a file if it runs.
print -r -- $'#!/bin/sh\n: >"$0.ran"\nexit 1' >| $T/fakebin/abx && chmod +x $T/fakebin/abx || exit 1
t_plugin $T/fakebin $repo/abx.plugin.zsh
ok=0
[[ $t_plugin_status == 0 && $mapfile[$T/plugin.out] == "1 $T/fakebin/abx" && ! -e $T/fakebin/abx.ran ]] && ok=1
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
# Looking abx up must not read every PATH directory into the command hash table, as an
# interactive shell does when it looks up a command by name.
PATH=$T/noexec:${ABX_BIN:h}:$PATH XDG_CACHE_HOME=$T/noexec-cache ${commands[zsh]:-zsh} -fic \
  'source $0; hash' $repo/abx.plugin.zsh </dev/null >| $T/plugin.out 2>| $T/plugin.err
hashed=(${(f)mapfile[$T/plugin.out]})
t_result 'the plugin hashes no more than abx' $(( ${#hashed} <= 1 )) \
  "${#hashed} hashed commands, first ${(qqqq)hashed[1]-}, stderr: ${(qqqq)mapfile[$T/plugin.err]}"

# The precmd hook, in shells that source the loader the way .zshrc does: t_home NAME makes a
# home with its own copy of abx and a config, and t_zsh CODE [VAR=VALUE...] runs CODE in a new
# zsh with only HOME, PATH and those variables. In CODE, p stands for a prompt: it runs the hook
# and prints the count of rebuilds so far, seen as a new cache file, and the expansion of gs.
t_home() {
  S=$T/sync/$1 H=$T/sync/$1/home
  mkdir -p $S/bin $H/.config/abx && cp -- $ABX_BIN $S/bin/abx &&
    print -r -- $'[[abbr]]\nkey = "gs"\nexpand = "git status"' >| $H/.config/abx/config.toml &&
    $ABX_BIN init zsh --print-loader >| $H/.zshrc || exit 1
}
t_zsh() {
  local code=$1
  shift
  (cd $H && env -i HOME=$H TERM=dumb PATH=$S/bin "$@" ${commands[zsh]:-zsh} -fc 'source ~/.zshrc
    zmodload -F zsh/stat b:zstat
    integer _t_n=0
    _t_ino=$(zstat +inode -- $_abx_cache)
    p() {
      _abx_sync
      local ino=$(zstat +inode -- $_abx_cache)
      [[ $ino == $_t_ino ]] || (( ++_t_n ))
      _t_ino=$ino
      print -rn -- "$_t_n:${_abx_cmd[gs]-} "
    }
    '$code) >| $S/out 2>| $S/err
  t_out=$mapfile[$S/out] t_err=$mapfile[$S/err]
  t_desc="stdout ${(qqqq)t_out}, stderr ${(qqqq)t_err}"
}

# t_sync NAME WANT: the last t_zsh printed WANT, and nothing on stderr.
t_sync() {
  integer ok=0
  [[ $t_out == "$2" && -z $t_err ]] && ok=1
  t_result $1 $ok "want ${(qqqq)2} and no stderr" $t_desc
}

t_home steady
t_zsh 'p; p'
t_zsh 'p; p'
t_sync 'a second shell and its prompts run no abx' '0:git status 0:git status '

t_home symlink
t_zsh true
mkdir -p $S/store && print -r -- $'[[abbr]]\nkey = "gs"\nexpand = "git stash"' >| $S/store/c.toml &&
  touch -t 200001010000 $S/store/c.toml && ln -sf $S/store/c.toml $H/.config/abx/config.toml || exit 1
t_zsh 'p; p'
t_sync 'the next prompt reads a config that became a symlink to an older file' '1:git stash 1:git stash '

t_home appears
mv $H/.config/abx/config.toml $S/c.toml && touch -t 200001010000 $S/c.toml || exit 1
t_zsh true
mv $S/c.toml $H/.config/abx/config.toml || exit 1
t_zsh 'p; p; zmodload -F zsh/files b:zf_rm; zf_rm ~/.config/abx/config.toml; p'
t_sync 'the next prompt reads a config that appeared, and forgets one that went away' \
  '1:git status 1:git status 2: '

t_home upgrade
t_zsh true
# As an installer does: a new file with the old mtime, renamed over the old one.
cp -- $ABX_BIN $S/abx.new && touch -r $S/bin/abx $S/abx.new && mv -f $S/abx.new $S/bin/abx || exit 1
t_zsh 'p; p'
t_sync 'the next prompt rebuilds after abx is replaced by a file with the same mtime' \
  '1:git status 1:git status '

t_home moved
mkdir -p $S/bin2 && cp -- $ABX_BIN $S/bin2/abx || exit 1
t_zsh 'p; zmodload -F zsh/files b:zf_rm; zf_rm $HOME/../bin/abx; p; p' PATH=$S/bin:$S/bin2
t_sync 'the next prompt rebuilds with the abx left on PATH when the one that built the cache is gone' \
  '0:git status 1:git status 1:git status '

# A wrapper on PATH, as wrapProgram or a version manager makes: the cache records the wrapper,
# which the hook compares, so the first prompt finds the cache the loader built current.
t_home wrapper
mkdir -p $S/real && mv -- $S/bin/abx $S/real/abx &&
  print -r -- "#!${commands[zsh]:-zsh} -f"$'\n'"exec ${(q)S}/real/abx \"\$@\"" >| $S/bin/abx && chmod +x $S/bin/abx || exit 1
t_zsh 'p; p'
t_sync 'with a wrapper on PATH, the first prompt does not rebuild what the loader built' '0:git status 0:git status '

# An older abx, as after a rollback, rejects options it does not know: the hook passes none.
t_home older
t_zsh true
mv -- $S/bin/abx $S/real-abx && print -r -- "#!${commands[zsh]:-zsh} -f"$'\n'"[[ \$# == 4 && \$1\$2\$3 == initzsh--output ]] || { print -u2 -- \"unexpected \$*\"; exit 2 }"$'\n'"exec ${(q)S}/real-abx \"\$@\"" >| $S/bin/abx && chmod +x $S/bin/abx || exit 1
t_zsh 'p; p'
t_sync 'the hook rebuilds with an abx that knows no option but --output' '1:git status 1:git status '

# abx hashed before another abx appears earlier on PATH: the shell keeps running the hashed one,
# and doctor, started from that shell, checks the cache against it, as the hook does.
t_home hashed
mkdir -p $S/bin1 $S/spare && cp -- $ABX_BIN $S/spare/abx || exit 1
t_zsh 'p; zmodload -F zsh/files b:zf_mv; zf_mv $HOME/../spare/abx $HOME/../bin1/abx; p
  [[ $(abx doctor) == *"init.zsh matches abx and the config"* ]] && print -rn -- "pass "
  rehash; p; [[ $(abx doctor) == *"init.zsh matches abx and the config"* ]] && print -rn -- "pass"' \
  PATH=$S/bin1:$S/bin
t_sync 'doctor in a shell that hashed abx agrees with its hook, before and after rehash' \
  '0:git status 0:git status pass 1:git status pass'

# A cache rebuilt for the same abx and config by another process, as `abx init --output` run by
# hand after a shim switch does, reaches an open shell at its next prompt. To get another script
# for the same files without timing, this one is the cache with its expansion and generation
# changed, renamed over it.
t_home manual
t_zsh 'p; local s=$(<$_abx_cache); s=${${s//$_abx_gen/0123456789abcdef}//git status/git switch}
  print -r -- $s >| $_abx_cache.new; zmodload -F zsh/files b:zf_mv; zf_mv -f $_abx_cache.new $_abx_cache; p; p'
t_sync 'a cache rebuilt elsewhere for the same files reaches an open shell at its next prompt' \
  '0:git status 1:git switch 1:git switch '

# A cache from an abx before the identity check: its hook compares modification times, which
# miss a Nix upgrade, so the loader replaces it, unless the abx on PATH built it, as after a
# rollback to that abx.
t_home older-cache
# older BIN: what such a cache sets, with BIN as the abx that built it, and a hook that does nothing.
older() {
  print -r -- "# abx 0123456789abcdef"$'\n'"typeset -gA _abx_cmd=(gs old)"$'\n'"typeset -g _abx_bin=${(q)1} _abx_cache=${(q)H}/.cache/abx/init.zsh"$'\n'"_abx_sync() { }"
}
mkdir -p $H/.cache/abx && older /elsewhere/abx >| $H/.cache/abx/init.zsh || exit 1
t_zsh 'p; print -rn -- ${+_abx_id}'
t_sync 'the loader replaces a cache that an older abx built' '0:git status 1'
older ${S:A}/bin/abx >| $H/.cache/abx/init.zsh || exit 1
t_zsh 'p; print -rn -- ${+_abx_id}'
t_sync 'and keeps one that the abx on PATH built, as after a rollback' '0:old 0'

t_home gone
t_zsh 'zmodload -F zsh/files b:zf_rm; zf_rm $HOME/../bin/abx; p; p; _abx_sync; print -rn -- $?'
t_sync 'with no abx left, the precmd hook prints nothing, returns 0 and keeps the abbreviations' \
  '0:git status 0:git status 0'

t_home bad
t_zsh true
print -r -- 'not toml [' >| $H/.config/abx/config.toml
t_zsh 'p; p; p'
lines=(${(M)${(f)t_err}:#*config.toml:1:*})
ok=0
[[ $t_out == '0:git status 0:git status 0:git status ' && ${#lines} == 1 ]] && ok=1
t_result 'a bad config is reported at one prompt, not every prompt, and the abbreviations stay' $ok $t_desc

t_home bad-shells
t_zsh true
print -r -- 'not toml [' >| $H/.config/abx/config.toml
t_zsh 'p'
lines=(${(M)${(f)t_err}:#*config.toml:1:*})
t_zsh 'p; p'
ok=0
[[ ${#lines} == 1 && $t_out == '0:git status 0:git status ' && -z $t_err ]] && ok=1
t_result 'a failed rebuild is reported in one shell, and later shells do not retry it' $ok $t_desc
print -r -- $'[[abbr]]\nkey = "gs"\nexpand = "git stash list"' >| $H/.config/abx/config.toml
t_zsh 'p'
t_sync 'and the next change is rebuilt' '1:git stash list '

t_home future
touch -t 209901010000 $S/bin/abx $H/.config/abx/config.toml || exit 1
t_zsh 'p; p'
t_zsh 'p; p'
t_sync 'files dated in the future rebuild nothing' '0:git status 0:git status '

t_home late-export
print -r -- $'[[abbr]]\nkey = "gs"\nexpand = "git switch"' >| $H/other.toml &&
  print -r -- 'export ABX_CONFIG=~/other.toml' >> $H/.zshrc || exit 1
t_zsh 'p; p'
t_sync 'an ABX_CONFIG exported after the loader counts from the first prompt' '1:git switch 1:git switch '
t_zsh 'p'
t_sync 'and the next shell finds the cache current' '0:git switch '

t_home relative
mkdir -p $H/proj || exit 1
t_zsh 'cd proj; print -r -- $'\''[[abbr]]\nkey = "gs"\nexpand = "git show"'\'' >| ../.config/abx/config.toml; p' \
  ABX_CONFIG=.config/abx/config.toml
t_sync 'a relative ABX_CONFIG keeps naming the file in the directory the shell started in' '1:git show '
t_zsh 'p; cd proj; abx add gd "git diff" >/dev/null; p; [[ $(abx doctor) == *"init.zsh matches abx and the config"* ]] &&
  print -rn -- "pass ${_abx_cmd[gd]-} $ABX_CONFIG"' ABX_CONFIG=.config/abx/config.toml
t_sync 'and abx add and doctor after a cd use that file, which the hook made absolute' \
  "0:git show 1:git show pass git diff ${H:A}/.config/abx/config.toml"

# Abbreviations with a dir: the innermost directory wins, its right side replaces the base's, and
# a config without dirs removes the chpwd hook.
t_home dirs
mkdir -p $H/shop/app $H/shop/vendor $H/shopping $H/rs || exit 1
print -r -- $'[[abbr]]\nkey = "gs"\nexpand = "git status %"\n\n[[abbr]]\nkey = "gs"\nexpand = "git switch"\ndir = "~/shop"\n\n[[abbr]]\nkey = "gs"\nexpand = "git stash %"\ndir = "~/shop/vendor/"' >| $H/.config/abx/config.toml
t_zsh 'r() { print -rn -- "[${_abx_cmd_r[gs]-none}] " }
  p; r; cd shop/app; p; r; cd ../vendor; p; r; cd ~/shopping; p; r; cd ~/shop; p; r
  [[ $functions[_abx_chdir] != *\$\(* ]] && print -rn -- "nofork "'
t_sync 'the innermost dir wins and its right side replaces the one outside' \
  '0:git status  [] 0:git switch [none] 0:git stash  [] 0:git status  [] 0:git switch [none] nofork '
t_zsh 'q() { local f; for f in $precmd_functions; do $f; done; p }
  cd shop/app; q; cd -q ~/shopping; q; pushd -q ~/shop; q'
t_sync 'cd -q and pushd -q, which skip chpwd, switch the tables at the next prompt' \
  '0:git switch 0:git status  0:git switch '
t_zsh 'cd shop; print -r -- $'\''[[abbr]]\nkey = "gs"\nexpand = "git show"'\'' >| ~/.config/abx/config.toml
  p; print -rn -- "${chpwd_functions[(Ie)_abx_chdir]} ${precmd_functions[(Ie)_abx_chdir]} ${+functions[_abx_chdir]} "; cd ~; p'
t_sync 'a config without dirs takes effect in the directory and removes the chpwd hook' \
  '1:git show 0 0 0 1:git show '

print -r -- "1..$total"
exit $(( fails > 0 ))
