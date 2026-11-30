#!/usr/bin/env zsh
# Measure what abx costs inside zsh and print a Markdown report.
#
#   zsh -f bench/bench.zsh [path/to/abx]
#
# (a) _abx_expand per call, 100 abbreviations loaded, minus the cost of the empty loop.
#     This is the work abx adds to a Space, ; | & or Enter keypress.
# (b) _abx_sync per prompt when nothing changed (stat calls plus one short read).
# (c) Added startup: `zsh -i -c exit` with the cached loader in .zshrc versus an empty .zshrc.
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

# Median and range of integer nanoseconds, printed in microseconds.
stats() {
  local -a s=(${(on)@})
  printf '%.3f | %.3f to %.3f' $(( s[(${#s} + 1) / 2] / 1e3 )) $(( s[1] / 1e3 )) $(( s[-1] / 1e3 ))
}

# Time N calls of $1 (a function name) with LBUFFER=$2. Sets REPLY to total nanoseconds and
# leaves LBUFFER as the last call left it.
time_loop() {
  local fn=$1 input=$2
  integer i
  float t0=$EPOCHREALTIME
  for (( i = 0; i < N; i++ )); do
    LBUFFER=$input
    RBUFFER=
    $fn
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
    time_loop noop $input[$c]
    base=$REPLY
    time_loop _abx_expand $input[$c]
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
[[ $head == "# abx $_abx_gen" ]] || { print -u2 "bench: cache generation mismatch"; exit 1; }
sync_samples=()
integer i ns
float t0
for (( r = 1; r <= ROUNDS; r++ )); do
  t0=$EPOCHREALTIME
  for (( i = 0; i < 2000; i++ )); do _abx_sync; done
  ns=$(( (EPOCHREALTIME - t0) * 1e9 / 2000 ))
  sync_samples+=($ns)
done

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
