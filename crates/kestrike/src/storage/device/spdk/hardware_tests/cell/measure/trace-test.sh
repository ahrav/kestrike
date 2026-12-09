#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
unset LD_PRELOAD LD_AUDIT
umask 077

case_name=storage::device::spdk::hardware_tests::cell::measure::measure
fail() { printf 'measure trace: %s\n' "$*" >&2; exit 1; }
[[ $# == 3 ]] || fail 'usage: trace-test.sh MEASURE_EXE EVIDENCE_DIR TIMEOUT'
exe=$(realpath -e -- "$1")
checkout=$(git rev-parse --show-toplevel)
top=$(realpath -e -- "${KESTRIKE_CELL_TOP:?}")
parent=$(realpath -e -- "$2")
for root in "$checkout" "$top"; do
    [[ $parent/ != "$root/"* ]] || fail 'evidence must stand outside both source trees'
done
out=$(mktemp -d "$parent/measure-trace.XXXXXXXX")
printf '%s\n' "$out"

hash_trees() {
    local root
    for root in "$checkout" "$top"; do
        tar -C "$root" --sort=name --numeric-owner \
            --atime-preserve=system --exclude='./.git' -cf - . | sha256sum || return
    done
}

snapshot() {
    local fd target
    for fd in /proc/"$1"/fd/[0-9]*; do
        target=$(readlink -- "$fd") || return 1
        printf '%s %s\n' "${fd##*/}" "$target" || return 1
    done
}

observe_start() {
    local pid=${1##*.} owner
    [[ ! -e $out/child.$pid ]] || return 0
    [[ $(readlink -- "/proc/$pid/exe" 2>/dev/null) == '/memfd:cell-tools (deleted)' ]] || return 0
    owner=$(awk '$1 == "State:" {state=$2} $1 == "PPid:" {parent=$2} END {if (state == "t" && parent > 1) print parent}' \
        "/proc/$pid/status" 2>/dev/null) || return 0
    [[ -n $owner ]] || return 0
    [[ $(readlink -- "/proc/$owner/exe" 2>/dev/null) == "$exe" ]] || return 0
    if snapshot "$pid" > "$out/child.$pid.tmp" 2>/dev/null &&
        snapshot "$owner" > "$out/parent.$pid.tmp" 2>/dev/null &&
        grep -q '^State:[[:blank:]]*t[[:blank:]]' "/proc/$pid/status" 2>/dev/null; then
        mv -- "$out/parent.$pid.tmp" "$out/parent.$pid"
        mv -- "$out/child.$pid.tmp" "$out/child.$pid"
    fi
}

hash_trees > "$out/before.sha256"
sha256sum -- "$exe" "${KESTRIKE_CELL_TOOLS:?}" > "$out/executables.sha256"
mapfile -t identities < <(cut -d ' ' -f1 "$out/executables.sha256")
commit=$(git rev-parse HEAD)
# The exec-exit stop holds the new image before its first instruction.
timeout --kill-after=10s "$3" strace --kill-on-exit --seccomp-bpf -ff -s 4096 \
    -e trace=socket,socketpair,execve,execveat,close_range \
    -e inject=execve:delay_exit=2s -o "$out/trace" -- \
    "$exe" --exact "$case_name" --ignored --nocapture --test-threads=1 \
    < /dev/null > "$out/stdout" 2> "$out/stderr" &
traced=$!
printf '%s\n' "$traced" > "$out/trace.pid"
while kill -0 "$traced" 2>/dev/null; do
    for log in "$out"/trace.[0-9]*; do
        if [[ -f $log ]]; then observe_start "$log"; fi
    done
    sleep 0.1
done
status=0
wait "$traced" || status=$?
printf '%s\n' "$status" > "$out/exit"
hash_trees > "$out/after.sha256"
cmp "$out/before.sha256" "$out/after.sha256" || fail 'a source tree changed'
[[ $status == 0 ]] || fail "measure or tracer exited $status"
sed -n 's/^RECORD //p' "$out/stdout" |
    jq -se --arg commit "$commit" --arg exe "${identities[0]}" --arg tools "${identities[1]}" '
        length == 1 and (.[0] |
            .commit == $commit and .executable_sha256 == $exe and .tools_sha256 == $tools and
            .cut == null and .judge == null and .teardown == null and .release == null and
            .kernel_read == "ok" and .limit == null and .unstopped == null and
            any(.opens[]; (.open == "cold" or .open == "warm") and (.session | type == "number")))
    ' > /dev/null || fail 'the record does not show a complete attached run of these executables'

if grep -H -E '^(socket|socketpair)\(' "$out"/trace.[0-9]* > "$out/socket-calls"; then
    fail 'observed socket creation attempt; see socket-calls'
else
    [[ $? == 1 ]] || fail 'could not read the socket trace'
fi
execs=$(awk '/^execve(at)?\(/ {n++} END {print n+0}' "$out"/trace.[0-9]*)
[[ $execs == 3 ]] || fail "expected the measure image and two tool execs; found $execs"
for verb in measure-tape measure-judge; do
    matched=()
    for log in "$out"/trace.[0-9]*; do
        if grep -Eq '^execve\("/proc/self/fd/[0-9]+", \["/proc/self/fd/[0-9]+", "[^"]*", "'"$verb"'", .*\) += 0( \(DELAYED\))?$' "$log"; then
            matched+=("$log")
        fi
    done
    [[ ${#matched[@]} == 1 ]] || fail "missing or ambiguous successful exec of $verb"
    pid=${matched[0]##*.}
    [[ -s $out/child.$pid && -s $out/parent.$pid ]] || fail "no complete census for $verb"
    [[ $(cut -d ' ' -f1 "$out/child.$pid") == $'0\n1\n2' ]] || fail "$verb inherited extra descriptors"
    if [[ $verb == measure-judge ]]; then
        if grep -Eq '^[0-9]+ socket:\[' "$out/parent.$pid"; then
            fail 'the measure process held a socket after attach'
        else
            [[ $? == 1 ]] || fail 'could not read the post-attach census'
        fi
    fi
done
printf 'measure trace passed\n'
