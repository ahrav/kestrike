#!/usr/bin/env bash
set -Eeuo pipefail

: "${EVIDENCE:=$PWD/evidence}"
# Lanes and the processes they start may change directory, so a relative
# EVIDENCE is anchored to the directory the lane started in. The judges' writer
# refuses a path that holds a `..` step, so the leading `..` steps of a relative
# EVIDENCE are folded here against the physical starting directory, which is
# where the kernel takes them, and a run of slashes behind a step goes with it,
# since the run parts two steps as one slash does. Every later component stays
# as it is named: an evidence directory that is a link stays a link, and that
# writer refuses it.
case $EVIDENCE in
  /*) ;;
  .. | ../*)
    EVIDENCE_ANCHOR=$(pwd -P)
    while [[ $EVIDENCE == .. || $EVIDENCE == ../* ]]; do
      EVIDENCE_ANCHOR=${EVIDENCE_ANCHOR%/*}
      EVIDENCE=${EVIDENCE#..}
      while [[ $EVIDENCE == /* ]]; do EVIDENCE=${EVIDENCE#/}; done
    done
    EVIDENCE=$EVIDENCE_ANCHOR${EVIDENCE:+/$EVIDENCE}
    : "${EVIDENCE:=/}"
    ;;
  *) EVIDENCE=$PWD/$EVIDENCE ;;
esac
if [ "${1:-}" = tlc ]; then
  if [[ $# != 2 || ( $2 != pr && $2 != scheduled ) ]]; then
    printf 'usage: rust-lane.sh tlc pr|scheduled\n' >&2
    exit 2
  fi
  : "${STABLE:?tlc needs the pinned toolchain}"
  while [[ $EVIDENCE != / && ( $EVIDENCE == */ || $EVIDENCE == */. ) ]]; do
    EVIDENCE=${EVIDENCE%/*}
    : "${EVIDENCE:=/}"
  done
  if [[ $EVIDENCE/ == */../* || -L $EVIDENCE || ( -e $EVIDENCE && ! -d $EVIDENCE ) ]]; then
    printf 'tlc: the evidence path is not a plain directory: %s\n' "$EVIDENCE" >&2
    exit 2
  fi
  old_tlc=("$EVIDENCE"/{results.json,tlc.argv,tlc.exit,tlc.txt,tlctools.txt,identity.txt,identity.json,pins.txt,report.json,receipt.json,credit.json,exit.txt,failure.txt})
  for old in "${old_tlc[@]}"; do
    if [[ -L $old || ( -e $old && ! -f $old ) ]]; then
      printf 'tlc: an old evidence record is not a regular file: %s\n' "$old" >&2
      exit 2
    fi
  done
  if [[ -L $EVIDENCE/tlc || ( -e $EVIDENCE/tlc && ! -d $EVIDENCE/tlc ) ]]; then
    printf 'tlc: the old TLC output is not a directory: %s\n' "$EVIDENCE/tlc" >&2
    exit 2
  fi
  if [[ -d $EVIDENCE/tlc ]] && mountpoint -q -- "$EVIDENCE/tlc"; then
    printf 'tlc: the old TLC output is a mount point: %s\n' "$EVIDENCE/tlc" >&2
    exit 2
  fi
  rm -f -- "${old_tlc[@]}"
  rm -rf --one-file-system -- "$EVIDENCE/tlc"
fi
while [[ $EVIDENCE == ?*/ || $EVIDENCE == ?*/. ]]; do EVIDENCE=${EVIDENCE%.}; EVIDENCE=${EVIDENCE%/}; done
: "${GITHUB_STEP_SUMMARY:=$EVIDENCE/summary.md}"
# `plants-due` reads Git, the plant store and, through the launcher, Cargo's answer for the crate's test targets.
# It asks the Cargo of the toolchain STABLE names and starts with STABLE unset, where it asks none; every other
# lane and the usage line read STABLE.
[ "${1:-}" = plants-due ] || STABLE_CARGO=(cargo "+$STABLE")
REGISTRY_TESTS=4
# The simulation worker's protocol contract case, which the workspace lane runs under cfg(protocol_contract).
CONTRACT_CASE=contract::the_supervisor_parses_every_worker_form
# With four test threads, the workspace lane caps each process matched by `UNIT_TEST_PROCESSES` at
# `LIBRARY_PEAK_MIB` MiB of peak resident memory. With every unit test in the
# library's process, that process peaked at 2.2 to 3.1 GiB on aarch64 and at 2385 MiB in the lane's run on the
# x86-64 build runner; with the tests of `net` in `net_unit`, the library's peaks at 1.5 GiB and `net_unit`'s at
# 2.2 GiB on aarch64. The bound fails the lane well below a build runner's memory.
LIBRARY_PEAK_MIB=4096
# The workspace lane requires a separate receipt row for each matched process to verify its peak resident memory
# against `LIBRARY_PEAK_MIB`.
UNIT_TEST_PROCESSES=('kestrike-[0-9a-f]+' 'net_unit-[0-9a-f]+' 'failover_unit-[0-9a-f]+' 'storage_unit-[0-9a-f]+')
# The bound on the peak resident memory of the largest process of one of the workspace lane's build steps, in MiB,
# where the lane builds on two Cargo jobs, the count the workflow gives the lane's step. That process is the
# compiler of a test target that holds Kestrike's whole module tree, and a build runner's service ends the
# step where its processes together pass the service's memory maximum of 12288 MiB. On an aarch64 host (8 CPUs,
# 30 GiB, no swap), on two jobs from an empty target directory, the four build steps read 5228, 9029, 6078 and
# 9394 MiB: the worker's target, `net_unit`, `failover_unit` and the library's test target. The bound stands
# 1024 MiB under the maximum, so a step fails here, with its figure, while the compiler still fits a runner, and
# the growth of a target that passes it asks for the move of another module's unit tests to a target of their own.
COMPILER_PEAK_MIB=11264
# The codegen units of a release build of a test target that holds Kestrike's whole module tree: the
# library test target, which the `loom` and tag comparison lanes build, and the worker's target, which the fuzz
# lanes build instrumented. The release profile builds each crate as one unit (the root Cargo.toml). At one unit
# the compiler of the library test target, which holds the module tree and every unit test, passed 23 GiB on an
# aarch64 host and did not finish inside 24 GiB; at 16 it peaks near 13 GiB, as it did before the profile named a
# count. The instrumented worker ships nowhere and builds on a runner whose step ends at 12288 MiB, so it keeps
# the count it had before the profile named one. Each of these lanes sets CARGO_PROFILE_RELEASE_CODEGEN_UNITS at
# this count on its build and records it: the loom and fuzz lanes as a line of pins.txt, the tag comparison in
# its build identity.
LIBRARY_TEST_UNITS=16
# The seconds of the longest run of the TLC lane's `scheduled` profile on `kestrike-ci-heavy`, the runner class the
# schedule uses, whose service gives a job a four-CPU quota and a 12 GiB memory maximum: the lane's seconds from
# its start to the end of its judgment, which a job's record holds as the seconds of the lane's step. A run that
# its limit stopped counts at that limit. The lane's allowance, which it counts from its start, holds twice the
# measure, as a build step's deadline holds twice its build. A tenth above the measure is no margin for this lane:
# one set of cases takes a tenth longer on one night than on another, and each case the profile gains adds its
# seconds. The lane's `tlc-lane took` line states each run's figure, the lane's seconds from its start to the end of
# its judgment, beside the allowance; the line `tlc took` above it states the model check's part alone, beside the
# limit the check ran under. A scheduled run on that class that takes longer than this figure moves the figure, and
# with it the `timeout` of the workflow's step, which holds the allowance and five minutes.
TLC_MEASURED_SECONDS=6300
# The seconds of the longest run of the Kani lane's `scheduled` profile on `kestrike-ci-heavy`: the seconds of all
# batches, which the lane counts from the start of its run record. A run that the total stopped counts at the
# total. The figure is of runs at three workers, one fewer than the lane gives the profile, and a fourth worker
# shortens the batches of several harnesses, so the figure stands above a run at four until a scheduled run on
# that class states its own. The scheduled total holds twice the measure, for the
# TLC allowance's reasons: two nights on one cut differ by more than a tenth, and each harness the profile gains
# adds its seconds. The lane's `kani-run took` line states each run's seconds beside the total. A scheduled run on
# that class that takes longer than this figure moves the figure, and with it the `timeout` of the workflow's
# step, which holds the provision's and the listing's deadlines, the total and five minutes.
KANI_MEASURED_SECONDS=12600
# The case of the ordinary suite that mounts: it hides a process behind a `hidepid` procfs in namespaces of its own.
# The kernel refuses every mount(2) to a process of a Landlock domain that handles file-system rights, in a user
# namespace of its own too, so a held test binary's run of the case takes its `not run` path and passes without its
# body. The workspace lane runs the case outside the hold in a step of its own.
MOUNT_CASE=bind::walk_thread_capability_tests::a_walk_from_a_thread_that_cannot_trace_every_process_has_no_answer
mkdir -p "$EVIDENCE"
trap 'on_error "$LINENO" "$BASH_COMMAND"' ERR

CHILD=
TIMER=
# REAPED holds `<leader PID>:<cutoff>` when `drain_group` or `stop_group` finds the leader reaped. The cutoff is a
# start time in clock ticks. `stop_group` reuses the cutoff when the leader PID matches.
REAPED=
# Non-empty while `deadline` starts its command and its timer, and `stopped` once a stop arrived meanwhile.
STARTING=
# COPY_PID names only the copier that `judge` starts, so the lane clears any inherited value.
unset COPY_PID

# Stops the process group that `leader` leads: TERM, up to 30 seconds for the leader to exit, then KILL. A process
# that `setsid "$@" &` has forked leads no group until the `setsid` program has called setsid(), so a TERM to a
# group that does not exist yet goes to the leader's own process ID. The wait is for a leader this shell has not
# reaped by the time the grace runs: a leader that the TERM has ended by then has no exit to wait for. Bash keeps
# a finished background job in its table until it next reads a command string, a trap's among them, or ends its
# wait for a foreground command, and `wait -n` on the process ID of a job that is gone waits for the grace alone.
#
# Bash reaps an ended child in its SIGCHLD handler, which can run between any two commands, and the kernel can give
# a reaped leader's number to a new process once no process holds it as its group or session ID. `stop_group`
# reads the process table ahead of the TERM, the wait and the KILL. A parent ID of `$BASHPID` in
# `/proc/$leader/stat` shows a child of this shell at the leader's number: the leader, unless a later child of the
# shell has reused the reaped leader's PID. The kernel can reuse a number between a read and the `kill` behind it.
# `stop_group` reads each record whole because a process name can contain a newline.
stop_group() {
  local leader=$1 grace now record='' entry fields held='' IFS=' '
  # A `/proc` of another PID namespace numbers other processes, so its records say nothing of this leader. Where
  # `/proc` does not show this shell under its own ID, or cannot be read, `stop_group` prints a line and sends
  # no signal.
  read -r -d '' record 2>/dev/null < /proc/self/stat || true
  if [ "${record%% *}" != "$BASHPID" ]; then
    echo "stop_group: /proc does not show this shell as $BASHPID; the group of $leader gets no signal" >&2
    return 0
  fi
  record=''
  read -r -d '' record 2>/dev/null < "/proc/$leader/stat" || true
  if [[ ${record##*) } == ?" $BASHPID "* ]]; then
    # A live child at the number shows that a cutoff REAPED holds for that number is an earlier leader's.
    [[ ${REAPED-} != "$leader":* ]] || REAPED=''
    kill -TERM -- "-$leader" 2>/dev/null || kill -TERM "$leader" 2>/dev/null || true
  fi
  sleep 30 &
  grace=$!
  record=''
  read -r -d '' record 2>/dev/null < "/proc/$leader/stat" || true
  [[ ${record##*) } != ?" $BASHPID "* ]] || wait -n "$leader" "$grace" || true
  # The cutoff is the start time of a process forked here, read from that process's own record, so it shares the
  # clock and the unit of every start time the scan compares. Taking it before the leader check keeps it ahead of
  # any process that reuses the leader PID after the check. A matching parent ID qualifies the group for KILL. A
  # record with another parent shows a later process at the number, and the group gets nothing. With no record at
  # the number, the leader is reaped, and a process of its group that it left behind keeps the number from reuse.
  # `stop_group` then uses the cutoff REAPED holds for this leader, or the one taken here, and sends the KILL only
  # if a process has the leader's number as its group and session IDs and started at or before the cutoff. The scan
  # misses a live group whose members all started after the cutoff.
  record=$(record=''; read -r -d '' record 2>/dev/null < /proc/self/stat || true; printf %s "$record")
  fields=(${record##*) })
  now=${fields[19]-}
  [[ $now =~ ^[0-9]+$ ]] || now=''
  record=''
  read -r -d '' record 2>/dev/null < "/proc/$leader/stat" || true
  if [ -n "$record" ]; then
    [[ ${record##*) } != ?" $BASHPID "* ]] || held=child
  else
    [[ ${REAPED-} == "$leader":* ]] || REAPED=$leader:$now
    for entry in /proc/[0-9]*/stat; do
      record=''
      read -r -d '' record < "$entry" || true
      fields=(${record##*) })
      if [ "${fields[2]-}" = "$leader" ] && [ "${fields[3]-}" = "$leader" ] && [ "${fields[19]-}" -le "${REAPED#*:}" ]; then
        held=member
        break
      fi
    done 2>/dev/null
  fi
  [ -z "$held" ] || kill -KILL -- "-$leader" 2>/dev/null || true
  # The timer gets its KILL only where its record shows a child of this shell: the `wait -n` reaps a timer that
  # ended first, and the kernel can then reuse its number.
  record=''
  read -r -d '' record 2>/dev/null < "/proc/$grace/stat" || true
  [[ ${record##*) } != ?" $BASHPID "* ]] || kill -KILL "$grace" 2>/dev/null || true
  wait "$grace" 2>/dev/null || true
  # The wait is for a leader the child check matched. A leader the scan stood in for is reaped, and Bash can hold
  # such a job as running, where a wait would block.
  [ "$held" != child ] || wait "$leader" 2>/dev/null || true
}

# After the batch leader exits, `drain_group` sends its group TERM, makes up to 300 sleeps of 0.1 seconds while the
# group stays, and then sends KILL. `deadline` has reaped the leader, and a process of its group that it left behind
# keeps the number from reuse. `drain_group` takes its cutoff before its first process-table scan, as `stop_group`
# takes its own, and publishes it in REAPED for a stop of the same leader. Before each signal, `drain_group`
# requires an empty read of `/proc/$leader/stat` and a process whose group and session IDs equal `$leader` and
# whose start time is at or before the cutoff. A table scan reads each entry that `/proc/[0-9]*/stat` names, and a
# drain makes up to 302 turns, so a turn scans the table only when `members` lists no record that still matches. A
# turn reads the listed records from the front, drops each that fails the match and stops at the first that
# matches. A scan keeps in `members` each record that matches. The turn's signal follows the read of its first
# matching record, in a scan as in a read of the listed records. A scan reads the table to its end on a turn that
# sends TERM or waits, and the KILL ends the drain at that first match. A turn whose scan finds no match ends the
# drain. The scan misses a live group whose members all started after the cutoff, and the kernel can reuse the
# number between the read of a matching record and the `kill` behind it. Where `/proc` does not show this shell
# under its own ID, or cannot be read, `drain_group` prints a line and sends no signal.
drain_group() {
  local leader=$1 waited=0 now record='' index fields pass held members=() IFS=' '
  read -r -d '' record 2>/dev/null < /proc/self/stat || true
  if [ "${record%% *}" != "$BASHPID" ]; then
    echo "drain_group: /proc does not show this shell as $BASHPID; the group of $leader gets no signal" >&2
    return 0
  fi
  record=$(record=''; read -r -d '' record 2>/dev/null < /proc/self/stat || true; printf %s "$record")
  fields=(${record##*) })
  now=${fields[19]-}
  [[ $now =~ ^[0-9]+$ ]] || now=''
  REAPED=$leader:$now
  while :; do
    held=''
    record=''
    read -r -d '' record 2>/dev/null < "/proc/$leader/stat" || true
    [ -z "$record" ] || break
    for pass in listed table; do
      [ "$pass" = listed ] || members=(/proc/[0-9]*/stat)
      for index in "${!members[@]}"; do
        record=''
        read -r -d '' record < "${members[index]}" || true
        fields=(${record##*) })
        if [ "${fields[2]-}" = "$leader" ] && [ "${fields[3]-}" = "$leader" ] && [ "${fields[19]-}" -le "$now" ]; then
          if [ -z "$held" ]; then
            held=1
            if [ "$waited" -eq 0 ]; then
              kill -TERM -- "-$leader" 2>/dev/null || true
            elif [ "$waited" -gt 300 ]; then
              kill -KILL -- "-$leader" 2>/dev/null || true
              break 3
            fi
            [ "$pass" = table ] || break 2
          fi
        else
          unset 'members[index]'
        fi
      done 2>/dev/null
    done
    [ -n "$held" ] || break
    [ "$waited" -eq 0 ] || sleep 0.1
    waited=$((waited + 1))
  done
}

# Background children inherit ignored SIGINT, so shutdown sends SIGTERM. The
# exit record marks the lane interrupted, whatever a judged run wrote before.
# The copier of a judged suite's output is no member of the suite's group and
# reads until the last holder of the suite's pipe closes it, which a process
# outside that group may never do, so the stop kills the copier: run.txt then
# holds what was copied until the stop. Bash unsets COPY_PID when it reaps the
# copier, so the kill goes to no process ID this shell has reaped. Bash runs a
# trap between two commands, so a stop can arrive behind the start of a
# command and ahead of the line that names it in CHILD or TIMER. While STARTING
# is set the handler stops nothing: it leaves `stopped` there and returns, and
# `deadline` runs the stop once both are named. The handler waits for the
# timer it ends, so the lane exits with no child of its own left to list. It
# waits only where its `kill` found the timer. Bash leaves a `wait` for a
# trapped signal by a jump out of its signal handler, and where the kernel
# had just ended that `wait` with the timer's exit, the jump drops the exit:
# one TERM to the shell's process group reaches the timer too, and the timer
# can exit first. The kernel has then reaped the timer, the shell's job table
# holds it as running, and a `wait` for it would last until the command ends,
# which the handler has not stopped yet. A `kill` that finds no process at
# the timer's ID names a timer the shell has reaped, with no exit to wait for.
on_signal() {
  local copier
  if [ -n "$STARTING" ]; then
    STARTING=stopped
    return
  fi
  trap '' TERM INT
  printf '143\n' > "$EVIDENCE/exit.txt"
  if [ -n "$TIMER" ]; then
    ! kill "$TIMER" 2>/dev/null || wait "$TIMER" 2>/dev/null || true
  fi
  # `stop_group` reads from the process table whether this shell has reaped CHILD's leader: it sends TERM and
  # runs `wait -n` only behind a parent-ID check that matches `$BASHPID`.
  if [ -n "$CHILD" ]; then
    stop_group "$CHILD"
  fi
  copier=${COPY_PID-}
  if [ -n "$copier" ]; then
    kill -KILL "$copier" 2>/dev/null || true
    wait "$copier" 2>/dev/null || true
  fi
  exit 143
}
trap on_signal TERM INT

# Runs a command as the leader of its own process group and stops the group with `stop_group` when the limit
# passes. With --drain, `drain_group` stops what remains of the group after the leader exits, and CHILD names the
# group to the lane's stop handler until `drain_group` returns. On a timeout, TIMER stays empty throughout
# `stop_group`. STARTING is set from ahead of the command's start until CHILD and TIMER name the command and the
# timer, and a stop the handler put off in between runs on the line behind.
deadline() {
  local limit code=0 finished drain= started
  [ "$1" != --drain ] || { drain=1; shift; }
  limit=$1
  shift
  STARTING=1
  setsid "$@" &
  CHILD=$!
  sleep "$limit" &
  TIMER=$! started=$STARTING STARTING=''
  [ "$started" != stopped ] || on_signal
  wait -n -p finished "$CHILD" "$TIMER" || code=$?
  if [ "$finished" = "$TIMER" ]; then
    TIMER=''
    echo "deadline: $1 passed $limit; stopping it" >&2
    stop_group "$CHILD"
    code=124
  else
    kill "$TIMER" 2>/dev/null || true
    if [ -n "$drain" ]; then
      TIMER=''
      drain_group "$CHILD"
    fi
  fi
  CHILD='' TIMER=''
  return "$code"
}

fail() {
  echo "::error::$1"
  printf '%s\n' "$1" > "$EVIDENCE/failure.txt"
  printf -- '- red: %s\n' "$1" >> "$GITHUB_STEP_SUMMARY"
  exit 1
}

on_error() {
  fail "rust-lane.sh failed at line $1: ${2%%$'\n'*}"
}

# Runs the judge command that follows its first argument in this shell and sets the array that argument names to the
# command's output lines. A refusal fails the lane with the command's words and its own reason; the command's
# messages of a run that passes go to stderr.
judged() {
  local -n lines=$1
  local reason
  shift
  reason=$("$@" 2>&1 >"$EVIDENCE/judged.txt") || fail "$* refused: $reason"
  [ -z "$reason" ] || printf '%s\n' "$reason" >&2
  mapfile -t lines < "$EVIDENCE/judged.txt"
  rm -f "$EVIDENCE/judged.txt"
}

summary() {
  printf '%s\n' "$@" >> "$GITHUB_STEP_SUMMARY"
}

# Each checker lane calls this ahead of its judgment, and a Quint shard ahead of its `quint.exit`, so a lane whose
# lock changed ends before a report, a receipt or a shard's exit exists. LOCK_PATH is empty where the start kept no
# digest.
lock_check() {
  local digest=
  [ -n "$LOCK_PATH" ] || return 0
  if [ -f "$LOCK_PATH" ] && [ ! -L "$LOCK_PATH" ]; then
    digest=$(sha256sum 2>/dev/null < "$LOCK_PATH") || digest=
  fi
  [ -n "$digest" ] && [ "$digest" = "$LOCK_DIGEST" ] \
    || fail "Cargo.lock changed during the lane; a command resolved the workspace without --locked"
}

# pkg-config over the selected install's metadata alone.
native_pc() {
  PKG_CONFIG_PATH="$SPDK_PKG_CONFIG_PATH" PKG_CONFIG_LIBDIR="$SPDK_PKG_CONFIG_PATH" pkg-config "$@"
}

pins() {
  local header spdk dpdk
  target_dir
  # SPDK installs its headers under the bundled DPDK's prefix, and only
  # libdpdk's metadata names the include directory.
  native_pc --print-errors --exists libdpdk 2>"$EVIDENCE/pkg-config.txt" \
    || fail "DPDK metadata unavailable in $SPDK_PKG_CONFIG_PATH: $(cat "$EVIDENCE/pkg-config.txt")"
  INCLUDEDIR=$(native_pc --variable=includedir libdpdk 2>"$EVIDENCE/pkg-config.txt") \
    || fail "DPDK pkg-config: $(cat "$EVIDENCE/pkg-config.txt")"
  [ -n "$INCLUDEDIR" ] || fail "DPDK pkg-config names no includedir"
  header=$INCLUDEDIR/spdk/version.h
  spdk=$(awk '$1 == "#define" && $2 ~ /^SPDK_VERSION_(MAJOR|MINOR|PATCH)$/ {print $3}' "$header" 2>&1 \
    | paste -sd.) || fail "SPDK header: $spdk"
  dpdk=$(native_pc --modversion libdpdk 2>&1) \
    || fail "DPDK pkg-config: $dpdk"
  [ "$spdk" = "$SPDK_VERSION" ] || fail "SPDK $spdk, pinned $SPDK_VERSION"
  [ "$dpdk" = "$DPDK_VERSION" ] || fail "DPDK $dpdk, pinned $DPDK_VERSION"
  toolchain_pins
  PINS=("- SPDK $spdk at $SPDK_COMMIT; DPDK $dpdk at $DPDK_COMMIT"
    "- SPDK_PKG_CONFIG_PATH $SPDK_PKG_CONFIG_PATH; bindings crates/spdk-sys/src/generated"
    "${TOOLCHAIN_PINS[@]}")
}

toolchain_pins() {
  target_dir
  TOOLCHAIN_PINS=("- $(rustc "+$STABLE" --version); $(rustc "+$NIGHTLY" --version)"
    "- $("${STABLE_CARGO[@]}" fuzz --version); host $(uname -srm); CPU $CPU"
    "- target cache $CACHE_KEY")
}

toolchains() {
  rustup toolchain install "$STABLE" --profile minimal --component rustfmt,clippy \
    && rustup toolchain install "$NIGHTLY" --profile minimal --component miri,rust-src \
    && { [ "$("${STABLE_CARGO[@]}" fuzz --version 2>/dev/null)" = "cargo-fuzz $CARGO_FUZZ" ] \
      || "${STABLE_CARGO[@]}" install cargo-fuzz --version "$CARGO_FUZZ" --locked; }
}

# The host CPU keys the target cache: `model name` identifies it on x86, and
# on AArch64 the first core's `CPU implementer` and `CPU part` identify it.
target_dir() {
  CPU=$(awk -F': ' '/^model name/ {name = $2; exit}
    /^CPU implementer/ && implementer == "" {implementer = $2}
    /^CPU part/ && part == "" {part = $2}
    END {print name != "" ? name : implementer != "" && part != "" ? "implementer " implementer " part " part : ""}' \
    /proc/cpuinfo)
  [ -n "$CPU" ] || fail "/proc/cpuinfo names no CPU model"
  CACHE_KEY=$(printf '%s %s' "$CPU" "$STABLE" | sha256sum | cut -c1-16)
  export CARGO_TARGET_DIR="$HOME/.cache/kestrike-target/$CACHE_KEY${1:+-$1}"
}

# Runs a command with its output in the evidence file of the step's name. Behind the command it writes one line to
# the lane's output, which a job's log keeps: the step's name and the whole seconds the command took, and where
# the command is `deadline`, the limit it ran under. A deadline holds a multiple of its step's measured run on the
# runner class that runs the lane, and these lines are that measure for the runner of the job. A command that
# fails states its seconds ahead of the last lines of its file.
step() {
  local name=$1 code=0 began=$SECONDS limit=
  shift
  if [ "$1" = deadline ]; then
    limit=$2
    [ "$limit" != --drain ] || limit=$3
  fi
  "$@" > "$EVIDENCE/$name.txt" 2>&1 || code=$?
  echo "$name took $((SECONDS - began)) s${limit:+ of its $limit deadline}"
  [ "$code" -eq 0 ] || {
    [ "$code" -ne 124 ] || printf '124\n' > "$EVIDENCE/exit.txt"
    tail -n 40 "$EVIDENCE/$name.txt"
    fail "$name failed; see $name.txt in the evidence"
  }
}

# Records the selected install's identities: the compilers its archives name,
# its configure record, the hash of every archive and the install record its
# target, sanitizer and flags select, with the generated output the record
# names. The compile evidence covers this host's architecture alone. Leaves
# the selection in NATIVE_RECORD, NATIVE_OUTPUT, NATIVE_SANITIZER,
# NATIVE_COMPILERS, NATIVE_CONFIGURE, NATIVE_ARCHIVES, NATIVE_LIBDIR and
# NATIVE_LINEAGE: the record's sha256 when it carries the controlled build's
# lineage, `unrecorded` otherwise. native_identity appends NATIVE_LINEAGE to PINS.
native_identity() {
  local includedir=$INCLUDEDIR libdir flags cflags libs roots line normalized sanitizer record records=() output compilers archives
  local configure_sha configure_keys measured lineage installs targets=() forms i
  libdir=$(native_pc --variable=libdir libdpdk 2>"$EVIDENCE/pkg-config.txt") \
    || fail "DPDK pkg-config: $(cat "$EVIDENCE/pkg-config.txt")"
  flags=$(native_pc --cflags libdpdk spdk_nvme spdk_env_dpdk 2>"$EVIDENCE/pkg-config.txt") \
    || fail "native pkg-config: $(cat "$EVIDENCE/pkg-config.txt")"
  read -r -a cflags <<<"$flags"
  [ "${cflags[0]}" = "-I$includedir" ] \
    || fail "the install's flags open with ${cflags[0]}, not its include root -I$includedir"
  roots=$(printf '%s\n' "${cflags[@]}" | grep -cxF -- "-I$includedir")
  [ "$roots" -eq 1 ] || fail "the install's flags name its include root -I$includedir $roots times"
  # The -lasan rule crates/spdk-sys/native/select.rs (sanitizer) reads an
  # ASan install by.
  libs=$(native_pc --static --libs libdpdk 2>"$EVIDENCE/pkg-config.txt") \
    || fail "DPDK link metadata: $(cat "$EVIDENCE/pkg-config.txt")"
  sanitizer=
  [[ " $libs " != *" -lasan "* ]] || sanitizer=address
  # The line crates/spdk-sys/native/select.rs (flags_line) selects by, with
  # the install's include root normalized as that module normalizes it.
  line="Target: $(uname -m)-unknown-linux-gnu.${sanitizer:+ Sanitizer: $sanitizer.} Flags: ${cflags[*]} -Inative"
  installs=(crates/spdk-sys/src/generated/installs/*)
  for record in "${installs[@]}"; do
    targets+=("$(grep -m1 '^Target: ' "$record" || true)")
  done
  normalized=$(crates/spdk-sys/native/install.sh normalize "$line" "${targets[@]}") \
    || fail "normalizing the install records' target lines failed"
  mapfile -t forms <<<"$normalized"
  for i in "${!installs[@]}"; do
    [ "${forms[i + 1]:-}" != "${forms[0]}" ] || records+=("${installs[i]}")
  done
  [ "${#records[@]}" -eq 1 ] || fail "${#records[@]} install records name \`$line\`"
  output=$(sed -n 's/^Output: //p' "${records[0]}")
  [ -d "crates/spdk-sys/src/generated/outputs/$output" ] \
    || fail "${records[0]} names the output $output, which crates/spdk-sys/src/generated/outputs lacks"
  measured=$(crates/spdk-sys/native/install.sh measure "$libdir" "$includedir" "$EVIDENCE" 2> "$EVIDENCE/measure.txt") \
    || fail "measuring the install: $(cat "$EVIDENCE/measure.txt")"
  compilers=$(sed -n 's/^Compilers: //p' <<<"$measured")
  configure_sha=$(sed -n 's/^Configure: //p' <<<"$measured")
  archives=$(sha256sum < "$EVIDENCE/native-archives.txt" | cut -c1-64)
  # A record carrying the controlled build's lineage must name the pinned commits and what this install
  # measures; the record's digest is the identity receipts and envelopes bind.
  lineage=$(grep -E '^(Source|Patches|Build inputs|Compilers|Configure|Archive): ' "${records[0]}" | LC_ALL=C sort || true)
  if [ -n "$lineage" ]; then
    ! grep -qxE 'Build inputs: (unrecorded|stale)' <<<"$lineage" \
      || fail "${records[0]} records no digest of its build inputs"
    printf '%s\n' "Source: SPDK $SPDK_COMMIT DPDK $DPDK_COMMIT" "$measured" | LC_ALL=C sort > "$EVIDENCE/native-lineage.txt"
    [ "$lineage" = "$(cat "$EVIDENCE/native-lineage.txt")" ] \
      || fail "${records[0]} records a lineage this install does not measure (native-lineage.txt); a changed source, patch set, compiler, configuration or archive needs a new controlled build record"
    NATIVE_LINEAGE=$(sha256sum < "${records[0]}" | cut -c1-64)
  else
    NATIVE_LINEAGE=unrecorded
  fi
  configure_keys=$(grep -E 'SPDK_CONFIG_ARCH|RTE_MACHINE' "$EVIDENCE/native-configure.txt" | paste -sd';')
  NATIVE_RECORD=${records[0]} NATIVE_OUTPUT=crates/spdk-sys/src/generated/outputs/$output
  NATIVE_SANITIZER=$sanitizer NATIVE_COMPILERS=$compilers NATIVE_LIBDIR=$libdir
  NATIVE_CONFIGURE=$configure_sha NATIVE_ARCHIVES=$archives
  PINS+=("- install record ${records[0]} lineage $NATIVE_LINEAGE")
  {
    echo "- selected install $includedir; record ${records[0]} with generated crates/spdk-sys/src/generated/outputs/$output for \`$line\`"
    echo "- install compilers $compilers"
    echo "- install configure settings $configure_sha: $configure_keys"
    echo "- install archives $(wc -l < "$EVIDENCE/native-archives.txt") with sha256 $archives (native-archives.txt)"
    echo "- install record lineage $NATIVE_LINEAGE"
    echo "- compiling here is evidence for $(uname -m) alone; every other architecture's directory needs a receipt from its own host"
    echo "- the one-copy registry check scans library names in the process map; renamed, shared or static duplicates are outside its evidence"
  } > "$EVIDENCE/native.txt"
}

preflight() {
  local listed modules
  pins
  native_identity
  modules=$(python3 -c 'import json; print(json.dumps(sorted(json.load(open("scripts/test-inventory.json"))["loom"])))')
  echo "loom-modules=$modules" >> "${GITHUB_OUTPUT:-/dev/null}"
  summary "### Native pins" "${PINS[@]}" "$(cat "$EVIDENCE/native.txt")" "- Loom modules $modules"
  step registry-list "${STABLE_CARGO[@]}" test --locked -p spdk-sys --lib registry_tests -- --list
  listed=$(grep -c ': test$' "$EVIDENCE/registry-list.txt" || true)
  [ "$listed" -eq "$REGISTRY_TESTS" ] || fail "$listed registry tests listed, declared $REGISTRY_TESTS"
  step registry-run deadline 20m \
    "${STABLE_CARGO[@]}" test --locked -p spdk-sys --lib registry_tests --no-fail-fast
  grep -Eq "^test result: ok\. $REGISTRY_TESTS passed; 0 failed; 0 ignored;" \
    "$EVIDENCE/registry-run.txt" || fail "the $REGISTRY_TESTS registry tests did not all pass"
  summary "- the $REGISTRY_TESTS device-free registry tests passed; no hardware qualification is claimed"
}

listings() {
  step list "${LIST[@]}" -- --list
  step ignored "${LIST[@]}" -- --list --ignored
  bash scripts/tool.sh select-tests listing "$@" --list "$EVIDENCE/list.txt" \
    --ignored "$EVIDENCE/ignored.txt" > "$EVIDENCE/selection.json"
}

# Runs RUN, the lane's suite, under its watchdog, records its exit status and judges what it printed. The suite's
# standard output and error are a pipe, and a copier of the lane's own, outside the suite's process group, writes
# what arrives into run.txt. No process of the suite holds a descriptor of that file, so through the streams it
# inherits a process of the suite adds to run.txt by printing and neither truncates the file nor writes over a line
# that stands in it. The file opened by its name is the hold's to refuse, in a lane that has one. The pipe is this
# shell's standard output while the suite runs, and the shell prints nothing there: run.txt holds what the suite
# printed and no line of the lane's, and the watchdog's line goes to the lane's standard error. The copier ends
# when the last holder of the pipe has closed it, and the lane waits for that end ahead of the judge, so run.txt
# holds the tail of a suite its watchdog stopped. The copier holds one end of a second pipe on its descriptor 3
# until it ends, and the lane reads the other: a process that outlives the suite with the suite's pipe open holds
# the lane 30 seconds, after which the lane kills the copier, says so on standard error and judges what the suite
# had printed by then. A copier that ended at anything but the pipe's end, on a signal or a failed write, fails the
# lane: run.txt may lack lines the suite printed.
judge() {
  local watchdog=$1 code copier out ended waited
  shift
  code=0 waited=0
  coproc COPY { exec cat 3>&1 > "$EVIDENCE/run.txt"; }
  copier=$COPY_PID
  exec {out}>&"${COPY[1]-}"- {ended}<&"${COPY[0]-}"-
  deadline "$watchdog" bash -c 'exec "$@" 2>&1' bash "${RUN[@]}" >&"$out" || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  exec {out}>&-
  read -r -t 30 -u "$ended" || waited=$?
  exec {ended}<&-
  if [ "$waited" -gt 128 ]; then
    echo "judge: a process holds the suite's output open 30 seconds after the suite ended; run.txt holds what the suite printed until now" >&2
    kill -KILL "$copier" 2>/dev/null || true
    wait "$copier" 2>/dev/null || true
  else
    wait "$copier" || fail "the copy of the suite's output ended $? ahead of the output's end; run.txt may lack lines the suite printed"
  fi
  bash scripts/tool.sh select-tests run "$@" --list "$EVIDENCE/list.txt" \
    --ignored "$EVIDENCE/ignored.txt" --output "$EVIDENCE/run.txt" --exit "$code" \
    > "$EVIDENCE/report.json"
}

# Sets RUNNER to the variable that names Cargo's target runner for the pinned stable's host target, and BUILT to the
# checkout-relative path of the tools' binary that the launcher builds for that host. A caller runs
# `runner_variable` as a plain command: in a command substitution its `fail` would end the subshell alone, and the
# caller's ERR trap would write its own line over the reason.
runner_variable() {
  local host
  host=$(rustc "+$STABLE" -vV | sed -n 's/^host: //p')
  [ -n "$host" ] || fail "rustc +$STABLE -vV names no host target"
  BUILT=target/tools/$host/debug/kestrike-tools
  host=${host^^}
  RUNNER=CARGO_TARGET_${host//-/_}_RUNNER
}

# Sets HELD to the variable that has the peak runner start each test binary in a Landlock domain where no file under
# EVIDENCE opens for a change and no name there changes, and says so in the summary, where this host's kernel offers
# such a domain. A test process then opens no file under EVIDENCE for a change, and the standard output and error it
# starts with are no file there: they are the pipe `judge` copies into run.txt, so a test process changes no line that
# stands in that file. The checkout's other files stay the suite's to write, the scripts this lane runs after it and
# the tools' binary and sources among them. A process of the domain mounts nothing, which `unheld_case` answers for the one case that mounts. A held
# process makes no entry directly in a directory above EVIDENCE, the home directory among them where the checkout is
# below it, and the bind, SPDK connect and soak tests make their state below `~/.tmp` on first use, so the lane
# makes that directory first, private as `prepare_state_dir` makes a parent. The tools' launcher builds below `target`
# at the checkout's top, where the lane runs, so the lane makes that directory before the suite. Where the kernel
# refuses, or the probe has not answered in 30 seconds, HELD is empty, the reason goes to standard error, and the test
# binaries run as the lane's own processes do, EVIDENCE theirs to write.
suite_hold() {
  HELD=()
  if deadline 30s bash scripts/tool.sh peak-rss holds "$EVIDENCE"; then
    HELD=(PEAK_RSS_HOLD="$EVIDENCE")
    [ -z "${HOME:-}" ] || mkdir -p -m 700 "$HOME/.tmp"
    [ -e target ] || [ -L target ] || mkdir target || [ -d target ]
    summary "- each test binary of the suite starts in a Landlock domain where it opens no file under $EVIDENCE"\
" to change it, changes no name there and mounts nothing. Its standard output and error are a pipe this lane"\
" copies into run.txt, so it holds no descriptor of that file. It writes the files outside $EVIDENCE that its user"\
" may write, this lane's scripts among them"
  fi
}

# Prints one line for each regular file that stands under EVIDENCE, in the byte order of the paths: the file's
# SHA-256 and its path from EVIDENCE. `unheld.txt` at the top of EVIDENCE has no line: it is the file `unheld_case`'s
# step writes. A link is no regular file, so a file moved aside with a link left at its name has no line either.
standing() {
  (cd "$EVIDENCE" && find . -type f ! -path ./unheld.txt -print0 | LC_ALL=C sort -z | xargs -0 -r sha256sum)
}

# Runs MOUNT_CASE outside the hold, through no runner, and requires its passing line in unheld.txt, so the lane
# checks the case's body wherever this host mounts. Where the suite runs held, the suite's own run of the case
# passes without its body; where it runs unheld the suite repeats this run, and the lane makes it all the same: the
# workspace receipt requires unheld.txt of every completed lane, and `scripts/verify-receipts.py credit` reads the
# case's passing line there again, so no evidence stands for a suite that ran unheld by lacking the file. The
# command builds nothing: the lane's build steps built the workspace's test binaries, and each but the library's
# selects no case. A run that selects no case anywhere exits 0, so the lane also requires the case's passing line.
# The command starts each of those binaries outside the hold, EVIDENCE theirs to write, so it stands ahead of the
# suite: run.txt, report.json, exit.txt and peak-rss.txt do not stand yet, the suite writes them afterwards, and
# unheld.txt stands under the hold from the suite's start. Other files stand by then: pins.txt, which the receipt
# binds, the output and the peak record of each earlier step, and the listings, list.txt, ignored.txt and
# selection.json, of which the credit reads the first two. The lane takes the digest of every regular file that
# stands under EVIDENCE ahead of the command, `standing`'s lines, fails where a listing has none, and fails where
# one of those lines does not stand behind the command, with the files' names: the run changed the file, removed
# it or put something else at its name. So the run leaves each file as the step that wrote it left it. A file the
# run makes at a new name fails nothing: no later step reads one, and the suite writes its own files over what
# stands at their names. The comparison reads the lines behind the run by the name of their input and not by a
# count of lines, so a run that left no regular file to list fails every line.
unheld_case() {
  local listed changed name
  listed=$(standing)
  for name in list.txt ignored.txt selection.json; do
    [[ $'\n'"$listed"$'\n' =~ $'\n'[0-9a-f]{64}"  ./$name"$'\n' ]] \
      || fail "the listings are not in the evidence ahead of the run of $MOUNT_CASE outside the hold"
  done
  step unheld deadline 60s "${STABLE_CARGO[@]}" test --locked --workspace --lib -- --exact "$MOUNT_CASE"
  changed=$(awk 'FILENAME == ARGV[1] { behind[$0]; next }
    !($0 in behind) { sub(/^[^ ]+  \.\//, ""); printf "%s%s", sep, $0; sep = ", " }' \
    <(standing 2>&1) <(printf '%s\n' "$listed"))
  [ -z "$changed" ] \
    || fail "the run of $MOUNT_CASE outside the hold changed, removed or replaced $changed in the evidence"
  grep -qxF "test $MOUNT_CASE ... ok" "$EVIDENCE/unheld.txt" \
    || fail "the case $MOUNT_CASE did not run and pass outside the hold; see unheld.txt in the evidence"
  summary "- $MOUNT_CASE, the case that mounts, ran outside the hold, through no runner, and passed"
}

# Fails the lane when a process that ran the library's unit tests, `kestrike-<hash>`, `net_unit-<hash>` or
# `failover_unit-<hash>`, peaked above LIBRARY_PEAK_MIB of resident memory, or when the record holds no row of one
# of the three, with a
# message that names the process's largest figure, and adds each process's figure to the summary. The workspace
# receipt binds peak-rss.txt, and credit makes the same checks of the bytes it binds, as `peak_gap` of
# scripts/verify-receipts.py does under the patterns and the bound it reads here, in `UNIT_TEST_PROCESSES` and in
# `LIBRARY_PEAK_MIB`.
peak_bound() {
  local process verdict
  for process in "${UNIT_TEST_PROCESSES[@]}"; do
    verdict=$(bash scripts/tool.sh peak-rss check "$EVIDENCE/peak-rss.txt" "$process" "$LIBRARY_PEAK_MIB") || fail "$verdict"
    summary "- $verdict"
  done
}

# Reads the record each of the named build steps left through the peak runner, which holds the largest resident set
# among the step's Cargo and the processes it waited for, its compilers, and writes each step's figure to the
# lane's output, where a job's log keeps it, and to the summary. On two Cargo jobs, the workflow's count, it fails
# the lane at the first step whose figure is above
# COMPILER_PEAK_MIB or whose record holds no row. On another count the compilers hold other peaks, more on more
# jobs, so the lane states the figure beside the count and goes on. A step that found its units built compiled
# nothing, and its figure is Cargo's own.
compiler_bound() {
  local name verdict
  for name in "$@"; do
    if verdict=$(bash scripts/tool.sh peak-rss check "$EVIDENCE/$name-peak.txt" cargo "$COMPILER_PEAK_MIB" \
      "the largest process of the $name step,"); then
      :
    elif [ "${CARGO_BUILD_JOBS:-}" = 2 ]; then
      fail "$verdict"
    else
      verdict="$verdict; the bound is judged on two Cargo jobs, and this build ran on ${CARGO_BUILD_JOBS:-a count Cargo chose}"
    fi
    echo "$verdict"
    summary "- $verdict"
  done
}

workspace() {
  local built record began status=0
  # Debug assertions and overflow checks keep their dev-profile defaults. The build override gives the units
  # that build scripts and procedural macros depend on the debug level of the ordinary units. At Cargo's default
  # such a unit takes the ordinary level only where the selection also holds it as an ordinary dependency, as
  # `test --workspace` holds `unicode-ident`, and level 0 elsewhere, as in a `--test NAME` selection. The hashes
  # of `proc-macro2`, `serde_derive`, `serde` and each target that takes them follow that unit's level, so with
  # one level in every selection `build` finds the three targets of the steps ahead of it built.
  export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only
  export CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG=$CARGO_PROFILE_DEV_DEBUG
  pins
  printf '%s\n' "${PINS[@]}" > "$EVIDENCE/pins.txt"
  step fmt deadline 5m "${STABLE_CARGO[@]}" fmt --all -- --check
  step check deadline 6m "${STABLE_CARGO[@]}" check --locked --workspace
  # The tool build has a separate four-minute deadline, so the one-minute census step holds the launcher's check
  # of the built tool and the census check. The build's line in the lane's output matches `step`'s timing format.
  began=$SECONDS
  deadline 4m bash scripts/tool.sh classify-atomics --help > "$EVIDENCE/classify-atomics-build.txt" 2>&1 \
    || status=$?
  echo "classify-atomics build took $((SECONDS - began)) s of its 4m deadline"
  [ "$status" -eq 0 ] \
    || fail "the classify-atomics tool did not build; see classify-atomics-build.txt in the evidence"
  step clippy deadline 31m "${STABLE_CARGO[@]}" clippy --locked --workspace --all-targets --jobs 1 -- -D warnings
  # The launcher builds the tools' binary in this step, so a failure of that build names the step `tool` and each
  # later start of the tool finds the binary built. Exit 0 says that the tool was built, registered and started and
  # that its child `true` ended with 0. On an aarch64 host of 32 CPUs at two Cargo jobs the cold build took 51 s,
  # 52 s and 54 s, and the deadline holds twice that.
  step tool deadline 2m env PEAK_RSS_RECORD=/dev/null bash scripts/tool.sh peak-rss run true
  # `check` and `clippy` link no test binary, so the build steps are the lane's first commands that compile and
  # link the test binaries, all of them where the target directory holds none. The simulation worker, `net_unit`,
  # `failover_unit` and the library's test target each compile Kestrike's whole module tree, and two of
  # those compilers at once pass a build runner's memory, as the library's does beside the compiler of the tools
  # crate's library test target. Separate steps keep the four memory-heavy targets from compiling together, and
  # `build` then compiles the tools crate's two test targets and the remaining workspace units. `clippy` checks
  # the same four targets, two of them at once on two jobs, which passes that memory too: `clippy` uses one job
  # to keep concurrent checks within runner memory.
  # The build steps name the listing's selection, `test --workspace`, so they build the units the listings and
  # the suite run. Listings reuse those artifacts. `--lib` selects the library test target of every member, so
  # `build-library` excludes each member whose absence keeps every unit of the selection a unit of
  # `test --workspace`. `campaign-monitor` and `kestrike-reconciler` stay in it: with either excluded, units
  # the kernel library depends on take other features and another hash. `build-library` so also builds those
  # two members' library test targets. A manifest change that makes
  # an excluded member the only one to enable a feature of a dependency the kernel library shares moves the
  # step's hashes, and `build` then compiles the library's test target again. Each step's Cargo starts through
  # the peak runner, which records the step's largest process. `compiler_bound` enforces `COMPILER_PEAK_MIB`
  # when `CARGO_BUILD_JOBS` is `2`; at other job counts it reports the result.
  # A listing still compiles the workspace's doctests: rustdoc builds a crate's doctests each time it lists
  # them and keeps none, so no earlier step can leave them built. That compile is most of a listing: with the
  # workspace's 168 doctests a listing took 5.3 s and without them 0.5 s on an m8g.4xlarge aarch64 host
  # (Neoverse V2, 16 CPUs), 5.3 s again pinned to one CPU, at a peak under 0.5 GiB resident. The listing's
  # deadline holds 22 times that and is a listing's: a listing that passes it hangs. On an aarch64 host
  # (Neoverse V2, 16 CPUs) at two Cargo jobs, the workflow's count for this lane's step, from an empty target
  # directory, in a cgroup with a runner service's four-CPU quota and 12 GiB memory maximum, each listing took
  # under 8 s. On an aarch64 host of 32 CPUs at two Cargo jobs, from an empty target directory, in such a cgroup
  # with no swap, `check` took 37 s, `clippy` on its one job 451 s and the five build steps 200 s, 427 s, 200 s,
  # 639 s and 618 s. Each build step's deadline holds twice its build and at most three times it, and the
  # deadlines of `check` and `clippy` hold above four times theirs. The lane's
  # deadlines, the 60 s of the unheld case's step and the 30 s of the probe of the suite's hold among them, sum
  # to 215.5 minutes, leaving 7.5 minutes in the workflow's 223-minute step.
  # The `build` step also prints Cargo's artifact messages, which name each unit's files whether the step compiled
  # the unit or found it built. The message of the kernel crate's library built outside `cfg(test)` names its
  # `.rlib`, and the dependency file rustc wrote for that unit stands beside it under the unit's name. The lookup
  # requires `lib` in the target's `kind`, as the lookup of `verus` does, so a build whose `kestrike` artifacts
  # all lack that kind gives a count of zero and fails the lane. Lanes of other checkouts build the same unit into
  # the target directory, so the lane copies the file into the evidence at once, with the time the check compares
  # with the sources' times; a build that lands between the `build` step's end and the copy is the window that
  # remains. The suite's run gets the copy's path as `WEAKEN_BUILD_RECORD`, the suite's hold preserves the copy
  # during test execution, and the case of the tools crate that runs `weaken-orderings check` on the checkout
  # passes it as `--record`. Where the
  # `build` step fails, the 40 lines `step` prints may hold message lines, and build.txt holds the compiler's errors.
  built=(bash scripts/tool.sh peak-rss run "${STABLE_CARGO[@]}" test --locked --workspace --no-run)
  rm -f "$EVIDENCE/build-worker-peak.txt" "$EVIDENCE/build-net-peak.txt" "$EVIDENCE/build-failover-peak.txt" \
    "$EVIDENCE/build-storage-peak.txt" "$EVIDENCE/build-library-peak.txt" "$EVIDENCE/build-peak.txt"
  step build-worker deadline 8m env PEAK_RSS_RECORD="$EVIDENCE/build-worker-peak.txt" "${built[@]}" --test sim_worker
  step build-net deadline 15m env PEAK_RSS_RECORD="$EVIDENCE/build-net-peak.txt" "${built[@]}" --test net_unit
  step build-failover deadline 7m env PEAK_RSS_RECORD="$EVIDENCE/build-failover-peak.txt" "${built[@]}" --test failover_unit
  step build-storage deadline 11m env PEAK_RSS_RECORD="$EVIDENCE/build-storage-peak.txt" "${built[@]}" --test storage_unit
  step build-library deadline 22m env PEAK_RSS_RECORD="$EVIDENCE/build-library-peak.txt" "${built[@]}" --lib \
    --exclude campaign-supervisor --exclude kept-threads --exclude kestrike-aws --exclude kestrike-tools \
    --exclude sim-host --exclude source-anchors --exclude spdk-sys --exclude unit-test-attribute
  step build deadline 28m env PEAK_RSS_RECORD="$EVIDENCE/build-peak.txt" "${built[@]}" --message-format=json-render-diagnostics
  compiler_bound build-worker build-net build-failover build-storage build-library build
  record=$(python3 -c 'import json, sys
from pathlib import Path
found = []
for line in open(sys.argv[1], encoding="utf-8", errors="replace"):
    try:
        message = json.loads(line) if line.startswith("{") else {}
    except ValueError:
        continue
    target = message.get("target") or {}
    if message.get("reason") == "compiler-artifact" and target.get("name") == "kestrike" \
            and "lib" in target.get("kind", []) and not message["profile"]["test"]:
        found += [name for name in message["filenames"] if name.endswith(".rlib")]
if len(found) != 1:
    print(f"the build reported {len(found)} kestrike library artifacts")
    sys.exit(1)
path = Path(found[0])
print(path.with_name(path.name[len("lib"):-len(".rlib")] + ".d"))' "$EVIDENCE/build.txt") \
    || fail "the build step names no build record for the suite: $record; see build.txt in the evidence"
  cp -p --remove-destination "$record" "$EVIDENCE/build-record.d" \
    || fail "the build record $record was not copied into the evidence"
  summary "- the suite's run of \`weaken-orderings check\` on the checkout is given build-record.d in the evidence, a copy that keeps the time of the build record $record"
  record=$EVIDENCE/build-record.d
  LIST=(deadline 2m "${STABLE_CARGO[@]}" test --locked --workspace)
  listings --cfg ordinary
  unheld_case
  suite_hold
  # Cargo starts each test binary of the run through the tool peak-rss, whose `run` records the binary's peak
  # resident memory in peak-rss.txt. The launcher runs rustup, `rustc -vV` and a build under Cargo's lock on each
  # call, so the runner setting names `$BUILT`, the path relative to the checkout's root where the step tool and
  # the build steps left the tools' binary, and Cargo starts that binary directly at each test binary's start.
  # Cargo splits the runner value at whitespace and then resolves a program path that holds a slash against its
  # working directory, so `$BUILT` resolves even when the checkout path contains whitespace. A case of the suite
  # that starts the launcher can build the binary again between two test binaries; Cargo runs one test binary at
  # a time, so that build ends before Cargo starts the next one.
  runner_variable
  RUN=(env "$RUNNER=$BUILT . peak-rss run" PEAK_RSS_RECORD="$EVIDENCE/peak-rss.txt" WEAKEN_BUILD_RECORD="$record" "${HELD[@]}"
    "${STABLE_CARGO[@]}" test --locked --workspace --no-fail-fast)
  rm -f "$EVIDENCE/peak-rss.txt"
  judge 60m --cfg ordinary
  # The census check runs after judge writes the suite's evidence, so a census break fails the lane
  # with the Rust evidence in place.
  step census deadline 1m bash scripts/tool.sh classify-atomics check
  peak_bound
  # The worker's protocol contract case links the supervisor's parser only under its own cfg, built in a
  # target directory of its own so the flag leaves the cache the later lanes reuse unchanged. That directory
  # holds nothing the lane's `build` step built, so where it is empty this step compiles the worker's
  # dependencies, the library and the worker, whose source is the crate's module tree under `cfg(test)`. From
  # an empty directory at two Cargo jobs on an m8g.4xlarge aarch64 host (Neoverse V2, 16 CPUs) the step took
  # 275 s, 264 s of them the compile, at a peak of 5.1 GiB resident in its largest process. The step's deadline
  # holds twice that, as the build's holds twice the build. A run that selects no case exits 0, so the lane
  # also requires the case's passing line. The workspace receipt binds contract.txt, and credit requires the
  # same whole line there, as `contract_passed` of scripts/verify-receipts.py reads it.
  step contract deadline 10m env -u CARGO_ENCODED_RUSTFLAGS RUSTFLAGS="--cfg protocol_contract" \
    CARGO_TARGET_DIR="$CARGO_TARGET_DIR-contract" "${STABLE_CARGO[@]}" test --locked -p kestrike --test sim_worker \
    -- --exact "$CONTRACT_CASE"
  grep -qxF "test $CONTRACT_CASE ... ok" "$EVIDENCE/contract.txt" \
    || fail "the protocol contract case $CONTRACT_CASE did not run and pass; see contract.txt in the evidence"
}

# A test lane of the inventory's `qualified` map: its target built with the
# pinned stable under the workspace profile, its rows' tests run by exact ID,
# among the ignored cases when the lane declares them, with output uncaptured
# so credit needs those tests passed and each row's lines in run.txt, a
# library target's on one test thread. It
# reuses the workspace lane's target cache when it
# runs on the same host.
qualified() {
  local lane=$1 spec harness crate target ignored ids selector threads
  export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only
  pins
  printf '%s\n' "${PINS[@]}" > "$EVIDENCE/pins.txt"
  harness=$(bash scripts/tool.sh select-tests harness --module "$lane")
  mapfile -t spec < <(python3 -c 'import json, sys
lane = json.load(open("scripts/test-inventory.json"))["qualified"][sys.argv[1]]
print(lane["crate"], lane["target"], "--ignored" if lane["ignored"] else "", json.loads(sys.argv[2])["harness"],
      *(t for row in lane["rows"] for t in row["tests"]), sep="\n")' "$lane" "$harness")
  crate=${spec[0]} target=${spec[1]} ignored=${spec[2]} ids=("${spec[@]:4}")
  selector=(--test "$target") threads=()
  [ "$target" != "${crate//-/_}" ] || selector=(--lib)
  # libtest prints a case's start line only on one test thread, and credit
  # gives a libtest lane's case the lines between its start line and outcome.
  [ "${spec[3]}" != libtest ] || threads=(--test-threads=1)
  LIST=(deadline 15m "${STABLE_CARGO[@]}" test --locked -p "$crate" "${selector[@]}")
  listings --cfg qualified --module "$lane"
  RUN=("${STABLE_CARGO[@]}" test --locked -p "$crate" "${selector[@]}" -- ${ignored:+"$ignored"} --nocapture "${threads[@]}" --exact "${ids[@]}")
  printf 'CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only %s\n' "${RUN[*]}" \
    > "$EVIDENCE/replay.txt"
  judge 30m --cfg qualified --module "$lane"
}

# An architecture qualification lane: the host must be the lane's declared
# architecture and every processor record of /proc/cpuinfo must report every
# feature the lane's inventory entry declares, in cpuinfo's names, or the lane
# fails before it builds, leaving every row uncredited. Its rows then run as
# any qualified lane's, each witness line naming its kernel's count and
# detected predicate, decided by runtime detection or the build configuration.
isa() {
  local lane=$1 arch features missing
  read -r arch features < <(python3 -c 'import json, sys
lane = json.load(open("scripts/test-inventory.json"))["qualified"][sys.argv[1]]
print(lane["arch"], " ".join(lane["features"]))' "$lane")
  [ "$(uname -m)" = "$arch" ] || fail "$lane qualifies $arch kernels; this host is $(uname -m)"
  missing=$(awk -F': ' -v want="$features" '/^(flags|Features)[[:space:]]*:/ {
      records++; delete have; split($2, list, " "); for (i in list) have[list[i]] = 1
      for (name in have) seen[name]++ }
    END { split(want, need, " "); for (i = 1; i in need; i++) if (seen[need[i]] != records || !records) printf " %s", need[i] }' /proc/cpuinfo)
  [ -z "$missing" ] || fail "this host's CPU lacks the $lane features${missing}; every row stays uncredited"
  summary "- $lane host $(uname -m) reports every declared feature on every processor: $features"
  qualified "$lane"
}

# The crate whose library holds the Loom module: the one crate of the
# inventory whose ordinary targets include the module's declared target.
loom_crate() {
  python3 -c 'import json, sys
inventory = json.load(open("scripts/test-inventory.json"))
target = inventory["loom"].get(sys.argv[1], {}).get("target")
crates = [crate for crate, declared in inventory["ordinary"].items() if target in declared["targets"]]
if len(crates) != 1:
    sys.exit(f"Loom module {sys.argv[1]} declares target {target}, which {len(crates)} crates of the inventory hold")
print(crates[0])' "$1"
}

loom() {
  local module=$1 version crate
  toolchain_pins
  target_dir loom
  unset "${!LOOM_@}"
  env | { grep '^LOOM_' || true; } > "$EVIDENCE/loom-env.txt"
  [ ! -s "$EVIDENCE/loom-env.txt" ] || fail "LOOM_* variables survived clearing"
  crate=$(loom_crate "$module") || fail "no crate holds Loom module $module"
  version=$("${STABLE_CARGO[@]}" tree --locked -p "$crate" -i loom --target all --depth 0 \
    --prefix none | awk '{print $2; exit}')
  [ "$version" = "v$LOOM" ] || fail "loom $version, pinned $LOOM"
  export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=$LIBRARY_TEST_UNITS
  printf '%s\n' "${TOOLCHAIN_PINS[@]}" "- loom $version" \
    "- release codegen units $CARGO_PROFILE_RELEASE_CODEGEN_UNITS (CARGO_PROFILE_RELEASE_CODEGEN_UNITS)" > "$EVIDENCE/pins.txt"
  export RUSTFLAGS="--cfg loom"
  unset CARGO_ENCODED_RUSTFLAGS
  LIST=(deadline 15m "${STABLE_CARGO[@]}" test --locked -p "$crate" --lib --release "$module")
  listings --cfg loom --module "$module"
  RUN=("${STABLE_CARGO[@]}" test --locked -p "$crate" --lib --release "$module" --no-fail-fast)
  judge 60m --cfg loom --module "$module"
}

ASAN_TARGET=x86_64-unknown-linux-gnu
ASAN_RUSTFLAGS="-Zsanitizer=address -Cforce-frame-pointers=yes"
# The Cargo job count of each of the three sanitized build steps. A sanitized
# compiler of a target that holds Kestrike's whole module tree peaks
# near a runner's memory: with a four-CPU mask on an x86-64 host the process
# tree of the `build` step peaked at 13066 MiB on four jobs, above a
# runner's 12288 MiB, and at 11377 MiB on two.
# verification/asan/measurement.json records the build at this count.
ASAN_BUILD_JOBS=2
# Deadlines in minutes for each of the two sanitized build steps the
# measurement holds, `build` and `build-net`, for each sanitized listing,
# which builds nothing, and for the run; qualified-envelope
# refuses the build's or the run's below its factor times the basis
# verification/asan/measurement.json records: four times the 931 s of the
# longer build step and ten times the run's 713 s, each rounded up to whole
# minutes. These five deadlines sum to 249 minutes. The third build step,
# `build-failover`, has no constant here: the lane reads that step's
# deadline from the record, as `asan` states, four times the 312 s of a
# second run that built `failover_unit` behind the other two steps, 21
# minutes. The fourth build step, `build-storage`, runs under
# ASAN_BUILD_MINUTES. The lane's self-test holds the workflow's step to five
# minutes beyond the seven deadlines, 333 in sum, so a step that runs out of
# time ends at its own deadline.
ASAN_BUILD_MINUTES=63
ASAN_LIST_MINUTES=2
ASAN_RUN_MINUTES=119

# The address-sanitized lane: the unit tests of spdk-sys and of kestrike,
# the library's test target, `net_unit` and `failover_unit`, built
# with the pinned nightly's -Zbuild-std against the sanitized install
# SPDK_PKG_CONFIG_PATH names, judged under the asan cfg, with the qualified
# envelope the receipt binds written to qualified.json. The install's own
# -lasan selects the sanitized generated directory; an unsanitized install is
# refused before any build, and so is a host other than x86-64: the lane
# builds for ASAN_TARGET, and the sanitized install records are of x86-64
# installs.
asan() {
  local sysroot runtime llvm symbolizer version envelope archive sanitized failover
  [ "$(uname -m)" = x86_64 ] || fail "the ASan lane needs a native x86-64 host, not $(uname -m)"
  export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only
  pins
  native_identity
  [ "$NATIVE_SANITIZER" = address ] \
    || fail "the install in $SPDK_PKG_CONFIG_PATH links no -lasan; the ASan lane needs an --enable-asan install"
  # An object compiled under -fsanitize=address references __asan_init from
  # its module constructor. grep consumes the full listing so nm finishes
  # writing under pipefail.
  for archive in libspdk_nvme.a librte_eal.a; do
    nm --undefined-only "$NATIVE_LIBDIR/$archive" 2>/dev/null | grep ' U __asan_init$' > /dev/null \
      || fail "$NATIVE_LIBDIR/$archive references no __asan_init; the ASan lane needs archives compiled under -fsanitize=address"
  done
  target_dir asan
  unset CARGO_ENCODED_RUSTFLAGS
  # The sanitizer's allocator ends the process at a request above its largest size unless it may return null.
  # The library's tests hold a reservation the allocator must refuse, and under the option they get the null
  # the system allocator returns.
  export RUSTFLAGS="$ASAN_RUSTFLAGS" ASAN_OPTIONS=detect_leaks=0:allocator_may_return_null=1
  sysroot=$(rustc "+$NIGHTLY" --print sysroot)
  runtime=$sysroot/lib/rustlib/$ASAN_TARGET/lib/librustc-nightly_rt.asan.a
  [ -f "$runtime" ] || fail "the nightly supplies no address sanitizer runtime at $runtime"
  llvm=$(rustc "+$NIGHTLY" -vV | sed -n 's/^LLVM version: //p')
  [ -n "$llvm" ] || fail "the nightly reports no LLVM version"
  # The sanitizer runtime names report frames through llvm-symbolizer on
  # PATH, and the shim's overflow control requires the report to name the
  # shim frame.
  symbolizer=$(command -v llvm-symbolizer) \
    || fail "llvm-symbolizer is missing from PATH; the overflow control needs named frames; provision LLVM on the runner"
  version=$("$symbolizer" --version 2>&1) \
    || fail "llvm-symbolizer --version failed; provision LLVM on the runner"
  printf '%s\n' "${PINS[@]}" "- RUSTFLAGS=$RUSTFLAGS; ASAN_OPTIONS=$ASAN_OPTIONS" \
    "- llvm-symbolizer $symbolizer; $(printf '%s' "$version" | tr -s '[:space:]' ' ' | sed 's/ $//')" > "$EVIDENCE/pins.txt"
  # The minutes `build-failover` may take are the build's factor times the seconds the measurement records for
  # that step, `build_failover_seconds`, taken behind the two build steps ahead of it in one target directory. A
  # record without the figure gives the step none, and the lane stops here, ahead of its envelope and of any
  # build: no other step's minutes stand in for a build nobody measured.
  failover=$(bash scripts/tool.sh qualified-envelope minutes asan build-failover) \
    || fail "the sanitized build of failover_unit has no measured deadline; verification/asan/measurement.json needs build_failover_seconds"
  envelope=$(bash scripts/tool.sh qualified-envelope asan --record "$NATIVE_RECORD" --bindings "$NATIVE_OUTPUT/bindings.rs" \
    --target "$ASAN_TARGET" \
    --rustflags="$RUSTFLAGS" --sanitizer address --compilers "$NATIVE_COMPILERS" --configure "$NATIVE_CONFIGURE" \
    --archives "$NATIVE_ARCHIVES" --lineage "$NATIVE_LINEAGE" --runtime "$runtime" --rustc "$(rustc "+$NIGHTLY" --version)" --llvm "$llvm" \
    --build-minutes "$ASAN_BUILD_MINUTES" --run-minutes "$ASAN_RUN_MINUTES") \
    || fail "the qualified envelope was refused"
  printf '%s\n' "$envelope" > "$EVIDENCE/qualified.json"
  # The library's test target, `net_unit` and `failover_unit` each compile Kestrike's whole module tree,
  # and two of those compilers at once pass a runner's memory. `build` therefore builds the two library test
  # targets, `build-net` builds `net_unit` behind it and `build-failover` builds `failover_unit` behind that, and
  # the listings and the run, which name all three, compile nothing.
  # Each build step names the lane's job count, which Cargo takes ahead of the environment's CARGO_BUILD_JOBS.
  sanitized=(cargo "+$NIGHTLY" test --locked -Zbuild-std --target "$ASAN_TARGET" -p spdk-sys -p kestrike)
  step build deadline "${ASAN_BUILD_MINUTES}m" "${sanitized[@]}" --jobs "$ASAN_BUILD_JOBS" --lib --no-run
  step build-net deadline "${ASAN_BUILD_MINUTES}m" "${sanitized[@]}" --jobs "$ASAN_BUILD_JOBS" --test net_unit --no-run
  step build-failover deadline "${failover}m" "${sanitized[@]}" --jobs "$ASAN_BUILD_JOBS" --test failover_unit --no-run
  step build-storage deadline "${ASAN_BUILD_MINUTES}m" "${sanitized[@]}" --jobs "$ASAN_BUILD_JOBS" --test storage_unit --no-run
  LIST=(deadline "${ASAN_LIST_MINUTES}m" "${sanitized[@]}" --lib --test net_unit --test failover_unit --test storage_unit)
  listings --cfg asan
  RUN=("${sanitized[@]}" --lib --test net_unit --test failover_unit --test storage_unit --no-fail-fast)
  printf 'CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only SPDK_PKG_CONFIG_PATH=%s RUSTFLAGS="%s" ASAN_OPTIONS=%s %s\n' \
    "$SPDK_PKG_CONFIG_PATH" "$RUSTFLAGS" "$ASAN_OPTIONS" "${RUN[*]}" > "$EVIDENCE/replay.txt"
  judge "${ASAN_RUN_MINUTES}m" --cfg asan
}

# The ThreadSanitizer run over the library tests of the storage, index and
# client route modules, on aarch64 alone, and the planted race it must report.
# The filters select by substring; the listing check requires, per filter, a
# test whose ID starts with it.
TSAN_FILTERS=(storage:: index:: net::client::route)
TSAN_CONTROL=storage::gate::tests::negative_control_a_relaxed_take_races_the_guarded_counter
# The production gate under the control's contention workload; its passing
# line ties the control's report to the control's Relaxed take.
TSAN_POSITIVE=storage::gate::tests::contending_takers_and_waiters_never_overlap_and_see_each_other
# The executables the selection runs, each as its name and the pattern of the words between `Running` and the
# path on Cargo's status line: the library's test executable and `storage_unit`'s. The step reads each one's
# result from its own section of the run, from its status line to the next, so one executable's passed tests
# are no evidence that the other ran any.
TSAN_EXECUTABLES=(
  'kestrike unittests src\/lib\.rs'
  'storage_unit src\/storage_unit\.rs'
)
TSAN_RACE="ThreadSanitizer: data race"
TSAN_FRAME=storage::gate::tests::contend
TSAN_ACCESS="^SUMMARY: $TSAN_RACE .*/storage/gate\.rs:[0-9]+:[0-9]+ "
TSAN_TARGET=aarch64-unknown-linux-gnu
TSAN_RUSTFLAGS="-Zsanitizer=thread -C target-feature=+lse"
# Deadlines in minutes for the listing, which builds, the run and the control. On an
# r8gb.4xlarge aarch64 host (Neoverse V2, 16 CPUs) at four Cargo jobs and four test
# threads, the cold build took 387 s at an 11.5 GB cgroup memory peak, and the run of
# 2548 tests took 92 s at 4.1 GB; the build deadline is 4 times the build and the run
# deadline 10 times the run, rounded up. The control took 0.41 s in each of three runs.
TSAN_BUILD_MINUTES=26
TSAN_RUN_MINUTES=16
TSAN_CONTROL_MINUTES=3

# The thread-sanitized step of the AArch64 job: the kestrike library tests
# and `storage_unit` built with the pinned nightly's -Zbuild-std under
# ThreadSanitizer, the selection run with the control skipped and no report
# allowed, then the control alone in the library's executable, which must
# report its race. The selection passes only where each executable of
# TSAN_EXECUTABLES reports a passing result of at least one test. The runtime
# writes each process's reports to log_path.PID. Any regular file matching
# report.* under tsan-run/ fails the step, and one report.PID under
# tsan-control/ must hold both TSAN_FRAME and a TSAN_ACCESS line. The step
# clears both report directories and its record files before testing and
# appends to the step summary.
tsan() {
  local symbolizer version filter listed passed exe code found reports report run_reports control_reports
  local executable result results=()
  run_reports=$EVIDENCE/tsan-run control_reports=$EVIDENCE/tsan-control
  rm -rf -- "$run_reports" "$control_reports"
  rm -f -- "$EVIDENCE"/{pins,pkg-config,replay,build,list,run,exit,control,controls,failure}.txt
  summary "- this step credits no obligation record; a clean run judges only the schedules that ran and is no evidence about reordering on a weakly ordered CPU"
  # The runtime splits TSAN_OPTIONS at whitespace, commas and colons and expands % patterns in log_path.
  case $EVIDENCE in *[[:space:],:%]*) fail "the evidence path $EVIDENCE holds a character TSAN_OPTIONS cannot carry in log_path" ;; esac
  [ "$(uname -m)" = aarch64 ] || fail "the ThreadSanitizer run needs a native AArch64 host, not $(uname -m)"
  symbolizer=$(command -v llvm-symbolizer) \
    || fail "llvm-symbolizer is missing from PATH; the reports need named frames; provision LLVM on the runner"
  version=$("$symbolizer" --version 2>&1) || fail "llvm-symbolizer --version failed; provision LLVM on the runner"
  export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only
  # The step needs Cargo's `Running` line visible, uncolored and in its concise form to extract the executable
  # path; the verbose form is the test command line, which holds the skipped control's ID.
  export CARGO_TERM_COLOR=never CARGO_TERM_QUIET=false CARGO_TERM_VERBOSE=false
  unset CARGO_ENCODED_RUSTFLAGS
  # RUSTFLAGS replaces the flags of .cargo/config.toml, so the lane carries its LSE flag itself.
  export RUSTFLAGS="$TSAN_RUSTFLAGS"
  pins
  target_dir tsan
  mkdir -p "$run_reports" "$control_reports"
  export TSAN_OPTIONS="halt_on_error=0 allocator_may_return_null=1 log_path=$run_reports/report"
  local control_options="halt_on_error=1 allocator_may_return_null=1 log_path=$control_reports/report"
  printf '%s\n' "${PINS[@]}" "- RUSTFLAGS=$RUSTFLAGS; TSAN_OPTIONS=$TSAN_OPTIONS" \
    "- llvm-symbolizer $symbolizer; $(printf '%s' "$version" | tr -s '[:space:]' ' ' | sed 's/ $//')" > "$EVIDENCE/pins.txt"
  local sanitized=(cargo "+$NIGHTLY" test --locked -Zbuild-std --target "$TSAN_TARGET" -p kestrike)
  local build=("${sanitized[@]}" --lib --test storage_unit)
  local run=("${build[@]}" -- "${TSAN_FILTERS[@]}" --skip "$TSAN_CONTROL")
  { printf '%q ' env -u CARGO_ENCODED_RUSTFLAGS CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
      CARGO_TERM_COLOR=never CARGO_TERM_QUIET=false CARGO_TERM_VERBOSE=false \
      "CARGO_TARGET_DIR=$CARGO_TARGET_DIR" "SPDK_PKG_CONFIG_PATH=$SPDK_PKG_CONFIG_PATH" "RUSTFLAGS=$RUSTFLAGS" \
      "TSAN_OPTIONS=$TSAN_OPTIONS" "${run[@]}"; printf '\n'; } > "$EVIDENCE/replay.txt"
  step build deadline "${TSAN_BUILD_MINUTES}m" "${sanitized[@]}" --lib --no-run
  step list deadline "${TSAN_BUILD_MINUTES}m" "${build[@]}" -- --list
  for filter in "${TSAN_FILTERS[@]}"; do
    listed=$(grep -c -- "^${filter}.*: test$" "$EVIDENCE/list.txt" || true)
    [ "$listed" -gt 0 ] || fail "no listed test starts with the filter $filter"
    summary "- ThreadSanitizer filter $filter lists $listed tests by prefix"
  done
  grep -qxF "$TSAN_CONTROL: test" "$EVIDENCE/list.txt" \
    || fail "the build lists no $TSAN_CONTROL; it compiled without cfg(kestrike_tsan)"
  code=0
  deadline "${TSAN_RUN_MINUTES}m" "${run[@]}" > "$EVIDENCE/run.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  reports=$(find "$run_reports" -type f -name 'report.*' -printf ' %f')
  [ "$code" -ne 124 ] \
    || fail "the sanitized run reached its ${TSAN_RUN_MINUTES}-minute deadline${reports:+ after writing reports$reports}; see run.txt${reports:+ and tsan-run/}"
  [ -z "$reports" ] || fail "the sanitized run wrote reports$reports; see tsan-run/"
  [ "$code" -eq 0 ] || fail "the sanitized run exited $code; see run.txt"
  for executable in "${TSAN_EXECUTABLES[@]}"; do
    result=$(sed -n "/^ *Running ${executable#* } (/,/^ *Running /{/^test result: ok\. [1-9][0-9]* passed;/p}" "$EVIDENCE/run.txt")
    [ -n "$result" ] || fail "the sanitized run reported no passing test result of ${executable%% *}; see run.txt"
    results+=("${executable%% *} $result")
  done
  grep -qxF "test $TSAN_POSITIVE ... ok" "$EVIDENCE/run.txt" \
    || fail "the sanitized run holds no passing line for $TSAN_POSITIVE"
  ! grep -qF "$TSAN_CONTROL" "$EVIDENCE/run.txt" || fail "the sanitized run executed $TSAN_CONTROL"
  for filter in "${TSAN_FILTERS[@]}"; do
    passed=$(grep -c -- "^test ${filter}.* \.\.\. ok$" "$EVIDENCE/run.txt" || true)
    [ "$passed" -gt 0 ] || fail "the sanitized run passed no test that starts with the filter $filter"
    summary "- ThreadSanitizer filter $filter passed $passed tests"
  done
  exe=$(sed -n 's/^ *Running unittests src\/lib\.rs (\(.*\))$/\1/p' "$EVIDENCE/run.txt")
  # Two Running lines make a two-line path, which -x refuses.
  [ -n "$exe" ] && [ -x "$exe" ] || fail "the sanitized run names no one library-test executable"
  summary "- ThreadSanitizer run: $(printf '%s; ' "${results[@]}")no report."
  local control=("$exe" --exact "$TSAN_CONTROL")
  { printf '%q ' env "TSAN_OPTIONS=$control_options" "${control[@]}"; printf '\n'; } >> "$EVIDENCE/replay.txt"
  code=0
  TSAN_OPTIONS="$control_options" \
    deadline "${TSAN_CONTROL_MINUTES}m" "${control[@]}" > "$EVIDENCE/control.txt" 2>&1 || code=$?
  found=absent
  # The control requires the TSAN_ACCESS summary and TSAN_FRAME in the same report file.
  for report in "$control_reports"/report.*; do
    [ -f "$report" ] && grep -qF -- "$TSAN_FRAME" "$report" && grep -qE -- "$TSAN_ACCESS" "$report" && found=found
  done
  printf '%s\t%s\t%s\n' "$TSAN_CONTROL" "$code" "$found" > "$EVIDENCE/controls.txt"
  if [ "$code" -eq 0 ] || [ "$code" -eq 124 ] || [ "$found" != found ]; then
    [ "$code" -ne 124 ] || printf '124\n' > "$EVIDENCE/exit.txt"
    fail "the ThreadSanitizer control $TSAN_CONTROL exited $code with its report $found; it must exit nonzero inside its deadline with '$TSAN_RACE' in $TSAN_FRAME at storage/gate.rs in a report file; see control.txt and tsan-control/"
  fi
  summary "- ThreadSanitizer control $TSAN_CONTROL exited $code and reported its race in $TSAN_FRAME"
}

LITMUS_TESTS=(
  "storage::litmus_tests::a_parked_credit_keeps_its_record_flagged_against_a_scan credit"
  "storage::litmus_tests::a_pinned_reader_is_seen_by_a_pass_that_starts_past_the_bump grace"
  "storage::litmus_tests::a_departed_failure_is_seen_with_its_terminal fill"
)
LITMUS_ROUNDS=10000000
# On an r8gb.4xlarge aarch64 host (Neoverse V2, 16 CPUs) at four Cargo
# jobs, the cold library-test build took 304 s and the three loops 28 s; the
# build deadline is 4 times the build and the run deadline 10 times the run,
# rounded up.
LITMUS_BUILD_MINUTES=21
LITMUS_RUN_MINUTES=5

# The native litmus step of the AArch64 job: the kestrike library tests
# built with the pinned stable in the workspace profile, whose aarch64 flags
# come from .cargo/config.toml, then the ignored loops by exact ID on one
# test thread. Each loop prints one line; the step requires, per loop, exactly
# one line naming aarch64, the declared rounds, no forbidden outcome at
# production strength and a positive count from the weakened twin.
litmus() {
  local entry name ids=() line lines code
  summary "- this step credits no obligation record; zero forbidden outcomes is a finite sample for one build on one CPU"
  [ "$(uname -m)" = aarch64 ] || fail "the litmus loops need a native AArch64 host, not $(uname -m)"
  local profile=(CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only)
  export "${profile[@]}"
  # A set flag variable replaces the LSE flag of .cargo/config.toml.
  unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
  pins
  printf '%s\n' "${PINS[@]}" > "$EVIDENCE/pins.txt"
  for entry in "${LITMUS_TESTS[@]}"; do
    ids+=("${entry%% *}")
  done
  local build=("${STABLE_CARGO[@]}" test --locked -p kestrike --lib)
  local run=("${build[@]}" -- --ignored --nocapture --test-threads=1 --exact "${ids[@]}")
  {
    printf 'env -u RUSTFLAGS -u CARGO_ENCODED_RUSTFLAGS'
    printf ' %q' "${profile[@]}" "CARGO_TARGET_DIR=$CARGO_TARGET_DIR" \
      ${SPDK_PKG_CONFIG_PATH+"SPDK_PKG_CONFIG_PATH=$SPDK_PKG_CONFIG_PATH"} "${run[@]}"
    printf '\n'
  } > "$EVIDENCE/replay.txt"
  step build deadline "${LITMUS_BUILD_MINUTES}m" "${build[@]}" --no-run
  code=0
  deadline "${LITMUS_RUN_MINUTES}m" "${run[@]}" > "$EVIDENCE/run.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -ne 124 ] || fail "the litmus loops reached their ${LITMUS_RUN_MINUTES}-minute deadline; see run.txt"
  # Every byte of a line is part of its record, and only ASCII digits form a
  # count: in the C locale grep's `.` matches each byte of a line. Reject NUL
  # bytes because GNU grep can suppress matching lines in binary input.
  local -x LC_ALL=C
  [ "$(tr -cd '\0' < "$EVIDENCE/run.txt" | wc -c)" -eq 0 ] || fail "the litmus run wrote a NUL byte; see run.txt"
  for entry in "${LITMUS_TESTS[@]}"; do
    name=${entry##* }
    line=$(grep -o "litmus: $name .*" "$EVIDENCE/run.txt" || true)
    lines=$(printf '%s' "$line" | grep -c . || true)
    [ "$lines" -eq 1 ] || fail "the $name loop printed $lines lines; it prints one"
    [[ "$line" =~ ^litmus:\ $name\ ran\ $LITMUS_ROUNDS\ rounds\;\ aarch64\ forbidden=0\ control=[1-9][0-9]*$ ]] \
      || fail "the $name loop did not report aarch64, $LITMUS_ROUNDS rounds, forbidden=0 and a positive control: $line"
    summary "- $line"
  done
  [ "$code" -eq 0 ] || fail "the litmus loops exited $code; see run.txt"
}

# Deadlines in minutes for the guest's ready handshake and for its run;
# qualified-envelope rounds up after adding the run's unscaled namespace deadlines and drains to the scaled
# basis verification/qemu/measurement.json records under the runner quota.
QEMU_HANDSHAKE_MINUTES=5
QEMU_RUN_MINUTES=15
# The guest inputs the platform owner provisions, one
# `KESTRIKE_GUEST_NAME=value` line each in the file
# KESTRIKE_GUEST_INPUTS names, and the ones every run needs.
GUEST_INPUTS=(QEMU KERNEL INITRD ARTIFACT ACCEL MEMORY_MIB CPUS BACKING_MIB)
GUEST_REQUIRED=(QEMU KERNEL INITRD ARTIFACT)
# Where the guest's init finds the test executable the lane appends to its initrd.
GUEST_EXECUTABLE=usr/lib/kestrike/kestrike-tests

# Reads the guest inputs file into GUEST_<NAME> variables, refusing any other
# line, a repeated name and a carriage return.
guest_inputs() {
  local line name value ref seen=" "
  GUEST_ACCEL=kvm GUEST_MEMORY_MIB=2048 GUEST_CPUS=2 GUEST_BACKING_MIB=64
  GUEST_QEMU= GUEST_KERNEL= GUEST_INITRD= GUEST_ARTIFACT=
  [ -n "${KESTRIKE_GUEST_INPUTS:-}" ] \
    || fail "KESTRIKE_GUEST_INPUTS is unset; the platform owner provisions the guest inputs file"
  [ -f "$KESTRIKE_GUEST_INPUTS" ] \
    || fail "the guest inputs file $KESTRIKE_GUEST_INPUTS is missing; the platform owner provisions it"
  while IFS= read -r line || [ -n "$line" ]; do
    [[ $line != *$'\r'* ]] || fail "the guest inputs file holds a carriage return; write it with Unix line ends"
    [[ $line =~ ^[[:space:]]*(#.*)?$ ]] && continue
    [[ $line =~ ^KESTRIKE_GUEST_([A-Z_]+)=(.*)$ ]] \
      || fail "the guest inputs file holds a line outside KESTRIKE_GUEST_NAME=value: $line"
    name=${BASH_REMATCH[1]} value=${BASH_REMATCH[2]}
    [[ " ${GUEST_INPUTS[*]} " == *" $name "* ]] || fail "the guest inputs file names an unknown input $name"
    [[ $seen != *" $name "* ]] || fail "the guest inputs file sets KESTRIKE_GUEST_$name twice"
    seen+="$name "
    printf -v "GUEST_$name" '%s' "$value"
  done < "$KESTRIKE_GUEST_INPUTS"
  for name in "${GUEST_REQUIRED[@]}"; do
    ref=GUEST_$name
    [ -n "${!ref}" ] || fail "the guest inputs file sets no KESTRIKE_GUEST_$name"
  done
}

# The guest lane: the ignored guest binder case run by exact ID inside the
# disposable QEMU guest the tool guest-binder (scripts/tool.sh) starts from the provisioned
# inputs. The lane builds the kestrike library tests at this revision
# against the portable install the artifact reference names (its install
# record and archives must be the ones the reference names), with its
# rustflags, appends that executable to the provisioned initrd as a newc
# archive at GUEST_EXECUTABLE, and the guest runs it; the envelope binds the
# executable's and the combined initrd's digests, and the verifier requires
# the guest record's initrd digest to equal the combined one. The host lists
# the same build, so the guest's filtered-out count matches its census; the
# console is the run output the qemu cfg judges, and the harness's
# guest.json joins the receipt.
qemu() {
  local code=0 record install executable overlay initrd envelope size
  export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only
  guest_inputs
  [ -f "$GUEST_ARTIFACT" ] || fail "the artifact reference $GUEST_ARTIFACT is missing; the hardware build publishes it"
  install=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["install"])' "$GUEST_ARTIFACT") \
    || fail "the artifact reference $GUEST_ARTIFACT names no install"
  export SPDK_PKG_CONFIG_PATH=$install/lib/pkgconfig
  pins
  native_identity
  [ "$(basename "$NATIVE_RECORD")" = "$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["generated"])' "$GUEST_ARTIFACT")" ] \
    || fail "the artifact's install selects $NATIVE_RECORD, not the install record its reference names"
  [ "$NATIVE_ARCHIVES" = "$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["archives"])' "$GUEST_ARTIFACT")" ] \
    || fail "the artifact's install holds archives $NATIVE_ARCHIVES, not the archives its reference names"
  target_dir qemu
  unset CARGO_ENCODED_RUSTFLAGS
  RUSTFLAGS=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["rustflags"])' "$GUEST_ARTIFACT")
  export RUSTFLAGS
  printf '%s\n' "${PINS[@]}" "- RUSTFLAGS=$RUSTFLAGS" \
    "- guest inputs $KESTRIKE_GUEST_INPUTS; accel $GUEST_ACCEL; memory $GUEST_MEMORY_MIB MiB; cpus $GUEST_CPUS; backing $GUEST_BACKING_MIB MiB" \
    > "$EVIDENCE/pins.txt"
  LIST=(deadline 15m "${STABLE_CARGO[@]}" test --locked -p kestrike --lib)
  listings --cfg qemu
  step build deadline 15m "${STABLE_CARGO[@]}" test --locked -p kestrike --lib --no-run --message-format=json-render-diagnostics
  executable=$(python3 -c '
import json, sys
messages = [json.loads(line) for line in open(sys.argv[1]) if line.startswith("{")]
found = {m["executable"] for m in messages if m.get("reason") == "compiler-artifact" and m.get("executable")
         and m["target"]["name"] == "kestrike" and m["profile"]["test"]}
print(found.pop() if len(found) == 1 else "")' "$EVIDENCE/build.txt")
  [ -n "$executable" ] || fail "the build named no unique kestrike library test executable; see build.txt"
  # The kernel unpacks concatenated archives in order, so the appended executable lands in the guest's root. After
  # a compressed member, the kernel skips NUL padding and requires the next newc header to start at a 4-byte-aligned
  # offset, so NULs pad the base to that boundary.
  overlay=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/guest-overlay.XXXXXX")
  mkdir -p "$overlay/$(dirname "$GUEST_EXECUTABLE")"
  install -m 0755 "$executable" "$overlay/$GUEST_EXECUTABLE"
  initrd=$EVIDENCE/guest-initrd.img
  size=$(stat -c %s "$GUEST_INITRD")
  { cat "$GUEST_INITRD"; head -c $(((4 - size % 4) % 4)) /dev/zero
    (cd "$overlay" && find usr | LC_ALL=C sort | cpio --quiet -o -H newc --reproducible -R 0:0); } > "$initrd" \
    || fail "appending the test executable to the guest initrd failed"
  rm -rf "$overlay"
  envelope=$(bash scripts/tool.sh qualified-envelope qemu --artifact "$GUEST_ARTIFACT" --compilers "$NATIVE_COMPILERS" \
    --configure "$NATIVE_CONFIGURE" --lineage "$NATIVE_LINEAGE" --host-kernel "$(uname -r)" --host-machine "$(uname -m)" --runner "${RUNNER_NAME:-local}" \
    --cpus "$GUEST_CPUS" --memory-mib "$GUEST_MEMORY_MIB" --backing-mib "$GUEST_BACKING_MIB" \
    --accel "$GUEST_ACCEL" --inputs "$KESTRIKE_GUEST_INPUTS" --executable "$executable" --initrd "$initrd" \
    --handshake-minutes "$QEMU_HANDSHAKE_MINUTES" --run-minutes "$QEMU_RUN_MINUTES" 2> "$EVIDENCE/envelope.txt") \
    || fail "the qualified envelope was refused: $(cat "$EVIDENCE/envelope.txt")"
  printf '%s\n' "$envelope" > "$EVIDENCE/qualified.json"
  [[ $GUEST_QEMU == */* ]] || GUEST_QEMU=$(command -v -- "$GUEST_QEMU") \
    || fail "the guest input KESTRIKE_GUEST_QEMU names no program on PATH"
  RUN=(bash scripts/tool.sh guest-binder --qemu "$GUEST_QEMU" --kernel "$GUEST_KERNEL" --initrd "$initrd"
    --artifacts "$EVIDENCE/guest" --accel "$GUEST_ACCEL" --memory-mib "$GUEST_MEMORY_MIB" --cpus "$GUEST_CPUS"
    --backing-mib "$GUEST_BACKING_MIB" --handshake-seconds $((QEMU_HANDSHAKE_MINUTES * 60))
    --deadline-seconds $((QEMU_RUN_MINUTES * 60)))
  { printf 'KESTRIKE_GUEST_INPUTS=%q ' "$KESTRIKE_GUEST_INPUTS"; printf '%q ' "${RUN[@]}"; printf '\n'; } > "$EVIDENCE/replay.txt"
  # The harness bounds its own run, so the wrapper allows it one more minute; a refused input leaves the
  # artifacts directory empty, with the harness's reason in guest.txt.
  rm -rf "$EVIDENCE/guest"
  mkdir -p "$EVIDENCE/guest"
  deadline "$((QEMU_RUN_MINUTES + 1))m" "${RUN[@]}" > "$EVIDENCE/guest.txt" 2>&1 || code=$?
  [ "$code" -ne 127 ] || fail "the guest-binder tool did not build for the guest run; see guest.txt"
  # The harness exits 5 for an interruption and 6 for its run deadline; both are the lane's timeout.
  [ "$code" -ne 5 ] && [ "$code" -ne 6 ] || code=124
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  record=$(find "$EVIDENCE/guest" -name guest.json | head -n 1; true)
  [ -z "$record" ] || cp "$record" "$EVIDENCE/guest.json"
  # The console is the case's libtest output under the header cargo prints for the executable the guest ran.
  {
    printf '     Running unittests src/lib.rs (%s)\n' "$executable"
    [ -z "$record" ] || [ ! -f "$(dirname "$record")/console.log" ] || cat "$(dirname "$record")/console.log"
  } > "$EVIDENCE/run.txt"
  bash scripts/tool.sh select-tests run --cfg qemu --list "$EVIDENCE/list.txt" --ignored "$EVIDENCE/ignored.txt" \
    --output "$EVIDENCE/run.txt" --exit "$code" > "$EVIDENCE/report.json"
}

# Default detectors and Stacked Borrows; the permissive-provenance flag only
# silences the integer-to-pointer warning, whose text would split libtest's
# outcome lines.
PROVENANCE_FLAG="-Zmiri-permissive-provenance"
CORPUS_FLAGS="-Zmiri-seed=0 $PROVENANCE_FLAG"

# Prepares the interpreter for one Miri lane with MIRIFLAGS=$1. A runner's
# ambient compiler or interpreter settings would change what is interpreted
# without failing the run, so only the lane's own survive. The sysroot is
# rebuilt per run, so no earlier job's copy is interpreted. Runs `miri setup`
# and writes miri-env.txt and pins.txt.
interpreter() {
  local version scoped
  toolchain_pins
  target_dir miri
  # Cargo reads rustflags from CARGO_ENCODED_RUSTFLAGS before any config file,
  # so its empty value also overrides config-file rustflags. A fresh
  # MIRI_SYSROOT directory isolates each run's sysroot.
  unset "${!MIRI@}" "${!CARGO_PROFILE_@}" "${!CARGO_BUILD_@}" RUSTFLAGS \
    RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER
  mapfile -t scoped < <(compgen -v | grep -E '^CARGO_TARGET_[A-Z0-9_]+_RUSTFLAGS$' || true)
  [ "${#scoped[@]}" -eq 0 ] || unset "${scoped[@]}"
  export CARGO_ENCODED_RUSTFLAGS=
  export MIRIFLAGS=$1
  MIRI_SYSROOT=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/miri-sysroot.XXXXXX")
  export MIRI_SYSROOT
  env | { grep -E '^(MIRI|RUSTFLAGS=|CARGO_ENCODED_RUSTFLAGS=|CARGO_BUILD_|CARGO_PROFILE_|CARGO_TARGET_[A-Z0-9_]+_RUSTFLAGS=|RUSTC_(WORKSPACE_)?WRAPPER=)' || true; } \
    | LC_ALL=C sort > "$EVIDENCE/miri-env.txt"
  [ "$(cat "$EVIDENCE/miri-env.txt")" = "$(printf 'CARGO_ENCODED_RUSTFLAGS=\nMIRIFLAGS=%s\nMIRI_SYSROOT=%s' "$1" "$MIRI_SYSROOT")" ] \
    || fail "ambient Miri, rustc flag or profile variables survived clearing"
  step setup deadline 10m cargo "+$NIGHTLY" miri setup
  version=$(cargo "+$NIGHTLY" miri --version)
  printf '%s\n' "${TOOLCHAIN_PINS[@]}" "- $version; MIRIFLAGS=$MIRIFLAGS" \
    "- build-time native pins, checked by preflight: SPDK $SPDK_VERSION at $SPDK_COMMIT; DPDK $DPDK_VERSION at $DPDK_COMMIT" \
    > "$EVIDENCE/pins.txt"
}

# Prints one line per entry of the inventory's $1 list at key $2.
declared() {
  python3 -c 'import json, sys; print("\n".join(json.load(open("scripts/test-inventory.json"))[sys.argv[1]][sys.argv[2]]))' "$1" "$2"
}

miri() {
  local ids
  interpreter "$CORPUS_FLAGS"
  mapfile -t ids < <(declared miri tests)
  RUN=(cargo "+$NIGHTLY" miri test --locked -p kestrike --lib -- --exact "${ids[@]}" --test-threads=1)
  # The run interprets the selected IDs in one process from one seed, so only the
  # whole command replays its schedule; a per-ID command replays a failure
  # that reproduces in isolation. The empty CARGO_ENCODED_RUSTFLAGS outranks
  # RUSTFLAGS and every rustflags config source, so a replay from another
  # shell compiles with the lane's flags.
  {
    printf 'CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="%s" %s\n' "$MIRIFLAGS" "${RUN[*]}"
    for id in "${ids[@]}"; do
      printf 'CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="%s" cargo +%s miri test --locked -p kestrike --lib -- --exact %s --test-threads=1\n' \
        "$MIRIFLAGS" "$NIGHTLY" "$id"
    done
  } > "$EVIDENCE/replay.txt"
  LIST=(deadline 10m cargo "+$NIGHTLY" miri test --locked -p kestrike --lib)
  listings --cfg miri
  judge 20m --cfg miri
  miri_controls
}

# Each negative control of the inventory's `miri` entry runs on its own and
# must produce a nonzero exit and its declared diagnostic. Exit 124 is the
# deadline's stop, so a control that timed out fails whatever it printed and
# leaves 124 in exit.txt, as a stopped step does. controls.txt records each run's id, exit and whether the diagnostic
# appeared, and control-N.txt holds the log of line N's run; the receipt binds both, and credit reads each control's
# diagnostic and failed run from its own log, whose test must be the line's and whose flag the line must agree with.
miri_controls() {
  local id diagnostic code n=0 controls found
  controls=$(python3 -c 'import json; [print(c["test"], c["diagnostic"], sep="\t") for c in json.load(open("scripts/test-inventory.json"))["miri"]["controls"]]') \
    || fail "the inventory's miri controls are unreadable"
  : > "$EVIDENCE/controls.txt"
  while IFS=$'\t' read -r id diagnostic; do
    [ -n "$id" ] || continue
    n=$((n + 1))
    code=0
    deadline 3m cargo "+$NIGHTLY" miri test --locked -p kestrike --lib -- --exact "$id" --test-threads=1 \
      > "$EVIDENCE/control-$n.txt" 2>&1 || code=$?
    printf 'CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="%s" cargo +%s miri test --locked -p kestrike --lib -- --exact %s --test-threads=1\n' \
      "$MIRIFLAGS" "$NIGHTLY" "$id" >> "$EVIDENCE/replay.txt"
    found=absent
    ! grep -qF -- "$diagnostic" "$EVIDENCE/control-$n.txt" || found=found
    printf '%s\t%s\t%s\n' "$id" "$code" "$found" >> "$EVIDENCE/controls.txt"
    if [ "$code" -eq 0 ] || [ "$code" -eq 124 ] || [ "$found" != found ]; then
      [ "$code" -ne 124 ] || printf '124\n' > "$EVIDENCE/exit.txt"
      fail "the Miri control $id exited $code without the diagnostic '$diagnostic'; see control-$n.txt"
    fi
  done <<< "$controls"
  [ "$n" -gt 0 ] || fail "the inventory declares no miri control"
}

# The sweep's one rustc thread runs its seeds in order, so each seed's output
# stays one block. A refused sweep appends a one-seed replay for each seed the
# run reported failing before the lane fails.
miri_sweep() {
  local ids seeds flags seed
  seeds=$(python3 -c 'import json; print(json.load(open("scripts/test-inventory.json"))["miri_sweep"]["seeds"])')
  flags="-Zmiri-many-seeds=0..$seeds $PROVENANCE_FLAG -Zthreads=1"
  interpreter "$flags"
  mapfile -t ids < <(declared miri_sweep tests)
  RUN=(cargo "+$NIGHTLY" miri test --locked -p kestrike --lib -- --exact "${ids[@]}" --test-threads=1)
  printf 'CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="%s" %s\n' "$flags" "${RUN[*]}" > "$EVIDENCE/replay.txt"
  # A listing interprets no test, so one seed lists what every seed would.
  LIST=(deadline 10m cargo "+$NIGHTLY" miri test --locked -p kestrike --lib)
  MIRIFLAGS=$CORPUS_FLAGS
  listings --cfg miri-sweep
  MIRIFLAGS=$flags
  judge 30m --cfg miri-sweep || {
    sed -n 's/^FAILING SEED: \([0-9][0-9]*\).*/\1/p' "$EVIDENCE/run.txt" | while read -r seed; do
      printf 'CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="-Zmiri-seed=%s %s" %s\n' "$seed" "$PROVENANCE_FLAG" "${RUN[*]}"
    done >> "$EVIDENCE/replay.txt"
    fail "the sweep was refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")"
  }
}

# Runner provisioning owns the checker installation. A job must refuse a
# missing or mismatched checker without installing packages or using sudo.
# The judgment also verifies the model closure and records the binary digest.
herdtools() {
  local herd version
  herd=$(command -v herd7) \
    || fail "herd7 is missing from PATH; provision herdtools7 $HERDTOOLS7 on the runner"
  version=$("$herd" -version) \
    || fail "herd7 -version failed; provision herdtools7 $HERDTOOLS7 on the runner"
  [[ "$version" == "$HERDTOOLS7,"* ]] \
    || fail "herd7 reports '$version'; the runner requires herdtools7 $HERDTOOLS7"
}

# herd7 loads a model file from its working directory or HERDLIB before its
# library directory, so every herd7 call runs from an empty directory with
# HERDLIB unset and absolute paths.
rc11() {
  local herd test name code options argv work root=$PWD
  herdtools
  herd=$(command -v herd7) || fail "herd7 is not installed"
  unset HERDLIB
  work=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/rc11.XXXXXX")
  cd "$work"
  step identity python3 "$root/scripts/judge-rc11.py" identity --herd7 "$herd" --libdir "$(herd7 -libdir)" \
    --evidence "$EVIDENCE"
  mapfile -t options < <(python3 "$root/scripts/judge-rc11.py" options)
  mkdir -p "$EVIDENCE/graphs"
  # The judge reads herd-<test>.argv, so the record and the run share one array.
  for test in "$root"/verification/rc11/litmus/*.litmus; do
    name=$(basename "$test" .litmus)
    argv=("$herd" "${options[@]}" -show prop -o "$EVIDENCE/graphs" "$test")
    printf '%s\n' "${argv[@]}" > "$EVIDENCE/herd-$name.argv"
    code=0
    deadline 1m "${argv[@]}" > "$EVIDENCE/herd-$name.txt" 2>&1 || code=$?
    printf '%s\n' "$code" > "$EVIDENCE/herd-$name.exit"
  done
  cd "$root"
  lock_check
  code=0
  python3 scripts/judge-rc11.py judge --evidence "$EVIDENCE" > /dev/null || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the RC11 judgment refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")"
}

kani_toolchain() {
  local root="$HOME/.cache/kestrike-kani/$KANI"
  # `cargo kani setup` extracts the bundle before installing the toolchain
  # `rust-toolchain-version` names and linking it at `toolchain`.
  if [ -x "$root/bin/cargo-kani" ] && [ -f "$root/home/complete" ] && [ -x "$root/home/kani-$KANI/toolchain/bin/cargo" ]; then
    return
  fi
  rm -rf "$root/home"
  "${STABLE_CARGO[@]}" install --locked --root "$root" kani-verifier --version "$KANI"
  KANI_HOME="$root/home" "$root/bin/cargo-kani" setup
  touch "$root/home/complete"
}

# Prints the seconds of a positive deadline written as N, Ns, Nm or Nh, N in base 10 of at most 6 digits.
seconds_of() {
  local seconds
  [[ $1 =~ ^([0-9]{1,6})([smh]?)$ ]] || return 1
  seconds=$((10#${BASH_REMATCH[1]}))
  case ${BASH_REMATCH[2]} in
    h) seconds=$((seconds * 3600)) ;;
    m) seconds=$((seconds * 60)) ;;
  esac
  [ "$seconds" -gt 0 ] || return 1
  echo "$seconds"
}

# Clears the ambient compiler configuration, sets its caller's `root` and `jobs`, the latter from the default worker
# count in its argument, provisions Kani and exports the environment of a Kani run.
kani_setup() {
  local survived
  root="$HOME/.cache/kestrike-kani/$KANI"
  # Cargo replaces or wraps rustc, retargets and reflags a build from these
  # variables and from every config file it discovers under CARGO_HOME and the
  # ancestors of its working directory. Configuration discovered from
  # `crates/kestrike` includes configuration inherited from the repository
  # root, where the run starts. The `cargo install` that builds `cargo-kani`
  # reads the same variables, so they are cleared ahead of provisioning.
  # Cargo also reads target-scoped overrides (`CARGO_TARGET_<TRIPLE>_RUSTFLAGS`,
  # `_LINKER`, `_RUNNER`) and subcommand aliases (`CARGO_ALIAS_KANI`) from the
  # environment.
  unset RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_RUSTC CARGO_BUILD_RUSTC_WRAPPER \
    CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_TARGET RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS \
    RUSTUP_TOOLCHAIN "${!CARGO_TARGET_@}" "${!CARGO_PROFILE_@}" "${!CARGO_ALIAS_@}"
  survived=$(env | { grep -E '^(RUSTC(_WORKSPACE_WRAPPER|_WRAPPER)?=|RUSTFLAGS=|CARGO_ENCODED_RUSTFLAGS=|CARGO_BUILD_(RUSTC|RUSTFLAGS|TARGET)|CARGO_TARGET_|CARGO_PROFILE_|CARGO_ALIAS_)' || true; } \
    | cut -d= -f1 | sort | tr '\n' ' ')
  [ -z "$survived" ] || fail "ambient compiler, flag, target or profile overrides survived clearing: $survived"
  # The runner's per-job bound is CARGO_BUILD_JOBS. The run defaults to the
  # caller's worker count, two for the pr profile and a comparison and four
  # for the scheduled profile, or to the bound where it is lower; KANI_JOBS
  # sets another count within the bound.
  # kani-driver holds each harness's parsed CBMC output, about half of the
  # run's memory, and holds more of it at once with every worker: under the
  # heavy runner's four-CPU quota and 12 GiB memory maximum the pr profile at
  # four workers is killed for memory with the allocator's default arenas.
  jobs="${KANI_JOBS:-$1}"
  [ -n "${KANI_JOBS:-}" ] || [ -z "${CARGO_BUILD_JOBS:-}" ] || [ "$jobs" -le "$CARGO_BUILD_JOBS" ] || jobs=$CARGO_BUILD_JOBS
  [ "$jobs" -ge 2 ] || fail "the Kani run would use -j $jobs; the Kani judge credits only a run of 2 or more workers"
  [ -z "${CARGO_BUILD_JOBS:-}" ] || [ "$jobs" -le "$CARGO_BUILD_JOBS" ] \
    || fail "KANI_JOBS=$jobs exceeds the per-job worker bound CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS"
  step provision deadline 40m bash scripts/rust-lane.sh kani-toolchain
  export KANI_HOME="$root/home" PATH="$root/bin:$PATH" KANI_TARGET="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/kani-target"
  # Two malloc arenas keep kani-driver's resident set about 1 GiB lower at
  # three workers.
  export MALLOC_ARENA_MAX=2
}

kani() {
  local profile=$1 root batches names name code argv jobs cbmc total
  local index count stem remaining begun left listed=1 opened started
  # A run first removes every batch file of either form, the run record and the judgment, credit and failure of an
  # earlier run, so nothing of an earlier run with other batches stays beside this one.
  rm -f "$EVIDENCE"/kani.{argv,txt,exit} "$EVIDENCE"/kani-*.{argv,txt,exit} "$EVIDENCE"/kani-run.json{,.tmp} \
    "$EVIDENCE/kani-list.json" "$EVIDENCE/report.json" "$EVIDENCE/receipt.json" "$EVIDENCE/credit.json" \
    "$EVIDENCE/exit.txt" "$EVIDENCE/failure.txt" "$EVIDENCE/cargo-config.json" "$EVIDENCE/Cargo.lock"
  # One line a batch, its harnesses separated by spaces: the profile's sorted harnesses cut in order by the
  # declared weights within the profile's `batch_budget`. The judge refuses a profile the declaration lacks, which
  # fails the lane before Kani is provisioned.
  judged batches bash scripts/tool.sh judge-kani batches --profile "$profile"
  [ -n "${batches[0]:-}" ] || fail "the $profile profile names no Kani harness"
  # The scheduled profile runs at four workers, the CPUs of a runner
  # service's quota: a worker is one single-threaded CBMC process. The
  # declaration gives each proof it weighs a batch of its own, where a second
  # worker has no harness to take, so the count acts on the batches of several
  # harnesses alone, and those hold the proofs of weight 1, whose processes
  # together stay far under the service's memory-high threshold at four: on
  # an aarch64 host under a runner service's limits the sixteen such batches
  # peaked at 3.25 GiB at the most, one reading a batch. docs/agents/ci.md
  # holds the figures; none is from the x86-64 runner.
  if [ "$profile" = pr ]; then kani_setup 2; else kani_setup 4; fi
  # Measured with the declaration's CBMC arguments on an aarch64 host. The pr
  # profile's 42 harnesses at this lane's two workers and two arenas: 779
  # CPU-seconds and 527 seconds with the build with no memory bound; 488 to
  # 501 seconds and a peak of 8.7 to 9.9 GiB over four runs under the heavy
  # runner's four-CPU quota, 11 GiB memory-high threshold and 12 GiB maximum.
  # In the two batches the declaration cut then, under those limits: 539 to
  # 553 seconds and a peak of 7.8 to 9.4 GiB over three runs.
  # With the pending-count control's 43 harnesses in two batches under those
  # limits, three runs alone: 530 seconds and a peak of 7.2 GiB in each of two
  # with the build cached, 610 seconds and 9.9 GiB in one that built the crate.
  # With the four standby-credit harnesses at weight 14, the profile's 45
  # harnesses in four batches under those limits, three runs alone on a
  # 32-vCPU Graviton4 share: 829 and 833 seconds and a peak of 7.1 GiB in
  # two with the build cached, 931 seconds and 8.6 GiB in one that built
  # the crate.
  # The scheduled profile's 222 harnesses at three workers under the quota
  # with a 40 GiB maximum: 32,267 CPU-seconds, 184 minutes with the build and
  # a peak of 14.6 GiB. In the 35 weighted batches the declaration cut on
  # 2026-11-24, at three workers under the runner's limits, alone on a
  # 16-vCPU Graviton4 share, the scheduled profile took 280 minutes with the
  # build and 32,736 CPU-seconds and peaked at 10.51 GiB with no memory-high
  # event. The scheduled total rests on no figure of that host: it holds
  # twice KANI_MEASURED_SECONDS, the measure of the runner class the schedule
  # uses. A scheduled run that reaches the total is judged a timeout and
  # credits no record.
  if [ "$profile" = pr ]; then
    export KANI_TOTAL="${KANI_TOTAL:-30m}"
  else
    export KANI_TOTAL="${KANI_TOTAL:-$((2 * KANI_MEASURED_SECONDS))s}"
  fi
  total=$(seconds_of "$KANI_TOTAL") || fail "KANI_TOTAL=$KANI_TOTAL is no positive deadline of N, Ns, Nm or Nh"
  step identity bash scripts/tool.sh judge-kani identity --kani-home "$KANI_HOME" --cargo-kani "$root/bin/cargo-kani" \
    --evidence "$EVIDENCE"
  (cd crates/kestrike && cargo "+$NIGHTLY" -Zunstable-options config get --format json) > "$EVIDENCE/cargo-config.json"
  # `cargo kani list` builds the package under Kani and writes kani-list.json in its directory. The lane removes that
  # file first, so the listing it judges is the one this step wrote.
  rm -f crates/kestrike/kani-list.json
  step list deadline 20m env -C crates/kestrike CARGO_TARGET_DIR="$KANI_TARGET" cargo kani list --format json
  [ -f crates/kestrike/kani-list.json ] || fail "cargo kani list wrote no kani-list.json"
  mv crates/kestrike/kani-list.json "$EVIDENCE/kani-list.json"
  # A listing whose harnesses differ from the declaration credits no batch, so the run goes to the judgment, which
  # refuses it by name.
  bash scripts/tool.sh judge-kani inventory --evidence "$EVIDENCE" > "$EVIDENCE/inventory.txt" 2>&1 || listed=0
  # The declaration's CBMC arguments close each command: Kani passes everything
  # after --cbmc-args through, so no Kani option may follow them.
  judged cbmc bash scripts/tool.sh judge-kani arguments
  [ "${#cbmc[@]}" -gt 0 ] || fail "the Kani declaration names no CBMC arguments"
  # Each batch is one `cargo kani` process, so kani-driver releases the parsed
  # CBMC output of a batch's harnesses when the batch exits. The batches run in
  # order in one target directory, which the listing built; each recompiles
  # kestrike with its harness list, reusing the dependencies, about 20
  # seconds on an aarch64 host. They share one total on the run record's
  # monotonic clock: each gets the whole seconds that remain. A batch that fails
  # is judged with the rest, so the run goes on to the next; the total running
  # out, or an interrupt, stops it. The judge reads each batch's argv, so the
  # record and the run share one array, and reads kani-run.json, which records
  # each batch as its child exits. Behind each batch the lane writes the line a
  # step writes, under the batch's stem, with the seconds the total left it as
  # its limit, and behind the last one the line `kani-run`, the seconds since
  # the record began beside the total: the measure the total is judged by.
  count=${#batches[@]}
  [ "$listed" -eq 1 ] || count=0
  bash scripts/tool.sh judge-kani record begin --profile "$profile" --evidence "$EVIDENCE" --workers "$jobs" \
    --cap "${CARGO_BUILD_JOBS:-}" --total "$total"
  opened=$SECONDS
  for ((index = 0; index < count; index++)); do
    stem=kani
    [ "$count" -eq 1 ] || stem=kani-$((index + 1))
    judged left bash scripts/tool.sh judge-kani record remaining --evidence "$EVIDENCE"
    # The judge prints the whole seconds the total leaves and the seconds since `begin`, with three decimals. The
    # first is the batch's limit and the second its recorded start, so any other answer fails the lane here,
    # before a batch's argv is written.
    [[ "${left[0]:-}" =~ ^[0-9]+\ [0-9]+\.[0-9]+$ ]] || fail "record remaining printed no deadline: ${left[0]:-}"
    read -r remaining begun <<< "${left[0]:-}"
    if [ "$remaining" -le 0 ]; then
      bash scripts/tool.sh judge-kani record timeout --evidence "$EVIDENCE" --index $((index + 1))
      break
    fi
    read -ra names <<< "${batches[index]}"
    argv=(cargo kani -p kestrike --exact)
    for name in "${names[@]}"; do
      argv+=(--harness "$name")
    done
    argv+=(-j "$jobs" --output-format terse --target-dir "$KANI_TARGET" -Z unstable-options --cbmc-args "${cbmc[@]}")
    printf '%s\n' "${argv[@]}" > "$EVIDENCE/$stem.argv"
    code=0 started=$SECONDS
    deadline --drain "$remaining" "${argv[@]}" > "$EVIDENCE/$stem.txt" 2>&1 || code=$?
    echo "$stem took $((SECONDS - started)) s of its ${remaining}s deadline"
    printf '%s\n' "$code" > "$EVIDENCE/$stem.exit"
    bash scripts/tool.sh judge-kani record batch --evidence "$EVIDENCE" --index $((index + 1)) --start "$begun"
    if [ "$code" -eq 124 ]; then
      bash scripts/tool.sh judge-kani record timeout --evidence "$EVIDENCE" --index $((index + 1))
      break
    fi
    [ "$code" -ne 130 ] && [ "$code" -ne 143 ] || break
  done
  echo "kani-run took $((SECONDS - opened)) s of its $KANI_TOTAL deadline"
  bash scripts/tool.sh judge-kani record complete --evidence "$EVIDENCE"
  lock_check
  cp Cargo.lock "$EVIDENCE/Cargo.lock"
  code=0
  bash scripts/tool.sh judge-kani judge --profile "$profile" --kani-home "$KANI_HOME" --cargo-kani "$root/bin/cargo-kani" \
    --evidence "$EVIDENCE" > /dev/null || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the Kani judgment refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")"
}

# Runs the named harnesses once without the declaration's CBMC arguments and once under them, each with every check
# exported, records both commands and exit codes, and has the judge compare the two runs. The judge reads
# compare-without.argv and compare-with.argv, so each record and its run share one array. A harness joins the
# declaration's `compared` list after this lane passes for it.
kani_compare() {
  local root jobs cbmc arm argv code name
  [ "$#" -gt 0 ] || fail "usage: rust-lane.sh kani-compare HARNESS..."
  kani_setup 2
  export KANI_TOTAL="${KANI_TOTAL:-30m}"
  judged cbmc bash scripts/tool.sh judge-kani arguments
  [ "${#cbmc[@]}" -gt 0 ] || fail "the Kani declaration names no CBMC arguments"
  rm -f "$EVIDENCE"/compare-* "$EVIDENCE/compare.json"
  for arm in without with; do
    argv=(cargo kani -p kestrike --exact)
    for name in "$@"; do
      argv+=(--harness "$name")
    done
    argv+=(-j "$jobs" --output-format terse --target-dir "$KANI_TARGET" -Z unstable-options --export-json "$EVIDENCE/compare-$arm.json")
    [ "$arm" = without ] || argv+=(--cbmc-args "${cbmc[@]}")
    printf '%s\n' "${argv[@]}" > "$EVIDENCE/compare-$arm.argv"
    code=0
    deadline "$KANI_TOTAL" "${argv[@]}" > "$EVIDENCE/compare-$arm.txt" 2>&1 || code=$?
    printf '%s\n' "$code" > "$EVIDENCE/compare-$arm.exit"
  done
  code=0
  bash scripts/tool.sh judge-kani compare --evidence "$EVIDENCE" > "$EVIDENCE/compare.json" 2> "$EVIDENCE/compare.txt" || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the comparison refused: $(tail -n 1 "$EVIDENCE/compare.txt") $(head -c 2000 "$EVIDENCE/compare.json")"
}

# The patched checker is built once per nightly, recipe and patch set (each
# patch's name and digest, since the identity records patches by name) under
# the runner's cache, then checked against its identity before each run.
# GenMC runs `cargo clean` and `cargo build` in the package it is given and
# links every bitcode file under its target/*/deps, so each case runs in its
# own copy beside the package: kernels/ holds no build state and the manifest
# path names the case. Case arguments after the profile run only those
# cases of the profile, refuse a case outside it, and return 0 before the
# judgment, leaving the report, the receipt and credit to a full-profile
# run; each case's raw output stays in the evidence for a caller that judges
# each case itself. A case-list run removes the report, receipt, credit and
# exit record of a full-profile run from its evidence directory, since it
# replaces the case outputs that judgment read.
genmc() {
  local profile=$1 key prefix std toolchain case code options cases root=$PWD package=verification/genmc/packages argv survived listed member
  shift
  key=$({ printf '%s\n' "$NIGHTLY"; sha256sum verification/genmc/provision.sh verification/genmc/patches/*.patch; } \
    | sha256sum | cut -c1-16)
  prefix="$HOME/.cache/kestrike-genmc/$key"
  [ -f "$prefix/identity.json" ] || step provision deadline 40m bash verification/genmc/provision.sh "$prefix"
  step identity bash scripts/tool.sh judge-genmc identity --toolchain "$prefix" --evidence "$EVIDENCE"
  std=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["genmc_std"]["path"])' "$EVIDENCE/identity.json")
  toolchain=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["rustc"]["toolchain"])' "$EVIDENCE/identity.json")
  ln -sfn "$std" "$package/genmc-std"
  mapfile -t options < <(bash scripts/tool.sh judge-genmc options)
  mapfile -t cases < <(bash scripts/tool.sh judge-genmc cases --profile "$profile")
  [ "${#cases[@]}" -gt 0 ] || fail "the $profile profile names no GenMC case"
  for case in "$@"; do
    member=0
    for listed in "${cases[@]}"; do
      [ "$case" != "$listed" ] || member=1
    done
    [ "$member" -eq 1 ] || fail "$case is no GenMC case of the $profile profile"
  done
  for case in "$@"; do
    member=0
    for listed in "$@"; do
      [ "$case" != "$listed" ] || member=$((member + 1))
    done
    [ "$member" -eq 1 ] || fail "$case is named more than once"
  done
  [ "$#" -eq 0 ] || cases=("$@")
  # Cargo replaces or wraps rustc, retargets and reflags a build from these
  # variables and from every config file it discovers under CARGO_HOME and
  # the ancestors of its working directory. RUSTC names the identified
  # toolchain's compiler and the empty wrappers disable a configured one,
  # both ahead of any config file; GenMC's own `cargo build` inherits them.
  # The merged file configuration is recorded for the judge, which refuses
  # entries that shape the build.
  unset CARGO_BUILD_RUSTC CARGO_BUILD_RUSTC_WRAPPER CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_TARGET CARGO_BUILD_TARGET_DIR \
    CARGO_BUILD_BUILD_DIR RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS "${!CARGO_TARGET_@}" "${!CARGO_PROFILE_@}"
  export RUSTUP_TOOLCHAIN=$NIGHTLY RUSTC="$toolchain/bin/rustc" RUSTC_WRAPPER='' RUSTC_WORKSPACE_WRAPPER=''
  survived=$(env | { grep -E '^(RUSTC(_WORKSPACE_WRAPPER|_WRAPPER)?=|RUSTFLAGS=|CARGO_ENCODED_RUSTFLAGS=|CARGO_BUILD_(RUSTC|RUSTFLAGS|TARGET|BUILD_DIR)|CARGO_TARGET_|CARGO_PROFILE_)' || true; } \
    | { grep -vxF -e "RUSTC=$RUSTC" -e RUSTC_WRAPPER= -e RUSTC_WORKSPACE_WRAPPER= || true; } | cut -d= -f1 | sort | tr '\n' ' ')
  [ -z "$survived" ] || fail "ambient compiler, flag, target or profile overrides survived clearing: $survived"
  (cd "$package/kernels" && cargo -Zunstable-options config get --format json) > "$EVIDENCE/cargo-config.json"
  step config bash scripts/tool.sh judge-genmc config --evidence "$EVIDENCE"
  # Every case output goes, a wider profile's included, so the judge sees
  # this profile's runs alone.
  rm -f "$EVIDENCE"/genmc-*
  [ "$#" -eq 0 ] || rm -f "$EVIDENCE/report.json" "$EVIDENCE/receipt.json" "$EVIDENCE/credit.json" "$EVIDENCE/exit.txt"
  for case in "${cases[@]}"; do
    rm -rf "$package/run-$case"
    mkdir -p "$package/run-$case"
    cp -r "$package/kernels/Cargo.toml" "$package/kernels/Cargo.lock" "$package/kernels/build.rs" \
      "$package/kernels/src" "$package/kernels/ops" "$package/run-$case/"
    CASE=$case step "check-$case" deadline 5m cargo check --locked --manifest-path "$package/run-$case/Cargo.toml"
    argv=("$prefix/build/bin/genmc" "${options[@]}" "--dump-error-graph=$EVIDENCE/genmc-$case.dot"
      "$root/$package/run-$case/Cargo.toml")
    printf '%s\n' "${argv[@]}" > "$EVIDENCE/genmc-$case.argv"
    printf 'CASE=%s\nRUSTUP_TOOLCHAIN=%s\nRUSTC=%s\nRUSTC_WRAPPER=\nRUSTC_WORKSPACE_WRAPPER=\n' "$case" "$RUSTUP_TOOLCHAIN" "$RUSTC" \
      > "$EVIDENCE/genmc-$case.env"
    code=0
    CASE=$case deadline 15m "${argv[@]}" > "$EVIDENCE/genmc-$case.txt" 2>&1 || code=$?
    printf '%s\n' "$code" > "$EVIDENCE/genmc-$case.exit"
    find "$package/run-$case/target" -name '*.bc' -exec llvm-dis-22 {} -o - \; 2> /dev/null \
      | grep -oE '@llvm\.(uadd|usub)\.sat\.i64\(|@llvm\.[us](min|max)\.i64\(' | tr -d '@(' | sort -u \
      > "$EVIDENCE/genmc-$case.intrinsics" || true
  done
  [ "$#" -eq 0 ] || return 0
  lock_check
  code=0
  bash scripts/tool.sh judge-genmc judge --profile "$profile" --toolchain "$prefix" --evidence "$EVIDENCE" > /dev/null || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the GenMC judgment refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")"
}

# The cache entry appears only when the digest-checked, fully extracted staging directory is renamed into place,
# so the next run retries installation after an interrupted fetch or extraction.
verus_install() {
  local prefix=$1 url=$2 digest=$3 staging=$1.partial
  rm -rf "$prefix" "$staging"
  mkdir -p "$staging"
  step fetch deadline 10m curl -fsSL -o "$staging/verus.zip" "$url"
  [ "$(sha256sum "$staging/verus.zip" | cut -d' ' -f1)" = "$digest" ] \
    || fail "the Verus archive digest differs from the declared $digest"
  step unpack unzip -q "$staging/verus.zip" -d "$staging"
  rm "$staging/verus.zip"
  mv "$staging" "$prefix"
}

verus() {
  local url digest toolchain version prefix bin code=0 verdict=0 argv library refusal
  refusal=$(bash scripts/tool.sh judge-verus command 2>&1 > "$EVIDENCE/verus.argv") \
    || fail "the Verus command declaration was refused${refusal:+: ${refusal##*$'\n'}}"
  mapfile -t argv < "$EVIDENCE/verus.argv"
  [ -n "${argv[0]:-}" ] || fail 'the Verus command declaration has no executable'
  read -r url digest toolchain version < <(python3 -c 'import json, sys
v = json.load(open(sys.argv[1]))["verus"]
print(v["archive"]["url"], v["archive"]["sha256"], v["toolchain"], v["version"])' verification/verus/expected.json)
  prefix=$HOME/.cache/kestrike-verus/$version
  bin=$prefix/verus-x86-linux
  [ -d "$prefix" ] || verus_install "$prefix" "$url" "$digest"
  step toolchain rustup toolchain install "$toolchain" --profile minimal
  export VERUS_Z3_PATH="$bin/z3"
  if ! bash scripts/tool.sh judge-verus identity --verus "$bin/verus" --evidence "$EVIDENCE" > "$EVIDENCE/identity.txt" 2>&1; then
    verus_install "$prefix" "$url" "$digest"
    step identity bash scripts/tool.sh judge-verus identity --verus "$bin/verus" --evidence "$EVIDENCE"
  fi
  export PATH="$bin:$PATH"
  rm -rf verification/verus/target
  mkdir -p verification/verus/target/verus
  deadline 20m env -C verification/verus "${argv[@]}" > "$EVIDENCE/verus.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/verus.exit"
  cat verification/verus/target/verus/kestrike_verus.d > "$EVIDENCE/verus.d" 2>/dev/null || true
  target_dir
  step check deadline 15m "${STABLE_CARGO[@]}" check --locked -p kestrike --lib --message-format=json-render-diagnostics
  # The check's artifact message identifies its library dep-info even when the check reuses existing output and the
  # shared target directory holds other kestrike units.
  library=$(python3 -c 'import json, sys
from pathlib import Path
found = []
for line in open(sys.argv[1], encoding="utf-8", errors="replace"):
    try:
        message = json.loads(line) if line.startswith("{") else {}
    except ValueError:
        continue
    target = message.get("target") or {}
    if message.get("reason") == "compiler-artifact" and target.get("name") == "kestrike" \
            and "lib" in target.get("kind", []) and not message["profile"]["test"]:
        found += [name for name in message["filenames"] if name.endswith(".rmeta")]
if len(found) != 1:
    sys.exit(f"cargo check reported {len(found)} kestrike library artifacts")
path = Path(found[0])
print(path.with_name(path.name[len("lib"):-len(".rmeta")] + ".d"))' "$EVIDENCE/check.txt")
  cat "$library" > "$EVIDENCE/cargo.d"
  step tree "${STABLE_CARGO[@]}" tree --locked -p kestrike -e normal,build --prefix none --target all
  lock_check
  bash scripts/tool.sh judge-verus judge --evidence "$EVIDENCE" > /dev/null || verdict=$?
  printf '%s\n' "$verdict" > "$EVIDENCE/exit.txt"
  [ "$verdict" -eq 0 ] || fail "the Verus judgment refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")"
}

# The JDK and the TLA+ tools jar are fetched once per declared digest into the runner's cache; the cache entry appears
# only when the digest-checked, fully extracted staging directory is renamed into place.
tlc_install() {
  local prefix=$1 staging=$1.partial java jar
  [ -n "${GH_TOKEN:-}" ] \
    || fail "GH_TOKEN must grant read access to the TLA+ tools release asset; locally, export GH_TOKEN=\$(gh auth token)"
  read -r java jar < <(python3 -c 'import json, sys; d = json.load(open(sys.argv[1]))
print(d["java"]["url"], d["jar"]["url"])' verification/tlc/expected.json)
  rm -rf "$prefix" "$staging"
  mkdir -p "$staging/jdk"
  step fetch deadline 10m curl -fsSL -o "$staging/jdk.tar.gz" "$java"
  step fetch tlc_fetch_jar "$staging" "$jar"
  python3 -c 'import json, sys; d = json.load(open(sys.argv[1]))
print(d["java"]["sha256"], "jdk.tar.gz"); print(d["jar"]["sha256"], "tla2tools.jar")' verification/tlc/expected.json \
    | (cd "$staging" && sha256sum --check --strict --quiet) || fail "a TLC tool archive differs from its declared digest"
  step unpack tar -xzf "$staging/jdk.tar.gz" -C "$staging/jdk" --strip-components=1
  rm "$staging/jdk.tar.gz"
  mv "$staging" "$prefix"
}

# curl reads the authorization header from a mode-0600 file to keep GH_TOKEN out of its argument list.
tlc_fetch_jar() {
  local staging=$1 url=$2 auth=$1/jar.auth code=0
  (umask 077 && printf 'Authorization: Bearer %s\n' "$GH_TOKEN" > "$auth")
  deadline 5m curl -fsSL -H "@$auth" -H "Accept: application/octet-stream" -o "$staging/tla2tools.jar" "$url" \
    || code=$?
  rm -f "$auth"
  return "$code"
}

tlc_prefix() {
  python3 -c 'import json, sys; d = json.load(open(sys.argv[1]))
print(d["java"]["sha256"][:16] + "-" + d["jar"]["sha256"][:16])' verification/tlc/expected.json | sed "s|^|$HOME/.cache/kestrike-tlc/|"
}

tlc_tools() {
  local prefix
  prefix=$(tlc_prefix)
  [ -f "$prefix/tla2tools.jar" ] || tlc_install "$prefix"
}

tlc() {
  local profile=$1 prefix workers code=0 verdict=0 argv jar output began limit allowance
  prefix=$(tlc_prefix)
  step tlctools tlc_tools
  workers=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["workers"])' verification/tlc/expected.json)
  export PATH="$prefix/jdk/bin:$PATH"
  # The TLC runner prints the canonical output path
  # on its `Evidence:` line, so the judge compares them as written.
  jar=$(realpath "$prefix/tla2tools.jar") && output=$(realpath -m "$EVIDENCE/tlc") || fail "the TLC paths do not resolve"
  step identity bash scripts/tool.sh judge-tlc identity --java "$prefix/jdk/bin/java" --jar "$jar" \
    --evidence "$EVIDENCE"
  argv=(bash scripts/tool.sh tla-check --jar "$jar" --workers "$workers" --tier "$profile" --output "$output")
  printf '%s\n' "${argv[@]}" > "$EVIDENCE/tlc.argv"
  # The run's limit is what the tool check and identity left of the lane's
  # allowance, twice TLC_MEASURED_SECONDS, since the lane started, so a cold
  # tool install shortens the run and the workflow step, which holds the
  # allowance and five minutes, keeps those five for the 30-second shutdown
  # grace period and the judgment. Behind the run the lane writes the
  # line a step writes, under the name `tlc`: the run's seconds beside that
  # limit. Behind the judgment it writes the line `tlc-lane`: its seconds
  # since its start, the figure TLC_MEASURED_SECONDS is of, beside the
  # allowance.
  began=$SECONDS
  allowance=$((2 * TLC_MEASURED_SECONDS))
  limit=$((allowance - began))s
  deadline "$limit" "${argv[@]}" > "$EVIDENCE/tlc.txt" 2>&1 || code=$?
  echo "tlc took $((SECONDS - began)) s of its $limit deadline"
  printf '%s\n' "$code" > "$EVIDENCE/tlc.exit"
  cp "$EVIDENCE/tlc/results.json" "$EVIDENCE/results.json" 2>/dev/null || true
  lock_check
  bash scripts/tool.sh judge-tlc judge --profile "$profile" --evidence "$EVIDENCE" > /dev/null || verdict=$?
  echo "tlc-lane took $SECONDS s of its ${allowance}s allowance"
  printf '%s\n' "$verdict" > "$EVIDENCE/exit.txt"
  [ "$verdict" -eq 0 ] || fail "the TLC judgment refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")"
}

# The JDK, Node.js, Apalache and Quint archives are fetched once per declared digest into the runner's cache, and the cache
# entry appears only when every digest-checked archive is installed and the staging directory is renamed into place.
# `verification/quint/package-lock.json` pins each dependency's version and integrity, so `npm ci` installs the same tree
# after later registry releases, and the staged Node.js and `node_modules` trees must match their declared digests before
# the entry is published.
quint_install() {
  local prefix=$1 staging=$1.partial apalache name sha url
  apalache=$(quint_apalache)
  rm -rf "$prefix" "$staging"
  mkdir -p "$staging/jdk" "$staging/node" "$staging/home/$apalache" "$staging/npm"
  while read -r name sha url; do
    step fetch deadline 10m curl -fsSL -o "$staging/$name" "$url"
    printf '%s  %s\n' "$sha" "$name" >> "$staging/archives.sha256"
  done < <(python3 -c 'import json, sys; d = json.load(open(sys.argv[1]))
for tool, name in (("java", "jdk.tar.gz"), ("node", "node.tar.xz"), ("apalache", "apalache.tgz"), ("quint", "quint.tgz")):
    print(name, d[tool]["sha256"], d[tool]["url"])' verification/quint/expected.json)
  (cd "$staging" && sha256sum --check --strict --quiet archives.sha256) || fail "a Quint tool archive differs from its declared digest"
  step unpack tar -xzf "$staging/jdk.tar.gz" -C "$staging/jdk" --strip-components=1
  step unpack tar -xJf "$staging/node.tar.xz" -C "$staging/node" --strip-components=1
  step unpack tar -xzf "$staging/apalache.tgz" -C "$staging/home/$apalache"
  # The lockfile resolves Quint as `file:quint.tgz` beside it.
  cp verification/quint/package.json verification/quint/package-lock.json "$staging/npm/"
  mv "$staging/quint.tgz" "$staging/npm/quint.tgz"
  step npm deadline 10m "$staging/node/bin/node" "$staging/node/bin/npm" ci --prefix "$staging/npm" \
    --no-audit --no-fund --ignore-scripts
  # The declared digest covers the installed packages alone, without npm's hidden lockfile.
  rm "$staging/npm/node_modules/.package-lock.json" "$staging/npm/quint.tgz"
  rm "$staging/jdk.tar.gz" "$staging/node.tar.xz" "$staging/apalache.tgz" "$staging/archives.sha256"
  step trees bash scripts/tool.sh judge-quint trees --node "$staging/node" --modules "$staging/npm/node_modules"
  mv "$staging" "$prefix"
}

# Quint looks for Apalache under `QUINT_HOME/apalache-dist-VERSION`.
quint_apalache() {
  python3 -c 'import json, sys; print("apalache-dist-" + json.load(open(sys.argv[1]))["apalache"]["version"])' \
    verification/quint/expected.json
}

# The prefix names every archive digest and the declared `node_modules` digest, so a changed archive or Quint tree pin
# installs afresh.
quint_prefix() {
  python3 -c 'import json, sys; d = json.load(open(sys.argv[1]))
print("-".join([d[tool]["sha256"][:12] for tool in ("java", "node", "apalache", "quint")] + [d["quint"]["install"][:12]]))' \
    verification/quint/expected.json | sed "s|^|$HOME/.cache/kestrike-quint/|"
}

quint_tools() {
  local prefix
  prefix=$(quint_prefix)
  [ -x "$prefix/npm/node_modules/.bin/quint" ] || quint_install "$prefix"
}

# Judges the Quint evidence under EVIDENCE, a single run's or a join's, and records the verdict's code.
quint_judge() {
  local verdict=0
  bash scripts/tool.sh judge-quint judge --evidence "$EVIDENCE" > /dev/null || verdict=$?
  printf '%s\n' "$verdict" > "$EVIDENCE/exit.txt"
  [ "$verdict" -eq 0 ] || fail "the Quint judgment refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")"
}

# `quint` runs model cases with pinned tools; `judge-quint` evaluates the evidence. Given a shard index, `quint` runs
# that shard's cases under the run the environment names, GitHub's run and attempt or a host run's name, and
# leaves the judgment to the join. With `join` it runs no case: EVIDENCE/shards holds a copy of each shard's
# evidence directory under the name that shard's lane printed, and the judge rejudges both as the run the
# environment names and writes the lane's receipt.
quint() {
  local prefix workers code=0 shard=$1 names name changed hidden resolved tracked above nested refusal= held summary made
  local -a argv identity=() artifact=() built own=(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE -u GIT_COMMON_DIR)
  local -a records=(results.json quint.exit quint.argv report.json receipt.json credit.json exit.txt failure.txt)
  export GIT_NO_REPLACE_OBJECTS=1
  if [ "$shard" = join ]; then
    # The judge's writer and `verify-receipts.py credit` refuse an evidence directory that is a link. The judge then
    # writes no report, where the lane reads a refusal's reason, so the join names the link itself, ahead of the judge.
    [ ! -L "$EVIDENCE" ] || fail "the Quint join reads EVIDENCE as it is named, and $EVIDENCE is a symbolic link"
    [ -d "$EVIDENCE/shards" ] || fail "the Quint join needs both shards' evidence under $EVIDENCE/shards"
    rm -f "$EVIDENCE/failure.txt"
    quint_judge
    return
  fi
  if [[ $EVIDENCE == *$'\n'* ]]; then
    refusal="a Quint run writes its records under EVIDENCE, and the name of $EVIDENCE holds a line feed"
  elif [ -L "$EVIDENCE" ]; then
    refusal="a Quint run removes the earlier records under EVIDENCE, and $EVIDENCE is a symbolic link"
  elif [[ /$EVIDENCE/ == */../* ]]; then
    refusal="a Quint run removes the earlier records under EVIDENCE, and $EVIDENCE holds a .. step"
  elif [ "$EVIDENCE" -ef . ]; then
    refusal="a Quint run removes the earlier records under EVIDENCE, and $EVIDENCE is the checkout's top"
  elif ! resolved=$(cd "$EVIDENCE" && pwd -P && printf x); then
    refusal="EVIDENCE cannot be entered at $EVIDENCE, whose earlier records a Quint run removes"
  else
    resolved=${resolved%$'\nx'}
    above=$resolved
    while [ -z "$refusal" ]; do
      if [ -e "${above:-/}/.git" ] || [ -L "${above:-/}/.git" ]; then
        if ! tracked=$("${own[@]}" git --literal-pathspecs -C "${above:-/}" ls-files --full-name -- "$resolved"); then
          refusal="git ls-files could not list $EVIDENCE, whose earlier records a Quint run removes"
        elif [ -n "$tracked" ]; then
          refusal="a Quint run removes the earlier records under EVIDENCE, and Git tracks ${tracked%%$'\n'*} under $EVIDENCE"
        fi
      fi
      [ -n "$above" ] || break
      above=${above%/*}
    done
    if [ -z "$refusal" ]; then
      if [ -e "$EVIDENCE/shards" ] || [ -L "$EVIDENCE/shards" ]; then
        [ -z "$shard" ] || fail "Quint shard $shard writes its own evidence, and $EVIDENCE holds shards; name another evidence directory"
        fail "a single Quint run judges its own evidence, and $EVIDENCE holds shards; name another evidence directory"
      fi
      if ! nested=$(find "$resolved" -name .git -print -quit); then
        refusal="find could not search $EVIDENCE, whose earlier records a Quint run removes"
      elif [ -n "$nested" ]; then
        refusal="a Quint run removes the earlier records under EVIDENCE, and $EVIDENCE holds a Git work tree at ${nested%/.git}"
      fi
    fi
    if [ -z "$refusal" ]; then
      for name in "${records[@]}"; do
        [ ! -d "$resolved/$name" ] || [ -L "$resolved/$name" ] \
          || refusal="a Quint run removes the earlier records under EVIDENCE, and $EVIDENCE/$name is a directory"
      done
    fi
  fi
  if [ -n "$refusal" ]; then
    echo "::error::$refusal" >&2
    summary=.
    [[ $GITHUB_STEP_SUMMARY != */* ]] || summary=${GITHUB_STEP_SUMMARY%/*}
    held=$(CDPATH= cd -P -- "$EVIDENCE" 2>/dev/null && pwd -P && printf x) || exit 1
    summary=$(CDPATH= cd -P -- "${summary:-/}" 2>/dev/null && pwd -P && printf x) || exit 1
    held=${held%$'\nx'} summary=${summary%$'\nx'}/${GITHUB_STEP_SUMMARY##*/}
    [ -L "$summary" ] || [[ $summary == "${held%/}"/* ]] || printf -- '- red: %s\n' "$refusal" >> "$summary" || true
    exit 1
  fi
  for name in "${records[@]}"; do rm -f "$resolved/$name"; done
  rm -rf --one-file-system "$resolved/quint"
  if [ -n "$shard" ]; then
    # A shard's evidence joins under its run's name, so a shard whose environment names no one run ends here,
    # ahead of the tools, with the judge's line.
    judged artifact bash scripts/tool.sh judge-quint artifact --shard "$shard"
    echo "Quint shard $shard's evidence joins as shards/${artifact[0]}"
    names=$(bash scripts/tool.sh judge-quint shard --shard "$shard") || fail "could not select Quint shard $shard"
    [ -n "$names" ] || fail "Quint shard $shard selected no cases"
    identity=(--shard "$shard")
  fi
  prefix=$(quint_prefix)
  step quinttools quint_tools
  if [ -n "$shard" ]; then
    prefix=$(cd "$prefix" && pwd -P && printf x)
    prefix=${prefix%$'\nx'}
    EVIDENCE=$resolved
  fi
  workers=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["workers"])' verification/quint/expected.json)
  export PATH="$prefix/jdk/bin:$prefix/node/bin:$PATH" QUINT_HOME="$prefix/home"
  # The Connect replay case builds the library tests under the workspace profile and the pinned stable.
  export RUSTUP_TOOLCHAIN="$STABLE" CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only
  target_dir
  step identity bash scripts/tool.sh judge-quint identity --java "$prefix/jdk/bin/java" --node "$prefix/node/bin/node" \
    --apalache "$prefix/home/$(quint_apalache)" \
    --quint "$prefix/npm/node_modules/.bin/quint" --evidence "$EVIDENCE" "${identity[@]}"
  [ ! -e .cargo/config ] || fail "the tools' build would read .cargo/config, which the Quint identity leaves unbound"
  changed=$("${own[@]}" git -c core.fsmonitor=false status --porcelain -z --untracked-files=all --ignored=matching -- crates/kestrike-tools \
    crates/kept-threads crates/unit-test-attribute scripts/tool.sh | tr '\0' '\n') || fail "git status could not list the trace writer's sources"
  [ -z "$changed" ] || fail "the trace writer's sources differ from the commit: ${changed%%$'\n'*}"
  hidden=$("${own[@]}" git -c core.fsmonitor=false ls-files -v -- crates/kestrike-tools crates/kept-threads crates/unit-test-attribute scripts/tool.sh \
    | sed -n '/^H /!p') || fail "git ls-files could not list the trace writer's sources"
  [ -z "$hidden" ] || fail "the trace writer's sources hold an index entry marked to be skipped: ${hidden%%$'\n'*}"
  unset -v QUINT_TOOLS
  trap '[ -z "${QUINT_TOOLS-}" ] || rm -rf "$QUINT_TOOLS"' EXIT
  mkdir -p target || fail "the Quint lane could not make the directory target for its tools build"
  QUINT_TOOLS=$(mktemp -d target/quint-tools.XXXXXX) || fail "mktemp could not make the Quint lane's tools directory under target"
  made=$(cd "$QUINT_TOOLS" && pwd -P && printf x) || fail "the Quint lane's tools directory $QUINT_TOOLS cannot be entered"
  QUINT_TOOLS=${made%$'\nx'}
  step quint-tools deadline 30m bash scripts/tool.sh --fresh-build "$QUINT_TOOLS" binder_fixtures --help
  built=("$QUINT_TOOLS"/*/debug/kestrike-tools)
  [ "${#built[@]}" -eq 1 ] && [ -x "${built[0]}" ] || fail "the tools' build left no one binary under $QUINT_TOOLS"
  export KESTRIKE_REPLAY_TOOLS=${built[0]}
  argv=(bash scripts/tool.sh quint-check --quint "$prefix/npm/node_modules/.bin/quint" --workers "$workers"
    --output "$EVIDENCE/quint")
  if [ -n "$shard" ]; then
    while IFS= read -r name; do argv+=(--case "$name"); done <<< "$names"
  fi
  printf '%s\n' "${argv[@]}" > "$EVIDENCE/quint.argv"
  deadline 360m "${argv[@]}" > "$EVIDENCE/quint.txt" 2>&1 || code=$?
  rm -rf "$QUINT_TOOLS"
  trap - EXIT
  lock_check
  printf '%s\n' "$code" > "$EVIDENCE/quint.exit"
  cp "$EVIDENCE/quint/results.json" "$EVIDENCE/results.json" 2>/dev/null || true
  if [ -n "$shard" ]; then
    [ "$code" -eq 0 ] || fail "Quint shard $shard's runner exited $code"
    return
  fi
  quint_judge
}

# The fuzz lane $1, `fuzz` or `fuzz-smoke`: the frame target, then the worker's
# campaign and parser targets, each for the seconds its inventory row declares.
fuzz() {
  local dir=crates/kestrike/fuzz seeds runs code
  read -r FRAME_SECONDS CAMPAIGN_SECONDS RECORD_SECONDS WIRE_SECONDS < <(python3 -c 'import json, sys
seconds = {row["target"]: row["seconds"] for row in json.load(open("scripts/test-inventory.json"))["qualified"][sys.argv[1]]["rows"]}
print(*(seconds[target] for target in ("frame", "campaign", "record", "wire")))' "$1")
  toolchain_pins
  printf '%s\n' "${TOOLCHAIN_PINS[@]}" \
    "- release codegen units $LIBRARY_TEST_UNITS (CARGO_PROFILE_RELEASE_CODEGEN_UNITS), the instrumented worker build" \
    > "$EVIDENCE/pins.txt"
  target_dir fuzz
  mkdir -p "$EVIDENCE/seeds" "$EVIDENCE/artifacts"
  git -C "$dir" ls-files -z corpus/frame | (cd "$dir" && xargs -0 -I{} cp {} "$EVIDENCE/seeds/")
  seeds=$(git -C "$dir" ls-files corpus/frame | wc -l)
  printf '{"seeds": %s}\n' "$seeds" > "$EVIDENCE/fuzz.json"
  code=0
  deadline 20m cargo "+$NIGHTLY" fuzz run --fuzz-dir "$dir" --sanitizer address frame \
    "$EVIDENCE/seeds" -- -max_total_time="$FRAME_SECONDS" -dict="$PWD/$dir/frame.dict" \
    -artifact_prefix="$EVIDENCE/artifacts/" > "$EVIDENCE/run.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the fuzz run exited $code; crash inputs are in artifacts/"
  grep -q "seed corpus: files: $seeds " "$EVIDENCE/run.txt" \
    || fail "the run loaded other than the $seeds tracked seeds"
  runs=$(sed -n 's/^Done \([0-9]*\) runs in \([0-9]*\) second.*/\1 \2/p' "$EVIDENCE/run.txt")
  # libFuzzer runs one empty input beside the seeds before it mutates.
  [ "${runs%% *}" -gt "$((seeds + 1))" ] 2>/dev/null || fail "the run executed no input past its $seeds seeds"
  printf '{"seeds": %s, "runs": %s, "seconds": %s}\n' "$seeds" "${runs%% *}" "${runs##* }" \
    > "$EVIDENCE/fuzz.json"
  campaign_fuzz
}

# The worker's fuzz targets run in the simulation worker itself, built on
# the pinned nightly with AddressSanitizer and libFuzzer's coverage. The
# build proof comes first: it must instrument and link with the native pins
# before any input runs. The build runs at LIBRARY_TEST_UNITS codegen units,
# the count the lane's pins name, whatever count the step's environment
# names. Each target's seeds then each pass once. The planted target, run
# over the upload seed, is the wrong-byte control and must report its audit
# before it aborts nonzero. A timed run per target loads its seeds, must run
# past them and fail no input; a failure leaves its input, claim and any
# bundle in TARGET-artifacts/.
campaign_fuzz() {
  local exe code
  local flags="-Zsanitizer=address -Cpasses=sancov-module -Cllvm-args=-sanitizer-coverage-level=4"
  flags+=" -Cllvm-args=-sanitizer-coverage-inline-8bit-counters -Cllvm-args=-sanitizer-coverage-pc-table"
  flags+=" -Cllvm-args=-sanitizer-coverage-trace-compares -Cdebug-assertions"
  rm -rf "$EVIDENCE/campaign-control"
  mkdir -p "$EVIDENCE/campaign-control"
  code=0
  deadline 30m env -u CARGO_ENCODED_RUSTFLAGS RUSTFLAGS="$flags" CARGO_PROFILE_RELEASE_CODEGEN_UNITS="$LIBRARY_TEST_UNITS" \
    cargo "+$NIGHTLY" test --locked --release -p kestrike \
    --test sim_worker --no-run --target x86_64-unknown-linux-gnu --message-format=json \
    > "$EVIDENCE/campaign-build.json" 2> "$EVIDENCE/campaign-build.txt" || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the instrumented worker build exited $code"
  exe=$(python3 -c 'import json, sys
for line in open(sys.argv[1]):
    message = json.loads(line) if line.startswith("{") else {}
    if message.get("target", {}).get("name") == "sim_worker" and message.get("executable"):
        print(message["executable"])' "$EVIDENCE/campaign-build.json" | tail -n 1)
  [ -x "$exe" ] || fail "the instrumented build named no sim_worker executable"
  nm "$exe" > "$EVIDENCE/campaign-nm.txt" || fail "nm could not read the instrumented worker"
  grep -q ' __asan_init$' "$EVIDENCE/campaign-nm.txt" || fail "the worker links no AddressSanitizer runtime"
  grep -q ' LLVMFuzzerRunDriver$' "$EVIDENCE/campaign-nm.txt" || fail "the worker links no libFuzzer driver"
  target_seeds campaign "$exe"
  code=0
  deadline 10m "$exe" --fuzz planted --artifacts "$EVIDENCE/campaign-control" -- \
    "$EVIDENCE/campaign-seeds/upload.input" > "$EVIDENCE/campaign-control.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  python3 - "$EVIDENCE/campaign-control.txt" "$code" <<'EOF' || fail "the wrong-byte control did not audit before it aborted nonzero"
import sys
text, code = open(sys.argv[1], errors="replace").read(), int(sys.argv[2])
audit, crash = text.find("fuzz: audited and tore down planted: planted: complete violation"), text.find("deadly signal")
sys.exit(0 if code != 0 and 0 <= audit < crash else 1)
EOF
  target_run campaign "$exe" "$CAMPAIGN_SECONDS" 65536
  target_seeds record "$exe"
  # A record input is a format byte, a mode byte and at most 64 four-byte
  # ops; a wire input is a format byte and as many ops.
  target_run record "$exe" "$RECORD_SECONDS" 258
  target_seeds wire "$exe"
  target_run wire "$exe" "$WIRE_SECONDS" 257
}

# Writes TARGET's seeds and runs each once: every execution must pass and
# there must be one per seed. Inputs named as files run once each, and
# libFuzzer may run one of them again, hence at least one per seed.
target_seeds() {
  local target=$1 exe=$2 seeds code counts
  rm -rf "$EVIDENCE/$target-seeds" "$EVIDENCE/$target-artifacts"
  mkdir -p "$EVIDENCE/$target-seeds" "$EVIDENCE/$target-artifacts"
  code=0
  deadline 2m "$exe" --seeds "$target" "$EVIDENCE/$target-seeds" || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the worker wrote no $target seeds"
  seeds=$(find "$EVIDENCE/$target-seeds" -type f | wc -l)
  code=0
  deadline 5m "$exe" --fuzz "$target" --artifacts "$EVIDENCE/$target-artifacts" -- \
    "$EVIDENCE/$target-seeds"/* > "$EVIDENCE/$target-seeded.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  counts=$({ grep "^fuzz: $target " "$EVIDENCE/$target-seeded.txt" || true; } | tail -n 1)
  [[ "$code" -eq 0 && "$counts" =~ \ executed=([0-9]+)\ pass=([0-9]+)\  ]] \
    && [ "${BASH_REMATCH[1]}" -eq "${BASH_REMATCH[2]}" ] && [ "${BASH_REMATCH[2]}" -ge "$seeds" ] \
    || fail "the $target seed pass exited $code without passing all $seeds seeds: $counts"
}

# Fuzzes TARGET for SECONDS over its seeds with inputs up to MAX_LEN bytes;
# the run must load every seed, run past them, fail no input, and reach the
# oracle checkpoint: a positive `nonseed_pass` count on its counts line. A
# generated input is one whose run differs from every seed's, and the count
# is of those the oracle judged a pass. The result joins fuzz.json under
# `campaign`, or `parsers` for another target.
target_run() {
  local target=$1 exe=$2 seconds=$3 max_len=$4 seeds code runs reason
  seeds=$(find "$EVIDENCE/$target-seeds" -type f | wc -l)
  code=0
  deadline "$((seconds + 180))s" "$exe" --fuzz "$target" --artifacts "$EVIDENCE/$target-artifacts" -- -max_total_time="$seconds" \
    -max_len="$max_len" -timeout=60 -rss_limit_mb=8192 -artifact_prefix="$EVIDENCE/$target-artifacts/" \
    "$EVIDENCE/$target-seeds" > "$EVIDENCE/$target.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the $target fuzz run exited $code; its first failure is in $target-artifacts/"
  grep -q "seed corpus: files: $seeds " "$EVIDENCE/$target.txt" \
    || fail "the $target run loaded other than the worker's $seeds seeds"
  runs=$(sed -n 's/^Done \([0-9]*\) runs in \([0-9]*\) second.*/\1 \2/p' "$EVIDENCE/$target.txt")
  reason=$(python3 - "$EVIDENCE/fuzz.json" "$EVIDENCE/$target.txt" "$target" "$seeds" "${runs:-0 0}" 2>&1 <<'EOF'
import json, re, sys
path, log, target, seeds, runs = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4]), sys.argv[5].split()
lines = [line for line in open(log, errors="replace") if line.startswith(f"fuzz: {target} ")]
if not lines:
    sys.exit("it printed no counts line")
line = lines[-1]
counts = {key: int(value) for key, value in re.findall(r"(\w+)=(\d+)", line)}
# libFuzzer runs one empty input beside the seeds before it mutates.
if int(runs[0]) <= seeds + 1 or counts.get("failure") != 0 or counts.get("executed", 0) <= seeds + 1:
    sys.exit("it did not run past its seeds without a failure")
if counts.get("nonseed_pass", 0) <= 0:
    sys.exit("no generated input passed the oracle")
record = json.load(open(path))
result = {"seeds": seeds, "runs": int(runs[0]), "seconds": int(runs[1]), **counts}
if target == "campaign":
    record["campaign"] = result
else:
    record.setdefault("parsers", {})[target] = result
json.dump(record, open(path, "w"))
EOF
  ) || fail "the $target run earned no credit: $reason"
}

# The scan matches the demangler's output against the declared names
# exactly, so the lane requires the pinned LLVM's llvm-cxxfilt. Runner
# provisioning owns the installation; the lane refuses a missing or
# mismatched tool without installing packages.
demangler() {
  local major=${LLVM%%.*} version
  DEMANGLER=$(command -v "llvm-cxxfilt-$major") \
    || fail "llvm-cxxfilt-$major is missing from PATH; provision LLVM $LLVM on the runner"
  version=$("$DEMANGLER" --version 2>&1) \
    || fail "llvm-cxxfilt-$major --version failed; provision LLVM $LLVM on the runner"
  [[ "$version" == *"LLVM version $LLVM"* ]] \
    || fail "llvm-cxxfilt-$major reports '$version'; the runner requires LLVM $LLVM"
}

# The target features of the pinned stable under the lane's RUSTFLAGS, comma-separated, for a build identity.
build_target_features() {
  local flags
  read -r -a flags <<<"$RUSTFLAGS"
  rustc "+$STABLE" "${flags[@]}" --print cfg | sed -n 's/^target_feature="\(.*\)"$/\1/p' | paste -sd, -
}

# The AArch64 barrier scan: one library-test build under the workspace
# profile with v0 symbol names, the barrier callers run by exact ID, then
# the tool scan-barriers checks each site in verification/barriers/expected.json
# for sufficient fences in its linked function extent.
barriers() {
  local exe code callers features
  summary "### Barrier scan limits"
  bash scripts/tool.sh scan-barriers limits | sed 's/^/- /' >> "$GITHUB_STEP_SUMMARY"
  [ "$(uname -m)" = aarch64 ] || fail "the barrier scan needs a native AArch64 host, not $(uname -m)"
  demangler
  export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only CARGO_PROFILE_DEV_LTO=false
  unset CARGO_ENCODED_RUSTFLAGS
  # RUSTFLAGS replaces the flags of .cargo/config.toml, so the lane carries its LSE flag itself.
  export RUSTFLAGS="-C symbol-mangling-version=v0 -C target-feature=+lse"
  pins
  target_dir barriers
  printf '%s\n' "${PINS[@]}" > "$EVIDENCE/pins.txt"
  code=0
  deadline 40m "${STABLE_CARGO[@]}" test --locked -p kestrike --lib --no-run --message-format=json \
    > "$EVIDENCE/build.json" 2> "$EVIDENCE/build.txt" || code=$?
  [ "$code" -eq 0 ] || { printf '%s\n' "$code" > "$EVIDENCE/exit.txt"; fail "the library-test build exited $code"; }
  exe=$(bash scripts/tool.sh scan-barriers select --cargo-json "$EVIDENCE/build.json") \
    || fail "no unique kestrike library-test executable in the build"
  mapfile -t callers < <(python3 -c 'import json,sys; print("\n".join(json.load(open(sys.argv[1]))["callers"]))' \
    verification/barriers/expected.json)
  deadline 10m "$exe" --exact --test-threads=1 "${callers[@]}" > "$EVIDENCE/callers.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the barrier callers exited $code"
  grep -q "^test result: ok. ${#callers[@]} passed; 0 failed; 0 ignored;" "$EVIDENCE/callers.txt" \
    || fail "the barrier callers did not report ${#callers[@]} passed, 0 failed, 0 ignored"
  features=$(build_target_features)
  bash scripts/tool.sh scan-barriers identity --cargo-json "$EVIDENCE/build.json" --target-features "$features" \
    --pins "$EVIDENCE/pins.txt" --output "$EVIDENCE/identity.json" 2> "$EVIDENCE/identity.txt" \
    || fail "the build identity was refused; see identity.txt"
  lock_check
  code=0
  bash scripts/tool.sh scan-barriers scan --executable "$exe" --output "$EVIDENCE/report.json" \
    --demangler "$DEMANGLER" --identity "$EVIDENCE/identity.json" --extents "$EVIDENCE/extents.json" \
    2> "$EVIDENCE/scan.txt" || code=$?
  [ -f "$EVIDENCE/report.json" ] || fail "the barrier scan exited $code before writing report.json; see scan.txt"
  python3 - "$EVIDENCE/report.json" "$GITHUB_STEP_SUMMARY" "$code" <<'PY'
import json, sys
path, summary, code = sys.argv[1], sys.argv[2], int(sys.argv[3])
report = json.load(open(path))
identity = report.get("identity") or {}
ci = identity.get("ci") or {}
lines = [f"### Barrier scan: {'credited' if report['credited'] else 'red'} (exit {code})",
         f"- revision {identity.get('revision')}, run {ci.get('GITHUB_RUN_ID')} attempt {ci.get('GITHUB_RUN_ATTEMPT')}; "
         "the scan gates rust-gate and credits no obligation record",
         f"- `{report['executable']}` sha256 {report.get('sha256')}"]
lines += [f"- {site['site']}: {site['verdict']}, `{site['symbol']}` at {site.get('address')} "
          f"size {site.get('size')}, {len(site.get('barriers', []))} DMB words"
          + (f"; {site['reason']}" if site.get("reason") else "")
          + (f"; calls {', '.join(site['calls'])}" if site.get("calls") else "") for site in report.get("sites", [])]
lines += [f"- refused: {report['reason']}"] if report.get("reason") else []
open(summary, "a").write("\n".join(lines) + "\n")
PY
  [ "$code" -eq 0 ] || fail "the barrier scan exited $code; see report.json"
}

# The tag comparison inspection on lane $1's native host: one library-test
# build with the release profile at LIBRARY_TEST_UNITS codegen units, without
# LTO and with v0 symbol names, the declared callers run
# by exact ID, then the tool scan-tag-compare decodes each site of
# verification/tag-compare/expected.json with the pinned LLVM objdump and
# judges its dependency on the two tags; the judgment writes the receipt the
# credit step reads.
tag_compare() {
  local lane=$1 arch=${1#tag-compare-} exe code callers features objdump version
  summary "### Tag comparison inspection limits"
  bash scripts/tool.sh scan-tag-compare limits | sed 's/^/- /' >> "$GITHUB_STEP_SUMMARY"
  [ "$(uname -m)" = "${arch/x86-64/x86_64}" ] || fail "$lane inspects $arch code; this host is $(uname -m)"
  demangler
  objdump=$(command -v "llvm-objdump-${LLVM%%.*}") \
    || fail "llvm-objdump-${LLVM%%.*} is missing from PATH; provision LLVM $LLVM on the runner"
  version=$("$objdump" --version 2>&1) || fail "$objdump --version failed; provision LLVM $LLVM on the runner"
  [[ "$version" == *"LLVM version $LLVM"* ]] || fail "$objdump reports '$version'; the runner requires LLVM $LLVM"
  export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=$LIBRARY_TEST_UNITS
  unset CARGO_ENCODED_RUSTFLAGS
  # RUSTFLAGS replaces the flags of .cargo/config.toml, so the aarch64 lane carries its LSE flag itself.
  export RUSTFLAGS="-C symbol-mangling-version=v0"
  [ "$arch" != aarch64 ] || RUSTFLAGS+=" -C target-feature=+lse"
  pins
  target_dir tag-compare
  printf '%s\n' "${PINS[@]}" "- objdump ${version//$'\n'/ }" > "$EVIDENCE/pins.txt"
  code=0
  deadline 50m "${STABLE_CARGO[@]}" test --locked --release -p kestrike --lib --no-run --message-format=json \
    > "$EVIDENCE/build.json" 2> "$EVIDENCE/build.txt" || code=$?
  [ "$code" -eq 0 ] || { printf '%s\n' "$code" > "$EVIDENCE/exit.txt"; fail "the release library-test build exited $code"; }
  exe=$(bash scripts/tool.sh scan-tag-compare select --cargo-json "$EVIDENCE/build.json") \
    || fail "no unique kestrike library-test executable in the build"
  mapfile -t callers < <(python3 -c 'import json,sys; print("\n".join(json.load(open(sys.argv[1]))["callers"]))' \
    verification/tag-compare/expected.json)
  deadline 10m "$exe" --exact --test-threads=1 "${callers[@]}" > "$EVIDENCE/callers.txt" 2>&1 || code=$?
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -eq 0 ] || fail "the tag comparison callers exited $code"
  grep -q "^test result: ok. ${#callers[@]} passed; 0 failed; 0 ignored;" "$EVIDENCE/callers.txt" \
    || fail "the tag comparison callers did not report ${#callers[@]} passed, 0 failed, 0 ignored"
  features=$(build_target_features)
  bash scripts/tool.sh scan-tag-compare identity --cargo-json "$EVIDENCE/build.json" --target-features "$features" \
    --pins "$EVIDENCE/pins.txt" --output "$EVIDENCE/identity.json" 2> "$EVIDENCE/identity.txt" \
    || fail "the build identity was refused; see identity.txt"
  lock_check
  code=0
  bash scripts/tool.sh scan-tag-compare scan --executable "$exe" --evidence "$EVIDENCE" --objdump "$objdump" \
    --demangler "$DEMANGLER" 2> "$EVIDENCE/scan.txt" || code=$?
  [ -f "$EVIDENCE/report.json" ] || fail "the inspection exited $code before writing report.json; see scan.txt"
  python3 - "$EVIDENCE/report.json" "$GITHUB_STEP_SUMMARY" "$code" <<'PY'
import json, sys
path, summary, code = sys.argv[1], sys.argv[2], int(sys.argv[3])
report = json.load(open(path))
identity = report.get("identity") or {}
lines = [f"### Tag comparison inspection: {'credited' if report['credited'] else 'red'} (exit {code})",
         f"- {report.get('machine')} `{identity.get('executable')}` sha256 {report.get('sha256')}, "
         f"revision {identity.get('revision')}, LTO {identity.get('lto')}"]
lines += [f"- {site['site']} (expects {site['expect']}): {site['verdict']}, `{site['symbol']}` at "
          f"{site.get('address')} size {site.get('size')}, decision {site.get('decision')}"
          + (f"; {site['reason']}" if site.get("reason") else "")
          + (f"; calls {', '.join(site['calls'])}" if site.get("calls") else "") for site in report.get("sites", [])]
lines += [f"- refused: {report['reason']}"] if report.get("reason") and not report.get("sites") else []
open(summary, "a").write("\n".join(lines) + "\n")
PY
  [ "$code" -eq 0 ] || fail "the inspection exited $code; see report.json"
}

# Runs the hardware roles this host is provisioned for, each case once by exact
# ID; every other role is listed unrun. The lane stays outside the Rust gate:
# a profile credits only through `hardware-lane judge` over every role's
# receipt.
hardware() {
  local code=0
  export RUSTUP_TOOLCHAIN="$STABLE"
  target_dir hardware
  # The job's whole evidence tree is the lane's artifacts directory: every file the job's steps write under
  # the checkout, this log and the earlier `toolchains.txt` included, is the untracked content a role accepts.
  # An interruption still summarizes the roles the sweep reported.
  trap 'summary "### Hardware: interrupted" "$(cat "$EVIDENCE/hardware.txt")"; on_signal' TERM INT
  # The step allows 240 minutes; the budget leaves ten for the build and the summary.
  bash scripts/tool.sh hardware-lane sweep --artifacts "$EVIDENCE" --budget-seconds 13800 \
    > "$EVIDENCE/hardware.txt" 2>&1 || code=$?
  trap on_signal TERM INT
  summary "### Hardware: provisioned roles by exact ID" "$(cat "$EVIDENCE/hardware.txt")"
  [ "$code" -eq 0 ] || fail "a provisioned hardware role was not credited; see hardware.txt"
}

# Runs the FIS profiles KESTRIKE_FIS_PROFILES names under the operator
# contract KESTRIKE_FIS_OPERATOR names; a host without a contract is red,
# since only a provisioned one carries the job's label. Like the hardware lane it stays outside
# the Rust gate. KESTRIKE_HARDWARE_PLATFORM must name a row of the checked
# hardware manifest before the build starts. FIS_STEP_SECONDS is the workflow step's `timeout` budget
# (225 minutes): a campaign runs the profiles of one attachment mode, and the four
# single-attachment profiles, the largest such set, need 12900 s under a 60 s
# effect timeout. The campaign's budget is FIS_STEP_SECONDS less 120 s for the summary and less
# the seconds of the build timer, which runs from the start of the platform check, whose launcher
# builds the tools binary, to the end of the `fis-controller` tool's build through
# `scripts/tool.sh`. That set fits the
# budget while the timer counts at most 480 s. The operator check ahead of the platform check and the
# tool's second start for the campaign run outside the timer, so their time stays inside the
# budget. The builds' deadline is FIS_STEP_SECONDS less those
# 120 s and FIS_LEAST_BUDGET_SECONDS. The platform check runs under that deadline, and the library's
# build and the tool's build each get what the timer has left of it. The
# tool's three cold builds took 28.1 s, 28.7 s and 28.4 s on an aarch64 host with 32
# processors; each run started with an empty build directory. These timings apply only to the
# tool build on that host.
# FIS_KILL_GRACE_SECONDS is the step's `--kill-after`, the time the controller's
# cleanup has after the step's signal; the controller admits only contracts
# whose cleanup fits it.
FIS_STEP_SECONDS=13500
FIS_KILL_GRACE_SECONDS=900
# The least campaign budget worth starting, the smallest checked-in profile's
# bound under a 60 s effect timeout with 60 s AWS calls; the build may take the
# step's time up to this remainder, and a smaller remainder fails the lane.
FIS_LEAST_BUDGET_SECONDS=3195
fis() {
  local code=0
  if [ -z "${KESTRIKE_FIS_OPERATOR:-}" ]; then
    # Only a registration provisioned with the contract carries the FIS job's label, so a host without one is
    # misprovisioned: red, as a host provisioned for no hardware role is.
    summary "### FIS: unrun"
    fail "this kestrike-fis host carries no operator contract; set KESTRIKE_FIS_OPERATOR"
  fi
  local refusal begun=$SECONDS budget left
  local allowance=$((FIS_STEP_SECONDS - 120 - FIS_LEAST_BUDGET_SECONDS))
  # The check's launcher builds the tools binary, so a hung compile fails when the builds' allowance expires.
  deadline "${allowance}s" bash scripts/tool.sh hardware-lane platform > "$EVIDENCE/fis-platform.txt" 2>&1 \
    || code=$?
  refusal=$(cat "$EVIDENCE/fis-platform.txt")
  rm -f "$EVIDENCE/fis-platform.txt"
  if [ "$code" -ne 0 ]; then
    summary "### FIS: unrun"
    [ "$code" -ne 124 ] \
      || fail "the platform check reached the builds' deadline of $allowance s; the hardware-lane tool did not build"
    fail "this kestrike-fis host cannot run the hardware lane: ${refusal}"
  fi
  export RUSTUP_TOOLCHAIN="$STABLE"
  target_dir fis
  # The allowance reserves FIS_LEAST_BUDGET_SECONDS for the campaign and 120 s for the summary.
  left=$((allowance - (SECONDS - begun)))
  [ "$left" -gt 0 ] \
    || fail "the platform check took the builds' allowance; the kestrike library tests did not build"
  deadline "${left}s" \
    "${STABLE_CARGO[@]}" test --locked -p kestrike --lib --no-run > "$EVIDENCE/fis-build.txt" 2>&1 \
    || fail "the kestrike library tests did not build before the campaign; see fis-build.txt"
  left=$((allowance - (SECONDS - begun)))
  [ "$left" -gt 0 ] \
    || fail "the kestrike library tests took the build's allowance; the fis-controller tool did not build"
  deadline "${left}s" bash scripts/tool.sh fis-controller --help >> "$EVIDENCE/fis-build.txt" 2>&1 \
    || fail "the fis-controller tool did not build before the campaign; see fis-build.txt"
  # The step allows FIS_STEP_SECONDS; the campaign receives what the build left, less two minutes for the
  # summary, and refuses a profile set that no longer fits before it starts any episode. As in the hardware
  # lane, the job's whole evidence tree is the artifacts directory each case accepts untracked files under:
  # this log, `fis-build.txt` and the earlier `toolchains.txt` lie there. An interruption still summarizes the
  # episodes the campaign reported.
  budget=$((FIS_STEP_SECONDS - 120 - (SECONDS - begun)))
  [ "$budget" -ge "$FIS_LEAST_BUDGET_SECONDS" ] \
    || fail "the build left the campaign $budget s of the step's $FIS_STEP_SECONDS s, under the least profile's $FIS_LEAST_BUDGET_SECONDS s"
  trap 'summary "### FIS: interrupted" "$(cat "$EVIDENCE/fis.txt")"; on_signal' TERM INT
  bash scripts/tool.sh fis-controller campaign --operator "$KESTRIKE_FIS_OPERATOR" \
    --budget-seconds "$budget" --kill-grace-seconds "$FIS_KILL_GRACE_SECONDS" \
    --artifacts "$EVIDENCE" --observer "$EVIDENCE/fis/observer" > "$EVIDENCE/fis.txt" 2>&1 || code=$?
  trap on_signal TERM INT
  summary "### FIS: qualification episodes" "$(cat "$EVIDENCE/fis.txt")"
  [ "$code" -ne 127 ] || fail "the fis-controller tool did not build for the campaign; see fis.txt"
  [ "$code" -eq 0 ] || fail "a FIS episode was not credited; see fis.txt"
}

quarantine() {
  export RUSTUP_TOOLCHAIN="$STABLE"
  target_dir quarantine
  python3 - "$EVIDENCE" "$GITHUB_STEP_SUMMARY" <<'EOF'
import json, os, platform, shlex, signal, subprocess, sys
from pathlib import Path

evidence, summary = Path(sys.argv[1]), sys.argv[2]


def say(*lines):
    with open(summary, "a") as out:
        out.write("".join(f"{line}\n" for line in lines))


def recipe_key(recipe, env):
    if recipe[:3] != ["bash", "scripts/tool.sh", "reproduce-test"]:
        return None
    try:
        out = subprocess.run([*recipe[:3], "--registry-key", *recipe[3:]], env=env, capture_output=True, text=True, errors="replace")
        key = json.loads(out.stdout) if out.returncode == 0 and not out.stderr and out.stdout[-2:] == "}\n" else 0
    except (OSError, ValueError):
        return None
    return key if type(key) is dict and sorted(key) == ["id", "reported", "target"] and type(key["reported"]) is dict else None


listed = subprocess.run(["bash", "scripts/tool.sh", "select-tests", "registry"], capture_output=True, text=True, check=False)
try:
    document = json.loads(listed.stdout) if listed.returncode == 0 and not listed.stderr else None
    rows = [row for row in document["rows"] if row["class"] == "flaky-quarantine"]
except (TypeError, ValueError, KeyError):
    refusal = (listed.stderr.splitlines() or [f"exit {listed.returncode}"])[0].removeprefix("select-tests: ")
    kind = "the registry was refused" if listed.returncode == 2 and listed.stderr.startswith("select-tests: ") else "the selector did not start"
    say("### Quarantine: red", f"- {kind}: {refusal}")
    print(f"::error::{kind}: {refusal}")
    sys.exit(1)
ordinary = {(row["target"], row["id"]) for row in rows if row["cfg"] == "ordinary"}
twins = [row for row in rows if row["cfg"] != "ordinary" and (row["target"], row["id"]) in ordinary]
rows = [row for row in rows if row not in twins]
rustc = subprocess.run(["rustc", "--version"], capture_output=True, text=True, check=False).stdout.strip()
run_id = os.environ.get("GITHUB_RUN_ID", "local")
attempt = os.environ.get("GITHUB_RUN_ATTEMPT", "1")
server, repository = os.environ.get("GITHUB_SERVER_URL"), os.environ.get("GITHUB_REPOSITORY")
link = f"{server}/{repository}/actions/runs/{run_id}" if server and repository else "this run"
say(f"### Quarantine: {len(rows)} flaky-quarantine row(s) by exact ID",
    f"- host {platform.node()} ({platform.machine()}), {rustc}",
    "- red for rejected input, build failure, crash (zero executed included), interruption, "
    "an unusable recipe or any exit without its matching verdict; a reproduction or a watchdog "
    "expiry is a reported finding",
    "- results are reports: none closes a ticket or lifts a quarantine, and a pass "
    "or `not reproduced` is not evidence of a fix",
    *([f"- policy gap: {gap['gap']}" for gap in document["policy_gaps"]
       if any((gap["cfg"], gap["target"], gap["id"]) == (row["cfg"], row["target"], row["id"]) for row in rows)]
      or ["- policy gaps: none"]),
    *(f"- `{row['id']}` ({row['cfg']}): reproduced through its ordinary row" for row in twins))
profile_env = {
    "RUSTUP_TOOLCHAIN": os.environ["STABLE"],
    "CARGO_PROFILE_DEV_OPT_LEVEL": "1",
    "CARGO_PROFILE_DEV_DEBUG": "line-tables-only",
}
profile_prefix = [f"{name}={value}" for name, value in profile_env.items()]
red = []
for row in rows:
    try:
        recipe = shlex.split(row.get("recipe") or "")
    except ValueError:
        recipe = []
    command, env = recipe, None
    if recipe[:len(profile_prefix)] == profile_prefix:
        command = recipe[len(profile_prefix):]
        env = {**os.environ, **profile_env}
    if row["cfg"] != "ordinary" or (key := recipe_key(command, env)) is None or key["target"] != row["target"] or key["id"] != row["id"]:
        say(f"- `{row['id']}`: not run; the recipe needs `bash scripts/tool.sh reproduce-test` with --package, "
            f"--attempts, --test {row['id']} and the --target that selects {row['target']} "
            "(`lib` for a crate's library tests), optionally preceded by exactly "
            f"`{shlex.join(profile_prefix)}`")
        red.append(f"{row['id']}: unusable recipe")
        continue
    say(f"- `{row['id']}`: running `{shlex.join(recipe)}`; a lane timeout leaves this as the last line")
    argv = [*command, "--artifacts", str(evidence / "reproduce"),
            "--run-id", run_id, "--lane", "quarantine"]
    result = subprocess.run(argv, env=env, capture_output=True, text=True, errors="replace", check=False, preexec_fn=lambda: [signal.signal(number, signal.SIG_DFL) for number in (signal.SIGINT, signal.SIGTERM)])
    with (evidence / "reproduce.log").open("a") as log:
        log.write(result.stdout + result.stderr)
    found = [line.split(": ", 1)[1] for line in result.stderr.splitlines() if line.startswith("artifact: ") and result.returncode != 127]
    where = Path(found[0]).relative_to(evidence) if found else "no artifact"
    output = result.stdout.strip().splitlines()
    verdict = output[-1] if output else f"exit {result.returncode}"
    say(f"- `{row['id']}`: {verdict} (exit {result.returncode}); `{where}` in artifact "
        f"`evidence-quarantine-{run_id}-{attempt}` of {link}")
    try:
        record = json.loads(Path(found[0]).read_text()) if found else {}
    except (OSError, ValueError):
        record = {}
    if record.get("executable"):
        tried = record.get("attempts", [])
        last = (tried[-1].get("summary") or ["no summary"])[-1] if tried else "no attempt"
        say(f"- `{row['id']}`: executable `{Path(record['executable']['path']).name}` sha256 "
            f"`{record['executable']['sha256'][:16]}`, {len(tried)} of {record.get('attempts_requested')} "
            f"attempts, last `{last}`")
    if not verdict.startswith(str(key["reported"].get(str(result.returncode), "\0"))):
        red.append(f"{row['id']}: {verdict} (exit {result.returncode})")
for item in red:
    print(f"::error::{item}")
sys.exit(1 if red else 0)
EOF
}

# A name that ends in `/` is a directory and stands for
# every file under it. The modules of the tools crate that the runner shares with other tools stand outside the
# rule.
PLANTS_RUNNER_FILES=(crates/kestrike-tools/src/plants/ crates/kestrike-tools/src/plants_tests.rs
  crates/kestrike-tools/src/tools/plant_runner/ crates/kestrike-tools/tests/plant_runner/
)
# The files whose change makes the whole plant store due: the runner's, and the checkout's lock. Every tree the
# runner reruns a proof or builds an archive in is a worktree of the head and holds the head's lock, and the runner
# gives no verdict in a tree with another, so a change of the lock changes the dependencies of every plant's run,
# and no plant's record names the lock.
PLANTS_STORE_FILES=("${PLANTS_RUNNER_FILES[@]}" Cargo.lock)
# Deadlines in minutes for the build of the head's `campaign` and for the runner. On an aarch64 worker (Neoverse
# V2, 8 CPUs, 30 GiB) at four Cargo jobs and eight sweep workers, the cold build took 15 s and the runner over a
# store of nine plants 52 minutes: 16 for the proofs' reruns on the head and on each plant, and 35 for nine
# archives, three minutes each, and one 60-second sweep of each of the seven plants that name a profile. The
# build's deadline is 20 times its measure and the runner's 4 times, rounded up.
PLANTS_BUILD_MINUTES=5
PLANTS_RUN_MINUTES=210

# The plant store's run: the tool `plant-runner` (scripts/tool.sh) over every plant of verification/plants/, or
# over the plants named as arguments, with the head's `campaign`, built here under the pinned stable. The
# launcher's build of the tools crate falls inside the runner's deadline. The target cache is one a
# user and a host for every plants lane, so another lane's build there replaces `debug/campaign` while this
# run's runner is at work: the runner gets a copy of the binary this lane built, in a directory the lane makes for
# the run under RUNNER_TEMP, TMPDIR or `/tmp` and removes behind the runner, at a stop of the lane or where the copy fails. The runner applies each
# plant, reruns its proof on the head and on the plant, and sweeps its expected profiles; the tool's `judge` then
# judges the score the runner wrote against the checkout's HEAD, the store and the record each proof rerun wrote
# under the runner's work directory, which the runner names in the first line of its error output that starts
# with `work: `. The lane takes the directory's path from that line's text, so a work directory whose path holds
# a line feed or bytes outside UTF-8 reaches the judge altered: the judge reads no record there and the lane is
# red. The judge's call of the launcher stands outside the runner's deadline and waits only on a build that
# another process holds in the same checkout or on Cargo's package cache lock, which a process of any checkout can hold. The lane is
# green when the score names HEAD and holds exactly the selected plants, a plant named twice counting once, each
# proof exits 0 on the head and 1 on its plant by the score and by the rerun's record, which the score names with
# its SHA-256, each plant is caught or is missed with the cause its record declares, and the runner exits 0. The
# runner writes those records' names and digests itself, so the judgment fails a score that sums a run up wrongly
# and passes a runner that writes false records. The heading of a credited summary carries
# the tally: how many of the plants were caught and how many missed with their declared cause. PLANTS_WORKERS
# sets the sweep's workers, by default one a processor up to the runner's own 28; PLANTS_WORK names the runner's
# work directory, by default one the runner makes under TMPDIR. The lane runs from the checkout's top and first
# removes an earlier run's evidence, the seven files a run writes there, so a run that fails keeps no file of an
# earlier one beside its failure, whichever step it fails at. The summary is such a file where it is the
# evidence directory's own `summary.md`, the default of a run by hand, and the lane removes it ahead of its first
# line; a summary that a job names keeps what the job wrote. The lane then removes the checkout's earlier score,
# ahead of the build, so the score it judges is this run's. A `target` or `target/plants` that is a link fails
# the lane before it removes that score: the runner refuses such a link, and a removal through it would take a
# file from outside the checkout. Where EVIDENCE is the score's own directory, the evidence's score is the
# checkout's and stays to that guard with it.
plants() {
  local code=0 workers run reason id place selected=() work=()
  [ "$GITHUB_STEP_SUMMARY" != "$EVIDENCE/summary.md" ] || rm -f "$GITHUB_STEP_SUMMARY"
  summary "- this lane credits no obligation record; a miss is one sample of one archive's seeds, and its cause is the store's own"
  rm -f "$EVIDENCE"/{exit.txt,runner.txt,runner-err.txt,failure.txt,pins.txt,campaign.txt}
  [ "$EVIDENCE/score.json" -ef target/plants/score.json ] || rm -f "$EVIDENCE/score.json"
  for place in target target/plants; do
    [ ! -L "$place" ] || fail "$place is a link; the score's directory must be a directory of the checkout"
  done
  rm -f target/plants/score.json
  export RUSTUP_TOOLCHAIN="$STABLE"
  target_dir plants
  workers=$(nproc)
  [ "$workers" -le 28 ] || workers=28
  workers=${PLANTS_WORKERS:-$workers}
  # One word with the option, so a name that opens with `-` stays the option's value in the runner's parser.
  for id in "$@"; do
    selected+=("--plant=$id")
  done
  [ -z "${PLANTS_WORK:-}" ] || work=(--work "$PLANTS_WORK")
  printf '%s\n' "- $(rustc "+$STABLE" --version); host $(uname -srm); CPU $CPU" "- target cache $CACHE_KEY" \
    "- plant runner: $workers workers, deadline ${PLANTS_RUN_MINUTES} minutes" > "$EVIDENCE/pins.txt"
  step campaign deadline "${PLANTS_BUILD_MINUTES}m" "${STABLE_CARGO[@]}" build --locked -p campaign-supervisor --bin campaign
  # The stop handler exits, so a stopped lane never reaches the removal behind the runner: the trap removes the
  # run's directory first. It stands ahead of `mktemp`, so no stop finds a directory the trap does not name.
  trap 'rm -rf "${run:-}"; on_signal' TERM INT
  run=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/plants.XXXXXX")
  # A copy that fails leaves a part of the binary in the run's directory: the directory goes ahead of the failure.
  cp "$CARGO_TARGET_DIR/debug/campaign" "$run/campaign" \
    || { rm -rf "$run"; fail "the copy of \`campaign\` into $run failed"; }
  deadline "${PLANTS_RUN_MINUTES}m" bash scripts/tool.sh plant-runner --campaign "$run/campaign" --workers "$workers" \
    "${work[@]}" "${selected[@]}" > "$EVIDENCE/runner.txt" 2> "$EVIDENCE/runner-err.txt" || code=$?
  rm -rf "$run"
  trap on_signal TERM INT
  printf '%s\n' "$code" > "$EVIDENCE/exit.txt"
  [ "$code" -ne 124 ] || fail "the plant runner reached its ${PLANTS_RUN_MINUTES}-minute deadline; see runner-err.txt"
  [ -f target/plants/score.json ] || fail "the plant runner exited $code and wrote no score; see runner-err.txt"
  # Where EVIDENCE is the score's own directory, the score stands in the evidence already.
  [ target/plants/score.json -ef "$EVIDENCE/score.json" ] || cp target/plants/score.json "$EVIDENCE/score.json"
  place=$(sed -n '/^work: /{s///p;q;}' "$EVIDENCE/runner-err.txt")
  reason=$(bash scripts/tool.sh plant-runner judge --score="$EVIDENCE/score.json" --work="$place" \
    --summary="$GITHUB_STEP_SUMMARY" --runner-exit="$code" --workers="$workers" "${selected[@]}") \
    || fail "the plant score is not credited: ${reason:-the judge read no score it could judge; see score.json}"
}

# Says whether the plant lane is due for the change from the merge base of $1 (by default origin/main) and HEAD to
# HEAD, and prints the lane command that covers it, each plant's name quoted for the shell. A changed file of
# PLANTS_STORE_FILES makes the whole store due. So does a changed path of fewer than four parts under
# verification/plants/, which the checkout holds or the change removed: a plant's files lie four parts deep, so
# such a path is the store's own or one directly under it and belongs to no plant. So does a file the checkout
# holds deeper in the store outside a plant's directory, and a file removed from a directory of the store that
# the checkout still holds without its record: the runner refuses such a store. A directory whose record the rule cannot read, as
# one that is no JSON or names no `files` and no `proof`, is no plant's directory to it, so a change there makes
# the whole store due and the lane's run shows the runner's refusal. A changed file under a plant's directory, one that
# a plant's record names in `files`, or the file that holds its proof makes that plant due. A record names its
# proof by test ID, and the runner reruns it in its record's `target`, else in the library: the proof's file is the one that
# `module_walk` of scripts/verify-receipts.py reaches for the ID's module path from that target's root, through
# each `mod` declaration and each `#[path]`, as the compiler looks a module up. A record without a `target` walks
# from the library's and the binary's roots. The root of a record's `target` is the one Cargo names: the tool
# `plant-runner roots` (scripts/tool.sh) starts `cargo metadata --no-deps` on the tree's manifest, with the Cargo
# of the toolchain STABLE names, and prints each test
# target of the crate with its root, in Git's spelling of the path, and whether the walk starts there: the root
# is a regular file inside the tree whose path resolves to itself. A changed
# root of a record's `target` makes its plant due, under the name Cargo gives it in the merge base as under the
# one it gives it in the checkout, and so does a change of the crate's manifest, which covers every key of a
# target's table. Where the walk starts at the root in one tree alone or in
# neither, every change under the crate makes that plant due, and the line says that Cargo names no root file:
# Cargo refused the merge base's manifest or listed other test targets alone,
# or the root is a link, lies behind one, lies outside the tree, or is a directory or absent. Where the tool
# gives no answer for the checkout, as with STABLE unset, a launcher or a Cargo that failed to start or a
# manifest Cargo refused, every changed path makes each plant with a `target` due. For a record whose
# walk starts at its target's root, the walk uses that root alone and reads files of the tree; a walk from the
# library's roots reads files of the crate, and a fault in the lookup of those roots
# ends the run for a record that walks from them. If the walk cannot resolve the proof in a tree, `place`
# returns `None` for that tree's
# proof file. A record with a `target` whose proof the walk resolves in neither tree is due for every change
# under the crate. The walk follows the first route to the proof's module regardless of `cfg` conditions. A change to a
# file on an alternate `cfg_attr` route makes the plant due only if another selection rule matches. For a test
# supplied through `include!`, the walk identifies the including module's file as the proof file. The lane
# extracts the merge base's links only within the crate's `src`. Where the change touches
# that crate, the proof's file is also the one the walk reaches in the merge base's tree, so a removed proof
# file makes its plant due, and so does a changed declaration that moves the proof's module to another file or
# cuts it off: the two trees then give the proof another file, and the line says which. A path of four parts
# or more in a directory of the store that the checkout no longer holds, as a removed plant's, makes nothing due.
# A moved file counts under both of its names.
plants_due() {
  local base=${1:-origin/main} cargo
  git rev-parse --verify --quiet "$base^{commit}" > /dev/null \
    || { echo "plants-due: $base names no commit" >&2; exit 2; }
  # The Cargo that names the roots is the pinned toolchain's, by the path rustup gives for STABLE. With STABLE
  # unset, or where rustup gives no such path, the path is empty and the tool answers for neither tree.
  cargo=$(rustup which --toolchain "${STABLE:-}" cargo 2> /dev/null) || cargo=
  python3 - "$base" "$cargo" "${PLANTS_STORE_FILES[@]}" <<'PY'
import importlib.util, io, json, os, shlex, subprocess, sys, tarfile, tempfile
from pathlib import Path

base, cargo, store_wide = sys.argv[1], sys.argv[2], sys.argv[3:]
changed = [os.fsdecode(path) for path in subprocess.run(["git", "diff", "--name-only", "--no-renames", "-z", f"{base}...HEAD"],
                                                        capture_output=True, check=True).stdout.split(b"\0")[:-1]]
root = Path("verification/plants")
store = {}
for path in sorted(root.glob("*/plant.json")):
    try:
        record = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError, RecursionError):
        continue
    if isinstance(record, dict) and isinstance(record.get("files"), list) and isinstance(record.get("proof"), str):
        store[path.parent.name] = record
spec = importlib.util.spec_from_file_location("verify_receipts", "scripts/verify-receipts.py")
receipts = importlib.util.module_from_spec(spec)
spec.loader.exec_module(receipts)
top, library = receipts.ROOT.resolve(), "crates/kestrike"


def named(tree):
    """Each test target of the crate in `tree` as Cargo names it, from the tool: its root and whether the walk starts there."""
    told = subprocess.run(["bash", "scripts/tool.sh", "plant-runner", "roots", f"--cargo={cargo}", str(tree), library],
                          stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, text=True, check=False)
    return json.loads(told.stdout) if told.returncode == 0 else None


def place(plant, tree, roots):
    """The proof's file in `tree`, and for a record with a `target` its root in `tree` and whether the walk starts there."""
    target, held = plant.get("target"), None
    root, sound = (roots or {}).get(target, (None, None if roots is None else False)) if isinstance(target, str) else (None, False)
    try:
        held = next((walked for source in ([tree / root] if sound else receipts.target_roots(tree / library))
                     if (walked := receipts.module_walk(source, plant["proof"].split("::")[:-1], tree if sound else tree / library))), None)
    except receipts.Unreadable: pass
    return held and held[0].relative_to(tree).as_posix(), root, sound


proofs = {name: [place(plant, top, roots)] for roots in [named(top)] for name, plant in store.items()}
# The merge-base walk can locate a proof whose file was deleted or whose module declaration changed. For changes
# under `library`, compare each proof's place with its place at the merge base. `moved` also flags a `target` that lacks a root.
moved = {}
if any(path.startswith(f"{library}/") for path in changed):
    held = subprocess.run(["git", "merge-base", base, "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
    packed = subprocess.run(["git", "archive", held, "--", library], capture_output=True, check=False)
    with tempfile.TemporaryDirectory() as before:
        if packed.returncode == 0:
            with tarfile.open(fileobj=io.BytesIO(packed.stdout)) as tree:
                tree.extractall(before, [entry for entry in tree if not entry.issym() or entry.name.startswith(f"{library}/src/")], **({"filter": "data"} if hasattr(tarfile, "data_filter") else {}))
        roots = named(Path(before).resolve())
        for name, plant in store.items():
            was, now = place(plant, Path(before).resolve(), roots), proofs[name][0]
            if plant.get("target") is not None and not (was[2] and now[2]):
                moved[name] = f"Cargo names no root file for the test target {json.dumps(plant['target'])}"
            elif was[0] != now[0] or plant.get("target") is not None and not now[0]:
                moved[name] = f"the proof's file was {was[0] or 'none'} and is {now[0] or 'none'}"
            proofs[name].append(was)
whole, due = [], {}
for path in changed:
    parts = Path(path).parts
    if (any(path.startswith(name) if name.endswith("/") else path == name for name in store_wide)
            or (parts[:2] == root.parts and len(parts) < 4)):
        whole.append(path)
    elif parts[:2] == root.parts and parts[2] in store:
        due.setdefault(parts[2], []).append(path)
    elif parts[:2] == root.parts and (Path(path).exists() or (root / parts[2]).is_dir()):
        whole.append(path)
    for name, plant in store.items():
        if path in plant["files"] or any(path in found[:2] for found in proofs[name]) or plant.get("target") is not None and (path == f"{library}/Cargo.toml" or proofs[name][0][2] is None):
            due.setdefault(name, []).append(path)
for name, change in moved.items():
    due.setdefault(name, [change])
for path in whole:
    print(f"due, the whole store: {path}")
for name in sorted(due):
    print(f"due, plant {name}: {', '.join(due[name])}")
if whole:
    print("run: bash scripts/rust-lane.sh plants")
elif due:
    print(f"run: bash scripts/rust-lane.sh plants {' '.join(shlex.quote(name) for name in sorted(due))}")
else:
    print(f"not due: {base}...HEAD changes no plant, no file a plant names, no file of the runner or its self-tests, "
          "and not Cargo.lock")
PY
}

report() {
  python3 - "$1" "$EVIDENCE" "${2:-}" >> "$GITHUB_STEP_SUMMARY" <<'EOF'
import json, os, re, subprocess, sys
from pathlib import Path

lane, evidence, module = sys.argv[1:4]
evidence = Path(evidence)


def load(name):
    try:
        return json.loads((evidence / name).read_text())
    except (OSError, ValueError):
        return None


failure = (evidence / "failure.txt").read_text().strip() if (evidence / "failure.txt").exists() else None
revision = subprocess.run(["git", "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip() or "unknown"
if lane == "rc11":
    result = load("report.json")
    if failure or result is None or not result.get("credited"):
        reason = failure or (result or {}).get("reason") or "the judgment did not run"
        print(f"### RC11 litmus oracle: red\n- revision {revision}\n- reason: {reason}")
        sys.exit()
    print("### RC11 litmus oracle: credited")
    print(f"- revision {revision}")
    for name, counts in sorted(result["tests"].items()):
        print(f"- {name}: {counts['outcome']} ({counts['positive']} positive, {counts['negative']} negative)")
    print("- finite C11/RC11 litmus evidence for the inventoried encodings only; the Rust translation, compiler "
          "and hardware obligations stay separate")
    pins = evidence / "pins.txt"
    if pins.exists():
        print(pins.read_text().rstrip())
    sys.exit()
if lane == "genmc":
    result = load("report.json")
    if failure or result is None or not result.get("credited"):
        reason = failure or (result or {}).get("reason") or "the judgment did not run"
        print(f"### GenMC {module} profile: red\n- revision {revision}\n- reason: {reason}")
        sys.exit()
    print(f"### GenMC {module} profile: credited")
    print(f"- revision {revision}")
    domain, credited = "PR domain: qualification cases, the credit cases and one-reader grace", "the pr records only"
    if module == "scheduled":
        domain, credited = "scheduled domain: the PR cases and two-reader grace", "the pr and scheduled records"
    print(f"- {domain}; this receipt credits {credited}")
    for name, case in sorted(result["cases"].items()):
        where = f" at {case['at']}" if "at" in case else ""
        print(f"- {name}: {case['result']}{where}, {case['executions']} complete executions")
    options = " ".join(json.loads(Path("verification/genmc/expected.json").read_text())["options"])
    print(f"- genmc {options}, no exploration bound or loop unrolling option; shims: genmc-std "
          "thread::spawn_f, JoinHandle::join and __VERIFIER_assert_fail")
    print("- finite RC11 evidence for these standalone cases under GenMC's experimental Rust frontend; the kernels "
          "include the production credit, grace and word modules by path with a no-op probe, the production "
          "ERA_TERMINAL value, static memory, the thread shims above and a transcription of the index and "
          "registration operations; no C++20 or hardware equivalence is claimed")
    pins = evidence / "pins.txt"
    if pins.exists():
        print(pins.read_text().rstrip())
    sys.exit()
if lane == "kani":
    result = load("report.json")
    if failure or result is None or not result.get("credited"):
        reason = failure or (result or {}).get("reason") or "the judgment did not run"
        print(f"### Kani {module} profile: red\n- revision {revision}\n- reason: {reason}")
        sys.exit()
    print(f"### Kani {module} profile: credited")
    print(f"- revision {revision}")
    domain = "PR domain: the harnesses a manual dispatch runs"
    if module == "scheduled":
        domain = ("scheduled domain: every harness verification/kani/expected.json declares, at its stated bounds; "
                  "the declared gaps are checked by layout_tests and grant_tests")
    credited = "the pr and scheduled records" if module == "scheduled" else "the pr records only"
    print(f"- {domain}; this receipt credits {credited}")
    harnesses = result["harnesses"]
    print(f"- {len(harnesses)} harnesses, {sum(h['checks'] for h in harnesses.values())} checks, "
          f"{sum(h['covers'] for h in harnesses.values())} covers satisfied, "
          f"{sum(h['seconds'] for h in harnesses.values()):.0f} s of verification")
    for name, counts in sorted(harnesses.items(), key=lambda item: -item[1]["seconds"])[:10]:
        print(f"- {name}: {counts['checks']} checks, {counts['covers']} covers, {counts['seconds']:.1f} s")
    print("- bit-precise bounded proofs of each harness's stated domain under Kani's default checks; the "
          "reciprocal proof covers dividends below 2^24 and geometry_tests checks the exactness bound for every span")
    pins = evidence / "pins.txt"
    if pins.exists():
        print(pins.read_text().rstrip())
    sys.exit()
if lane == "verus":
    result = load("report.json")
    if failure or result is None or not result.get("credited"):
        reason = failure or (result or {}).get("reason") or "the judgment did not run"
        print(f"### Verus proofs: red\n- revision {revision}\n- reason: {reason}")
        sys.exit()
    print("### Verus proofs: credited")
    print(f"- revision {revision}")
    print(f"- {result['results']['verified']} items verified; {', '.join(result['results']['items'])}")
    pins = evidence / "pins.txt"
    if pins.exists():
        print(pins.read_text().rstrip())
    sys.exit()
if lane == "tlc":
    result = load("report.json")
    if failure or result is None or not result.get("credited"):
        reason = failure or (result or {}).get("reason") or "the judgment did not run"
        print(f"### TLC {module} profile: red\n- revision {revision}\n- reason: {reason}")
        sys.exit()
    credited = "the pr and scheduled records" if module == "scheduled" else "the pr records only"
    print(f"### TLC {module} profile: credited")
    print(f"- revision {revision}; this receipt credits {credited}")
    for name, case in sorted(result["cases"].items()):
        mode = ", final liveness" if case["liveness"] else ""
        print(f"- {name}: {case['distinct']} distinct states in {case['seconds']} s{mode}")
    unreached = result.get("unreached", {})
    for model, spans in sorted(unreached.items()):
        if isinstance(spans, str):
            print(f"- {model}: unreached spans unread: {spans}")
        elif isinstance(spans, list):
            for span in spans:
                print(f"- {model}: unreached span of {span['section']} at {span['at']}: `{span['text']}`")
    if unreached and all(spans == [] for spans in unreached.values()):
        read = result.get("unreached_read", {})
        print(f"- no listed span is unreached: {read.get('cases')} cases and {read.get('span_lines')} span lines read")
    print("- finite instances at the bounds each configuration states; no refinement mapping to the implementation")
    pins = evidence / "pins.txt"
    if pins.exists():
        print(pins.read_text().rstrip())
    sys.exit()
if lane == "quint":
    result = load("report.json")
    if failure or result is None or not result.get("credited"):
        reason = failure or (result or {}).get("reason") or "the judgment did not run"
        print(f"### Quint models: red\n- revision {revision}\n- reason: {reason}")
        sys.exit()
    cases = result["cases"]
    print("### Quint models: credited")
    print(f"- revision {revision}")
    for name, case in sorted(cases.items()):
        if "blocked" in case:
            print(f"- {name}: withheld at {case['blocked']}; no credit")
        if case["command"] == "typecheck":
            print(f"- {name}: the model typechecks")
        elif case["command"] == "replay" and "longest" not in case:
            print(f"- {name}: core replay, {case['traces']} traces, {case['actions']} actions, every decision matched")
        elif case["command"] == "replay":
            print(f"- {name}: implementation replay, separate from the model results: {case['traces']} Connect traces, "
                  f"{case['actions']} actions, longest {case['longest']}, every action reached, every projected state matched")
        elif "traces" in case:
            lengths = case["lengths"]
            print(f"- {name}: {case['traces']} traces of {lengths['min']} to {lengths['max']} states; "
                  f"{sum(1 for hit in case['witnessed'].values() if hit)} of {len(case['witnessed'])} witnesses seen")
        else:
            shape = f"; counterexample of {case['trace']} states" if "trace" in case else ""
            loop = f", loop {case['lasso'][0]} to {case['lasso'][1]}" if "lasso" in case else ""
            depth = f", depth {case['depth']}" if case["depth"] is not None else ""
            print(f"- {name}: {case['distinct']} distinct states{depth}{shape}{loop}, {case['seconds']} s")
    print("- model results: finite checks at the stated constants, whose guarantees cover this model instance; the "
          "Connect replay reports implementation agreement over its generated traces")
    pins = evidence / "pins.txt"
    if pins.exists():
        print(pins.read_text().rstrip())
    sys.exit()
listed = subprocess.run(["bash", "scripts/tool.sh", "select-tests", "inventory"], capture_output=True, text=True)
if listed.returncode != 0:
    reason = (listed.stderr.splitlines() or [f"exit {listed.returncode}"])[-1]
    print(f"### {lane}: red\n- revision {revision}\n- reason: {failure or 'the declared inventory was not read: ' + reason}")
    sys.exit(1)
inventory = json.loads(listed.stdout)
if lane in ("fuzz", "fuzz-smoke"):
    title = "Frame, campaign and parser fuzz" + (" smoke" if lane == "fuzz-smoke" else "")
    seconds = {row["target"]: row["seconds"] for row in inventory["qualified"][lane]["rows"]}
    result = load("fuzz.json") or {}
    if failure or result.get("runs", 0) <= result.get("seeds", 0) + 1 or "campaign" not in result \
            or set(result.get("parsers", {})) != {"record", "wire"}:
        print(f"### {title}: red\n- revision {revision}\n- reason: {failure or 'the run did not finish'}")
        sys.exit()
    fuzz = subprocess.run(["cargo", f"+{os.environ['STABLE']}", "fuzz", "--version"],
                          capture_output=True, text=True).stdout.strip()
    print(f"### {title}: passed")
    print(f"- revision {revision}")
    print(f"- {fuzz}, sanitizer address, {result['seeds']} seed files, {seconds['frame']} s requested, "
          f"{result['runs']} executions in {result['seconds']} s")
    print("- claims robustness only: parse never panics and accepted frames re-encode")
    campaign = result["campaign"]
    print(f"- campaign: instrumented worker, {campaign['seeds']} seeds each passed, wrong-byte control audited "
          f"before its abort, {campaign['runs']} runs in {campaign['seconds']} s, none failed, "
          f"{campaign['nonseed_pass']} generated passes")
    for name, parser in sorted(result["parsers"].items()):
        print(f"- {name}: instrumented worker, {parser['seeds']} seeds each passed, {parser['runs']} runs in "
              f"{parser['seconds']} s, none failed, {parser['nonseed_pass']} generated passes; the real path "
              "against its literal reference")
    sys.exit()

title = {"loom": f"Loom {module}", "miri": "Miri ownership corpus", "sweep": "Miri weak-memory sweep",
         "long-run": "Long-run gate", "campaigns": "Worker campaigns", "search": "ServeCore search, pull-request bound",
         "search-nightly": "ServeCore search, nightly bounds", "asan": "Address-sanitized library tests",
         "qemu": "Guest binder in a disposable QEMU guest", "isa-x86-64": "x86-64 architecture qualification",
         "isa-aarch64": "AArch64 architecture qualification"}.get(lane, "Workspace suite")
report = load("report.json")
if report is None:
    selection = load("selection.json")
    verdict = selection["verdict"] if selection else "not reached"
    reason = failure or (selection or {}).get("reason") or "the run was not judged"
    print(f"### {title}: red\n- revision {revision}\n- listing {verdict}; run not judged; reason: {reason}")
    sys.exit()
# A refused judgment exits through the ERR trap, so failure.txt accompanies every refused report and the
# heading keeps that verdict; a failure after a credited report, a Miri control's, makes the lane red. The verdict
# is the selection report's; the credit step's line states the obligations' credit.
failed_after_credit = failure is not None and report["verdict"] == "credited"
heading = "red" if failed_after_credit else f"selection {report['verdict']}"
print(f"### {title}: {heading}")
print(f"- revision {revision}; census baseline {report['baseline']}")
if failed_after_credit:
    print(f"- reason: {failure}")
targets = report["targets"]
if lane == "loom":
    counts = targets.get(module, {})
    # The module's sources stand in the one crate whose ordinary targets include its declared target.
    target = inventory["loom"][module]["target"]
    crates = [crate for crate, declared in inventory["ordinary"].items() if target in declared["targets"]]
    if len(crates) != 1:
        raise ValueError(f"expected one crate for Loom {module}'s target {target}, found {len(crates)}")
    tree = Path("crates") / crates[0] / "src"
    sources = [path.read_text() for path in tree.rglob(f"{module}.rs")]
    # Inline models have no module-named file; take only their block, not sibling models' bounds.
    inline = re.compile(rf"(?ms)^(?P<indent>[ \t]*)mod {re.escape(module)} \{{\n.*?^(?P=indent)\}}")
    for path in tree.rglob("*.rs"):
        sources.extend(match.group() for match in inline.finditer(path.read_text()))
    if len(sources) != 1:
        raise ValueError(f"expected one source for Loom {module}, found {len(sources)}")
    source = sources[0]
    constant = re.search(r"const PREEMPTION_BOUND: usize = (\d+);", source)

    def calls(name, index):
        values = []
        for match in re.finditer(rf"(?<![\w:]){name}\(", source):
            if source[max(0, match.start() - 3):match.start()] == "fn ":
                continue
            depth, start, args = 1, match.end(), []
            for at in range(match.end(), len(source)):
                char = source[at]
                if char in "([{":
                    depth += 1
                elif char in ")]}":
                    depth -= 1
                if depth == 1 and char == "," or depth == 0:
                    args.append(source[start:at].strip())
                    start = at + 1
                if depth == 0:
                    break
            if len(args) > index:
                values.append(args[index])
        return values

    bounds = {}
    for found in re.finditer(r"preemption_bound = Some\((\w+)\)", source):
        value = found.group(1)
        if value == "PREEMPTION_BOUND" and constant:
            value = constant.group(1)
        if value.isdigit():
            bounds[value] = bounds.get(value, 0) + 1
            continue
        helper = list(re.finditer(r"fn (\w+)\(([^)]*)\)", source[:found.start()]))[-1]
        params = [p.split(":")[0].strip() for p in helper.group(2).split(",")]
        for argument in calls(helper.group(1), params.index(value)):
            bounds[argument] = bounds.get(argument, 0) + 1
    unbounded = source.count("loom::model(")
    if unbounded:
        bounds["unbounded (loom::model)"] = unbounded
    stated = ", ".join(f"{bound} at {count} sites" for bound, count in sorted(bounds.items()))
    fences = inventory["loom"][module]["ignored"]
    print(f"- loom {os.environ['LOOM']}, LOOM_* cleared, preemption bounds: {stated}")
    print(f"- {counts.get('listed', 0)} listed, {counts.get('executed', 0)} executed, "
          f"{counts.get('observed_ignored', 0)} ignored")
    print(f"- excluded fence controls: {', '.join(fences) if fences else 'none'}")
    print("- covers the shimmed model only")
elif lane == "sweep":
    declared = inventory["miri_sweep"]
    counts = targets.get(inventory["miri"]["target"], {})
    print(f"- {counts.get('executed', 0)} executions: {len(declared['tests'])} kernels over seeds 0..{declared['seeds']} "
          "under -Zmiri-many-seeds with default weak-memory emulation and preemption")
    print(f"- kernels: {', '.join(f'`{name}`' for name in declared['tests'])}")
    print("- seeds are samples of schedules and weak-memory outcomes; SC-fence weakening evidence belongs to the "
          "RC11 lanes, and the publication bracket's physical clock sample lies outside these kernels")
    print("- open in this lane: removing the sequence bracket's Release fence went undetected over all 64 seeds")
    pins = evidence / "pins.txt"
    if pins.exists():
        print(pins.read_text().rstrip())
elif lane in inventory["qualified"]:
    declared = inventory["qualified"][lane]
    counts = targets.get(declared["target"], {})
    side = "among the ignored cases of" if declared["ignored"] else "in"
    print(f"- {counts.get('executed', 0)} of {sum(len(row['tests']) for row in declared['rows'])} selected cases executed "
          f"by exact ID {side} {declared['target']}, {counts.get('filtered', 0)} filtered out")
    for row in report.get("rows") or [{**row, "credited": False, "reasons": ["the run was not judged"]} for row in declared["rows"]]:
        print(f"- row {row['id']} ({row['kind']}): " + ("credited" if row["credited"] else f"blocked: {'; '.join(row['reasons'])}"))
    patterns = [pattern for row in declared["rows"] for pattern in [*row.get("witnesses", []), *([row["bound"]] if "bound" in row else [])]]
    run = evidence / "run.txt"
    for line in run.read_text(errors="replace").splitlines() if run.exists() else []:
        if any(re.search(pattern, line.strip()) for pattern in patterns):
            print(f"- {line.strip()}")
    if lane.startswith("isa-"):
        print("- test-build execution counts on this host's CPU: each kernel's count and detected predicate in its witness line; "
              "release-build code and other CPUs are outside its evidence")
    if lane == "long-run":
        print("- fixed manifests under the workspace dev profile: the gate's seed and root in its churn and mixed lines, the "
              "scaled seeds and geometries, the warm and slot-reuse cycles' seeds, the fleet's roots and the suffix trees in their rows; other seeds, roots, geometries and trees are outside its evidence")
    pins = evidence / "pins.txt"
    if pins.exists():
        print(pins.read_text().rstrip())
elif lane == "asan":
    envelope = load("qualified.json") or {}
    for target, counts in sorted(targets.items()):
        executed_modules = counts.get("witnesses", {}).get("executed_modules") or {}
        modules = ", ".join(f"{module} {count}" for module, count in sorted(executed_modules.items()))
        controls = ", ".join(f"`{name}`" for name in counts.get("witnesses", {}).get("controls", []))
        print(f"- {target}: {counts.get('executed', 0)} executed, {counts.get('observed_ignored', 0)} ignored; "
              f"controls {controls or 'none'}; attributed per module: {modules or 'none'}")
    print(f"- attempt {envelope.get('attempt')}; target {envelope.get('target')}; sanitizer {envelope.get('sanitizer')}; "
          f"rustflags `{envelope.get('rustflags')}`")
    print(f"- generated {envelope.get('generated')}; header digest {envelope.get('header_digest')}; "
          f"generator digest {envelope.get('generator_digest')}; generator {envelope.get('generator')}")
    native = envelope.get("native") or {}
    runtime = envelope.get("runtime") or {}
    print(f"- native compilers {native.get('compilers')}; configure {native.get('configure')}; archives {native.get('archives')}")
    print(f"- sanitizer runtime {runtime.get('archive')} sha256 {runtime.get('sha256')}; {runtime.get('rustc')}; LLVM {runtime.get('llvm')}")
    deadlines, measured = envelope.get("deadlines") or {}, envelope.get("measured") or {}
    print(f"- deadlines: build {deadlines.get('build_minutes')}m, at least {deadlines.get('build_factor')} times the measured "
          f"{measured.get('build_seconds')} s; run {deadlines.get('run_minutes')}m, at least {deadlines.get('run_factor')} times the "
          f"measured {measured.get('run_seconds')} s; measured peak {measured.get('peak_rss_mib')} MiB under "
          f"{measured.get('cpus')} CPUs and {measured.get('memory_mib')} MiB on {measured.get('date')}")
    print("- leak detection off; covers the sanitized Rust and native code of both library test binaries on this host alone")
    pins = evidence / "pins.txt"
    if pins.exists():
        print(pins.read_text().rstrip())
elif lane == "qemu":
    envelope, guest = load("qualified.json") or {}, load("guest.json") or {}
    declared = inventory["qemu"]
    counts = targets.get(declared["target"], {})
    print(f"- {counts.get('executed', 0)} of {len(declared['tests'])} guest cases executed by exact ID among the ignored cases of "
          f"{declared['target']}, {counts.get('filtered', 0)} filtered out; {', '.join(f'`{name}`' for name in declared['tests'])}")
    print(f"- guest outcome {guest.get('outcome')}; reports {guest.get('reports')}; ready {guest.get('ready')}; "
          f"guest exit {guest.get('guest_exit')}, QEMU exit {guest.get('qemu_exit')} in {guest.get('seconds')} s")
    identity = guest.get("identity") or {}
    print(f"- identity: volume {identity.get('volume')}, instance {identity.get('instance')}, model {identity.get('model')}, "
          f"pci {identity.get('pci')}; {guest.get('qemu_version')}")
    inputs = guest.get("inputs") or {}
    print("- inputs: " + "; ".join(f"{name} {(inputs.get(name) or {}).get('sha256')}" for name in ("qemu", "kernel", "initrd")))
    bounds, backing, cleanup = guest.get("bounds") or {}, guest.get("backing") or {}, guest.get("cleanup") or {}
    argv = guest.get("argv") or []
    iommu = [word for word in argv if "iommu" in word]
    print(f"- bounds {bounds}; backing {backing.get('bytes')} bytes, removed {cleanup.get('backing_removed')}; "
          f"IOMMU settings {iommu or 'absent'}")
    artifact, host = envelope.get("artifact") or {}, envelope.get("host") or {}
    print(f"- attempt {envelope.get('attempt')}; artifact {artifact.get('generated')} target {artifact.get('target')} "
          f"header digest {artifact.get('header_digest')} generator digest {artifact.get('generator_digest')} "
          f"archives {artifact.get('archives')} install {artifact.get('install')} from {artifact.get('source')}")
    print(f"- host {host.get('kernel')} {host.get('machine')} accel {host.get('accel')}; inputs file {(envelope.get('inputs') or {}).get('sha256')}")
    deadlines, measured = envelope.get("deadlines") or {}, envelope.get("measured") or {}
    members = sum(case["deadline_seconds"] + declared.get("member_drain_seconds", 0) for case in declared.get("namespace_cases", []))
    print(f"- deadlines: handshake {deadlines.get('handshake_minutes')}m, at least {deadlines.get('handshake_factor')} times the measured "
          f"{measured.get('handshake_seconds')} s; run {deadlines.get('run_minutes')}m, at least {deadlines.get('run_factor')} times the "
          f"measured {measured.get('run_seconds')} s plus the namespace members' {members} s; measured peak {measured.get('peak_rss_mib')} MiB under "
          f"{measured.get('cpus')} CPUs and {measured.get('memory_mib')} MiB on {measured.get('date')}")
    print("- covers the binder over the guest's emulated controller behind its IOMMU; physical DMA and containment stay with the hardware lanes")
    pins = evidence / "pins.txt"
    if pins.exists():
        print(pins.read_text().rstrip())
elif lane == "miri":
    declared = inventory["miri"]
    counts = targets.get(declared["target"], {})
    print(f"- {counts.get('executed', 0)} of {len(declared['tests'])} selected IDs executed at seed 0 on one test thread; "
          f"{counts.get('interpreter_ignored', 0)} interpreter ignores reconciled against the registry")
    print(f"- IDs: {', '.join(f'`{name}`' for name in declared['tests'])}")
    controls = evidence / "controls.txt"
    for row in controls.read_text().splitlines() if controls.exists() else []:
        test, code, diagnostic = (row.split("\t") + ["", ""])[:3]
        print(f"- control `{test}`: exit {code}, diagnostic {diagnostic}")
    print("- detectors: Stacked Borrows aliasing (the default model), data races, weak memory and leaks, "
          "all at their defaults, with isolation enabled; no detector is disabled")
    print("- limit: one sampled schedule at seed 0; weak-memory emulation bounds store buffers and is incomplete, "
          "so an SC-fence weakening can go undetected")
    print("- limit: integer-to-pointer casts are accepted without warning across the run; the heap test platform's "
          "unmap pointer, rebuilt from a stored address, is the known site, and strict-provenance "
          "compatibility is unestablished")
    print("- covers interpreted heap and simulated-device paths only")
    print("- pins; the native pins are build-time inputs, not interpreted coverage:")
    pins = evidence / "pins.txt"
    if pins.exists():
        print(pins.read_text().rstrip())
else:
    per_crate = {}
    for crate, declared in inventory["ordinary"].items():
        per_crate[crate] = sum(targets.get(t, {}).get("observed_ignored", 0) for t in declared["targets"])
    executed = sum(t.get("executed", 0) for t in targets.values())
    ignored = ", ".join(f"{count} {crate}" for crate, count in per_crate.items())
    print(f"- {executed} executed; ignored per crate: {ignored}")
    for target, counts in sorted(targets.items()):
        executed_modules = counts.get("witnesses", {}).get("executed_modules")
        if executed_modules:
            modules = ", ".join(f"{module} {count}" for module, count in sorted(executed_modules.items()))
            print(f"- {target} witnesses: {len(counts['witnesses']['controls'])} "
                  f"required controls executed; tests executed per required module: {modules}")
    pins = evidence / "pins.txt"
    if pins.exists():
        print(pins.read_text().rstrip())
if report["reason"]:
    print(f"- reason: {report['reason']}")
EOF
}

# The check behind the dispatch rereads the starting directory's Cargo.lock by LOCK_PATH, so it finds the file
# even where the lane changed directory. The `.` behind `pwd -P` keeps a directory name's trailing newlines,
# which command substitution strips.
LOCK_PATH=
LOCK_DIGEST=
if [ -f Cargo.lock ] && [ ! -L Cargo.lock ]; then
  LOCK_PATH=$(pwd -P && printf .)
  LOCK_PATH=${LOCK_PATH%$'\n.'}/Cargo.lock
  LOCK_DIGEST=$(sha256sum < "$LOCK_PATH") && [ -n "$LOCK_DIGEST" ] \
    || fail "sha256sum cannot read Cargo.lock at the lane's start"
fi

case "${1:-}" in
  toolchains) step toolchains toolchains ;;
  preflight) preflight ;;
  workspace) workspace ;;
  long-run | campaigns | search | search-nightly) qualified "$1" ;;
  isa-x86-64 | isa-aarch64) isa "$1" ;;
  loom) loom "${2:?usage: rust-lane.sh loom MODULE}" ;;
  miri) miri ;;
  asan) asan ;;
  tsan) tsan ;;
  litmus) litmus ;;
  qemu) qemu ;;
  sweep) miri_sweep ;;
  herdtools) step herdtools herdtools ;;
  rc11) rc11 ;;
  verus) verus ;;
  genmc) genmc "${2:?usage: rust-lane.sh genmc pr|scheduled [CASE...]}" "${@:3}" ;;
  kani) kani "${2:?usage: rust-lane.sh kani pr|scheduled}" ;;
  kani-compare) shift; kani_compare "$@" ;;
  kani-toolchain) kani_toolchain ;;
  tlctools) step tlctools tlc_tools ;;
  tlc) tlc "${2:?usage: rust-lane.sh tlc pr|scheduled}" ;;
  quinttools) step quinttools quint_tools ;;
  quint) quint "${2:-}" ;;
  fuzz | fuzz-smoke) fuzz "$1" ;;
  quarantine) quarantine ;;
  hardware) hardware ;;
  fis) fis ;;
  barriers) barriers ;;
  plants) shift; plants "$@" ;;
  plants-due) plants_due "${2:-}" ;;
  tag-compare-x86-64 | tag-compare-aarch64) tag_compare "$1" ;;
  summary)
    case "${2:-}" in
      workspace | long-run | campaigns | search | search-nightly | isa-x86-64 | isa-aarch64 | fuzz | fuzz-smoke | miri | asan | qemu | sweep | rc11 | verus | quint) report "$2" ;;
      genmc) report genmc "${3:?usage: rust-lane.sh summary genmc PROFILE}" ;;
      kani) report kani "${3:?usage: rust-lane.sh summary kani PROFILE}" ;;
      tlc) report tlc "${3:?usage: rust-lane.sh summary tlc PROFILE}" ;;
      loom) report loom "${3:?usage: rust-lane.sh summary loom MODULE}" ;;
      *) echo "usage: rust-lane.sh summary workspace|long-run|campaigns|search|search-nightly|isa-x86-64|isa-aarch64|fuzz|fuzz-smoke|miri|asan|qemu|sweep|rc11|verus|quint|genmc PROFILE|kani PROFILE|tlc PROFILE|loom MODULE" >&2; exit 2 ;;
    esac ;;
  *)
    echo "usage: rust-lane.sh toolchains|preflight|workspace|long-run|campaigns|search|search-nightly|isa-x86-64|isa-aarch64|loom MODULE|miri|asan|tsan|litmus|qemu|sweep|herdtools|rc11|verus|genmc PROFILE [CASE...]|kani PROFILE|tlctools|tlc PROFILE|quinttools|quint [0|1|join]|fuzz|fuzz-smoke|quarantine|hardware|fis|barriers|plants [ID...]|plants-due [BASE]|tag-compare-x86-64|tag-compare-aarch64|summary LANE" >&2
    exit 2 ;;
esac

lock_check
