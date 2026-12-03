#!/usr/bin/env zsh
# Measure what abx costs inside zsh and print a Markdown report.
#
#   zsh -f bench/bench.zsh [path/to/abx]
#
# (a) _abx_expand per call, 100 abbreviations loaded, minus the cost of the empty loop.
#     This is the work abx adds to a Space, ; | & or Enter keypress.
# (b) _abx_sync per prompt when nothing changed: a PATH lookup for abx and three stat calls.
# (c) Added startup: `zsh -i -c exit` with the cached loader in .zshrc versus an empty .zshrc.
# (d) With both [options] highlights on: the zle-line-pre-redraw hook per redraw, and a trigger
#     key that expands and marks the expansion.
# (e) With 10 directories of 10 abbreviations each besides the 100: expansion inside one of
#     them, and the chpwd hook switching tables between two of them.
# Every figure is the median of several rounds, with the range, and each case checks that the
# expansion actually happened.

emulate -R zsh
zmodload zsh/datetime || exit 1

ABX_BIN=${1:-${ABX_BIN:-abx}}
ABX_BIN=${commands[$ABX_BIN]:-$ABX_BIN}
[[ -x $ABX_BIN ]] || { print -u2 -r -- "abx binary not found: $ABX_BIN"; exit 1; }
ABX_BIN=${ABX_BIN:A}
T=$(mktemp -d "${TMPDIR:-/tmp}/abx-bench.XXXXXX") || exit 1
trap 'rm -rf -- $T' EXIT
export HOME=$T/home XDG_CONFIG_HOME=$T/config XDG_CACHE_HOME=$T/cache
export ABX_CONFIG=$T/config/abx/config.toml
path=(${ABX_BIN:h} $path)
mkdir -p $HOME ${ABX_CONFIG:h} || exit 1

integer ROUNDS=7 N=20000 STARTUP_RUNS=21

# 100 abbreviations: 90 command, 10 global.
{
  integer i
  for (( i = 1; i <= 90; i++ )); do
    print -r -- "[[abbr]]"$'\n'"key = \"c$i\""$'\n'"expand = \"command-$i --flag value\""$'\n'
  done
  for (( i = 1; i <= 10; i++ )); do
    print -r -- "[[abbr]]"$'\n'"key = \"G$i\""$'\n'"expand = \"| grep -e pattern-$i\""$'\n'"global = true"$'\n'
  done
} > $ABX_CONFIG

cache=$XDG_CACHE_HOME/abx/init.zsh
integer init_ns
() {
  float t0=$EPOCHREALTIME
  $ABX_BIN init zsh --output $cache || exit 1
  init_ns=$(( (EPOCHREALTIME - t0) * 1e9 ))
}

# Non-interactive source: arrays and functions only, no key bindings.
source $cache
# Outside zle, CONTEXT is a plain parameter: set it as zle does at the primary prompt.
CONTEXT=start

# Median and range of integer nanoseconds, printed in microseconds.
stats() {
  local -a s=(${(on)@})
  printf '%.3f | %.3f to %.3f' $(( s[(${#s} + 1) / 2] / 1e3 )) $(( s[1] / 1e3 )) $(( s[-1] / 1e3 ))
}

# Time N runs of the command $2... with LBUFFER=$1 and the cursor at its end. Sets REPLY to
# total nanoseconds and leaves LBUFFER as the last call left it.
time_loop() {
  local input=$1
  shift
  integer i
  float t0=$EPOCHREALTIME
  for (( i = 0; i < N; i++ )); do
    LBUFFER=$input
    RBUFFER=
    CURSOR=${#input}
    "$@"
  done
  integer ns=$(( (EPOCHREALTIME - t0) * 1e9 ))
  REPLY=$ns
}

noop() { : }

long=${(l:300::x:)}
typeset -A input want
input=(
  hit-command 'sudo c50'
  hit-global  'ls -la G5'
  miss        'echo hello'
  hit-long    "echo $long | c7"
)
want=(
  hit-command 'sudo command-50 --flag value'
  hit-global  'ls -la | grep -e pattern-5'
  miss        'echo hello'
  hit-long    "echo $long | command-7 --flag value"
)
cases=(hit-command hit-global miss hit-long)

typeset -A samples
integer r base total
for (( r = 1; r <= ROUNDS; r++ )); do
  for c in $cases; do
    time_loop $input[$c] noop
    base=$REPLY
    time_loop $input[$c] _abx_expand
    total=$REPLY
    if [[ $LBUFFER != $want[$c] ]]; then
      print -u2 -r -- "bench: $c did not expand as expected: got ${(qqqq)LBUFFER}"
      exit 1
    fi
    samples[$c]+=" $(( (total - base) / N ))"
  done
done

# (b) The precmd hook when the cache is current.
IFS= read -r head <$cache
[[ $head == "# abx $_abx_gen "* ]] || { print -u2 "bench: cache generation mismatch"; exit 1; }
sync_samples=()
integer i ns
float t0
for (( r = 1; r <= ROUNDS; r++ )); do
  t0=$EPOCHREALTIME
  for (( i = 0; i < 2000; i++ )); do _abx_sync; done
  ns=$(( (EPOCHREALTIME - t0) * 1e9 / 2000 ))
  sync_samples+=($ns)
done
(( ! ${+_abx_tried} )) || { print -u2 "bench: the precmd hook saw a change and did not take its fast path"; exit 1; }

# (d) Highlighting on. Outside zle, region_highlight and CURSOR are plain parameters, so this
# times abx's shell code but not zle parsing the entries or redrawing.
hl_config=${ABX_CONFIG:h}/highlight.toml
print -r -- $'[options]\nhighlight_pending = true\nhighlight_expanded = true\n'"$(<$ABX_CONFIG)" > $hl_config
ABX_CONFIG=$hl_config $ABX_BIN init zsh > $T/highlight.zsh || exit 1
source $T/highlight.zsh
typeset -A hl_input hl_want
hl_input=(
  hook-hit  'sudo c50'
  hook-miss 'echo hello'
  hook-long "echo $long | c7"
  expand    'sudo c50'
)
# The region_highlight each case must leave: the word left of the cursor, or the expansion.
hl_want=(
  hook-hit  '5 8 underline memo=abx'
  hook-miss ''
  hook-long "$(( ${#hl_input[hook-long]} - 2 )) ${#hl_input[hook-long]} underline memo=abx"
  expand    "5 ${#want[hit-command]} bold memo=abx"
)
hl_cases=(hook-hit hook-miss hook-long expand)
typeset -A hl_samples
for (( r = 1; r <= ROUNDS; r++ )); do
  for c in $hl_cases; do
    region_highlight=() _abx_hl=0 _abx_hl_keep=0
    time_loop $hl_input[$c] noop
    base=$REPLY
    if [[ $c == expand ]]; then
      time_loop $hl_input[$c] _abx_expand key
      [[ $LBUFFER == $want[hit-command] ]] || { print -u2 -r -- "bench: $c did not expand"; exit 1; }
      _abx_redraw  # the redraw after the key applies the expansion's highlight; not timed
    else
      time_loop $hl_input[$c] _abx_redraw
    fi
    total=$REPLY
    if [[ ${(j:;:)region_highlight} != $hl_want[$c] ]]; then
      print -u2 -r -- "bench: $c left region_highlight ${(qqqq)region_highlight}, want ${(qqqq)hl_want[$c]}"
      exit 1
    fi
    hl_samples[$c]+=" $(( (total - base) / N ))"
  done
done

# (e) Abbreviations with a dir. The keystroke path reads the same tables, so (a) should not move.
dir_config=${ABX_CONFIG:h}/dirs.toml
{
  cat $ABX_CONFIG
  integer d
  for (( d = 1; d <= 10; d++ )); do
    mkdir -p $T/d$d || exit 1
    for (( i = 1; i <= 10; i++ )); do
      print -r -- "[[abbr]]"$'\n'"key = \"c$i\""$'\n'"expand = \"dir-$d-$i\""$'\n'"dir = \"$T/d$d\""$'\n'
    done
  done
} > $dir_config
ABX_CONFIG=$dir_config $ABX_BIN init zsh > $T/dirs.zsh || exit 1
builtin cd -q $T/d3
source $T/dirs.zsh
[[ $_abx_cmd[c5] == dir-3-5 && $_abx_cmd[c50] == 'command-50 --flag value' ]] ||
  { print -u2 -r -- "bench: the dir tables are not active in $PWD"; exit 1; }
dir_samples=() chdir_samples=()
for (( r = 1; r <= ROUNDS; r++ )); do
  time_loop $input[hit-command] noop
  base=$REPLY
  time_loop $input[hit-command] _abx_expand
  [[ $LBUFFER == $want[hit-command] ]] || { print -u2 -r -- "bench: dir case did not expand"; exit 1; }
  dir_samples+=($(( (REPLY - base) / N )))
  t0=$EPOCHREALTIME
  for (( i = 0; i < 1000; i++ )); do builtin cd -q $T/d7; builtin cd -q $T/d3; done
  base=$(( (EPOCHREALTIME - t0) * 1e9 ))
  t0=$EPOCHREALTIME
  for (( i = 0; i < 1000; i++ )); do builtin cd -q $T/d7; _abx_chdir; builtin cd -q $T/d3; _abx_chdir; done
  ns=$(( (EPOCHREALTIME - t0) * 1e9 ))
  [[ $_abx_cmd[c5] == dir-3-5 ]] || { print -u2 -r -- "bench: the chpwd hook did not switch tables"; exit 1; }
  chdir_samples+=($(( (ns - base) / 2000 )))
done
builtin cd -q $T

# (c) Startup, alternating with and without abx so drift hits both sides.
mkdir -p $T/with $T/without
$ABX_BIN init zsh --print-loader > $T/with/.zshrc
: > $T/without/.zshrc
startup() {
  float t0=$EPOCHREALTIME
  ZDOTDIR=$1 zsh -d -i -c exit </dev/null >/dev/null 2>&1
  integer ns=$(( (EPOCHREALTIME - t0) * 1e9 ))
  REPLY=$ns
}
with=() without=()
for (( r = 1; r <= STARTUP_RUNS; r++ )); do
  startup $T/without
  without+=($REPLY)
  startup $T/with
  with+=($REPLY)
done
added=()
for (( r = 1; r <= STARTUP_RUNS; r++ )); do
  added+=($(( with[r] - without[r] )))
done

print -r -- "## abx benchmark"
print
print -r -- "zsh $ZSH_VERSION on $OSTYPE, abx $($ABX_BIN --version 2>/dev/null | cut -d' ' -f2), 100 abbreviations (90 command, 10 global)."
print
print -r -- "### (a) Expansion cost per trigger key"
print
print -r -- "Median of $ROUNDS rounds of $N calls each, minus an empty loop. Unit: microseconds."
print
print -r -- "| case | input | median | range |"
print -r -- "| --- | --- | --- | --- |"
for c in $cases; do
  print -r -- "| $c | \`${input[$c][1,24]}${${input[$c][25,-1]}:+…}\` | $(stats ${=samples[$c]}) |"
done
print
print -r -- "### (b) Precmd hook when nothing changed"
print
print -r -- "| median (µs) | range (µs) |"
print -r -- "| --- | --- |"
print -r -- "| $(stats $sync_samples) |"
print
print -r -- "### (c) Added startup"
print
print -r -- "\`zsh -d -i -c exit\`, $STARTUP_RUNS alternating runs per side. Unit: microseconds."
print
print -r -- "| side | median | range |"
print -r -- "| --- | --- | --- |"
print -r -- "| without abx | $(stats $without) |"
print -r -- "| with cached loader | $(stats $with) |"
print -r -- "| added (paired difference) | $(stats $added) |"
print
printf '`abx init zsh --output` for 100 abbreviations, one run including fork and exec: %.2f ms.\n' $(( init_ns / 1e6 ))
print
print -r -- "### (d) Highlighting on"
print
print -r -- "\`highlight_pending\` and \`highlight_expanded\` on. The hook rows are one run of the"
print -r -- "\`zle-line-pre-redraw\` hook. The expand row is a trigger key that expands \`c50\` and marks it."
print -r -- "zle's own parsing of \`region_highlight\` and the redraw are not included. Median of $ROUNDS rounds"
print -r -- "of $N calls each, minus an empty loop. Unit: microseconds."
print
print -r -- "| case | input | median | range |"
print -r -- "| --- | --- | --- | --- |"
for c in $hl_cases; do
  print -r -- "| $c | \`${hl_input[$c][1,24]}${${hl_input[$c][25,-1]}:+…}\` | $(stats ${=hl_samples[$c]}) |"
done
print
print -r -- "### (e) Abbreviations with a dir"
print
print -r -- "10 directories with 10 command abbreviations each, besides the 100. Expansion of \`sudo c50\`"
print -r -- "inside one of them, and the chpwd hook switching between two of them, without the \`cd\` itself."
print -r -- "Median of $ROUNDS rounds. Unit: microseconds."
print
print -r -- "| case | median | range |"
print -r -- "| --- | --- | --- |"
print -r -- "| hit-command in a dir | $(stats $dir_samples) |"
print -r -- "| chpwd hook per cd | $(stats $chdir_samples) |"
