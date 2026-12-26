//! The POSIX `sh` programs that stand in for `cargo` and `git`.
//!
//! The `cargo` stand-in creates `started` in the state directory as it starts, answers `-vV` and
//! `mutants --version` from the plan directory, records every other
//! call in `calls` and answers a listing or a run with the files the plan holds for its shard: `list`,
//! `outcomes` and `at-hang`, with the suffix `-K-N` under `--shard K/N`. A call record is a sequence of fields,
//! each ended by a NUL byte: `call`, the argument count, the arguments, the working directory, then for each
//! name of [`RECORDED`] and for the `--in-diff` file's digest, the configuration's digest and the
//! `Cargo.lock` text, `S` and the value when it is set and `U` when it is not. While `record_sigign` is in
//! the state directory, each stand-in appends its `SigIgn:` line to `sigign` as it starts.
//!
//! A hanging `cargo` stand-in starts a `setsid` sleeper and waits on an idle child that polls
//! `/proc/<stand-in>` every 0.2 s and ends once that entry is gone. On SIGTERM the stand-in signals
//! the sleeper only where `/proc/<sleeper>/stat` names the stand-in as the parent of a process that is
//! still alive. The PID continues to identify the sleeper until the stand-in reaps it, including when
//! the stand-in sends the signal.

/// The variables a call record holds, in its order.
pub const RECORDED: [&str; 9] = [
    "CARGO_TARGET_DIR",
    "CARGO_BUILD_BUILD_DIR",
    "RUSTUP_TOOLCHAIN",
    "CARGO_PROFILE_DEV_OPT_LEVEL",
    "CARGO_PROFILE_DEV_DEBUG",
    "RUSTFLAGS",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "CARGO_BUILD_JOBS",
];

/// The argument of every sleeper the stand-ins start, which names it in `/proc/<pid>/cmdline`.
pub const SLEEPER: &str = "600.125";

pub const CARGO: &str = r#"#!/bin/sh
state=$FAKE_STATE
plan=$state/plan
if [ -e "$state/record_sigign" ]; then grep '^SigIgn:' "/proc/$$/status" >> "$state/sigign"; fi
sleeper=600.125
publish() { printf '%s' "$2" > "$state/$1.tmp" && mv "$state/$1.tmp" "$state/$1"; }
: >> "$state/started"
if [ "$#" -eq 1 ] && [ "$1" = -vV ]; then
  printf 'cargo 1.99.0 (5f94df478 2026-08-27)\nrelease: 1.99.0\nhost: %s\n' "$(cat "$plan/host")"
  exit 0
fi
if [ "$#" -eq 2 ] && [ "$1" = mutants ] && [ "$2" = --version ]; then
  if [ -e "$plan/absent" ]; then
    echo 'error: no such command: `mutants`' >&2
    exit 101
  fi
  printf 'cargo-mutants %s\n' "$(cat "$plan/version")"
  exit 0
fi
value() {
  flag=$1
  shift
  while [ "$#" -gt 1 ]; do
    if [ "$1" = "$flag" ]; then
      printf '%s' "$2"
      return 0
    fi
    shift
  done
  return 1
}
listing=no
for arg; do
  if [ "$arg" = --list ]; then listing=yes; fi
done
suffix=
if shard=$(value --shard "$@"); then suffix="-${shard%%/*}-${shard#*/}"; fi
record=$state/record.tmp
: > "$record"
field() { printf '%s\0' "$1" >> "$record"; }
field call
field "$#"
for arg; do field "$arg"; done
field "$(pwd -P)"
for name in CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR RUSTUP_TOOLCHAIN CARGO_PROFILE_DEV_OPT_LEVEL \
  CARGO_PROFILE_DEV_DEBUG RUSTFLAGS CARGO_HOME RUSTUP_HOME CARGO_BUILD_JOBS; do
  if eval "[ \"\${$name+set}\" = set ]"; then eval "field \"S\$$name\""; else field U; fi
done
digest() {
  if [ -f "$1" ]; then field "S$(sha256sum < "$1" | cut -c1-64)"; else field U; fi
}
if diff=$(value --in-diff "$@"); then digest "$diff"; else field U; fi
digest .cargo/mutants.toml
if [ -f Cargo.lock ]; then { printf S; cat Cargo.lock; printf '\0'; } >> "$record"; else field U; fi
cat "$record" >> "$state/calls"
rm -f "$record"
terminate() {
  if [ -e "$plan/hold" ]; then
    publish terminating 15
    i=0
    while [ "$i" -lt 50 ] && [ ! -e "$state/release" ]; do
      sleep 0.1
      i=$((i + 1))
    done
  fi
  if read -r held_id held_name held_state held_parent held_rest < "/proc/$grandchild/stat" &&
    [ "$held_state" != Z ] && [ "$held_parent" = "$$" ]; then kill "$grandchild"; fi 2>/dev/null
  wait "$grandchild"
  publish terminated 15
  exit 1
}
hang() {
  setsid sleep "$sleeper" &
  grandchild=$!
  sh -c 'while [ -d "/proc/$1" ]; do sleep 0.2; done' sh "$$" &
  idle=$!
  trap terminate TERM
  if [ -f crates/kestrike/src/lib.rs ]; then echo '// mutated in place' >> crates/kestrike/src/lib.rs; fi
  publish grandchild.pid "$grandchild"
  publish ready "$$"
  wait "$idle"
  exit 0
}
if [ "$listing" = yes ]; then
  if [ -e "$plan/list_exit" ]; then exit "$(cat "$plan/list_exit")"; fi
  if [ -e "$plan/list_hang" ]; then hang; fi
  if [ -e "$plan/raw_listing" ]; then
    cat "$plan/raw_listing"
  elif [ -e "$plan/list$suffix" ]; then
    cat "$plan/list$suffix"
  fi
  exit 0
fi
code=$(cat "$plan/exit")
if [ -e "$plan/drop_git" ]; then rm .git; fi
if [ -e "$plan/locked" ]; then
  for name in a-locked z-locked; do
    mkdir "$name" "$name/open" && : > "$name/kept" && : > "$name/open/sentinel" && chmod 0500 "$name"
  done
  for name in b-entry m-entry y-entry e1 e2 e3 e4 e5 e6 e7 e8 e9 e10 e11 e12 e13 e14 e15 e16 e17 e18 e19 e20; do
    : > "$name"
  done
  mkdir c-dir && : > c-dir/file
fi
if [ -e "$plan/stray" ]; then
  sleep "$sleeper" &
  printf '%s' "$!" > "$state/grandchild.pid"
fi
out=$(value --output "$@")/mutants.out
mkdir -p "$out"
if [ -e "$plan/report_link" ]; then
  ln -s "$state/victim" "$(value --output "$@")/../report.json" || exit 97
  printf '%s\n' "$(value --output "$@")/../report.json" >> "$state/report_linked"
fi
if [ -e "$plan/raw_outcomes" ]; then
  cp "$plan/raw_outcomes" "$out/outcomes.json"
  exit "$code"
fi
if [ -e "$plan/hang" ] && [ -e "$plan/at-hang$suffix" ]; then
  cp "$plan/at-hang$suffix" "$out/outcomes.json"
  hang
fi
if [ ! -e "$plan/no_outcomes" ]; then cp "$plan/outcomes$suffix" "$out/outcomes.json"; fi
exit "$code"
"#;

/// `GIT` runs the real Git that `REAL_GIT` names, or in the mode `FAKE_GIT_MODE` names: `fail-add`
/// exits 3 on a worktree add, `fail-main` exits 128 on `show-ref`, with `fatal: refused` on standard
/// error for the read with `--hash` and `fatal: the quiet read refused` for the read with `--quiet`,
/// `fail-hash` exits 128 with `fatal: refused` on the `show-ref` read with `--hash` and exits 0 on the
/// one with `--quiet`, `name-main`
/// answers `show-ref` with the line `origin/main`, `reply-main` answers `show-ref` with the bytes of the
/// fixture's `main_reply` and exits 96 where it cannot read that file, `name-rev` answers
/// `rev-parse --verify` with the line `origin/main`, `reply-rev` answers the `rev-parse --verify` of
/// the revision that the fixture's `rev_name` names with the bytes of the fixture's `rev_reply`,
/// `reply-base` answers `merge-base` with the bytes of the fixture's `base_reply` and exits 96 where it
/// cannot read that file,
/// `drop-main` answers `show-ref` as the real Git does and deletes `refs/remotes/origin/main` of the
/// fixture repository (`--git-dir="$state/repo/.git"`) before printing the answer,
/// `plant-diff` links each run directory's `diff.patch` to the fixture's
/// `victim` and records each link in `planted` before a diff runs, `fail-remove` refuses a worktree removal with `fatal: refused`, `hang-add`
/// adds a locked worktree, publishes `ready` and sleeps, and `bad-rev` makes a successful
/// `rev-parse --verify` print the byte 0xff and a line feed. While `record_git` is in
/// the state directory, the stand-in appends each call as one line to `git_calls` before it acts on its
/// mode: the subcommand and its operands joined by spaces, after the leading `-C DIR` and
/// `-c NAME=VALUE` options.
pub const GIT: &str = r#"#!/bin/sh
real=$REAL_GIT
state=$FAKE_STATE
mode=${FAKE_GIT_MODE-}
if [ -e "$state/record_sigign" ]; then grep '^SigIgn:' "/proc/$$/status" >> "$state/sigign"; fi
if [ -e "$state/record_git" ]; then
  (
    while [ "$#" -gt 1 ] && { [ "$1" = -C ] || [ "$1" = -c ]; }; do shift 2; done
    printf '%s\n' "$*" >> "$state/git_calls"
  )
fi
has() {
  want=$1
  shift
  for arg; do
    if [ "$arg" = "$want" ]; then return 0; fi
  done
  return 1
}
if has worktree "$@" && has add "$@" && [ "$mode" = fail-add ]; then exit 3; fi
if has status "$@" && [ "$mode" = fail-status ]; then exit 3; fi
if has show-ref "$@" && { [ "$mode" = fail-main ] || [ "$mode" = fail-hash ]; }; then
  if ! has --quiet "$@"; then
    echo 'fatal: refused' >&2
    exit 128
  fi
  if [ "$mode" = fail-hash ]; then exit 0; fi
  echo 'fatal: the quiet read refused' >&2
  exit 128
fi
if has show-ref "$@" && [ "$mode" = name-main ]; then
  echo origin/main
  exit 0
fi
if has show-ref "$@" && [ "$mode" = reply-main ]; then
  cat "$state/main_reply" || exit 96
  exit 0
fi
if has merge-base "$@" && [ "$mode" = reply-base ]; then
  cat "$state/base_reply" || exit 96
  exit 0
fi
if has rev-parse "$@" && has --verify "$@" && [ "$mode" = name-rev ]; then
  echo origin/main
  exit 0
fi
if has rev-parse "$@" && has --verify "$@" && [ "$mode" = reply-rev ]; then
  rev=$(cat "$state/rev_name") || exit 96
  if has "$rev^{commit}" "$@"; then
    cat "$state/rev_reply" || exit 96
    exit 0
  fi
fi
if has show-ref "$@" && [ "$mode" = drop-main ]; then
  id=$("$real" "$@") || exit
  "$real" --git-dir="$state/repo/.git" update-ref -d refs/remotes/origin/main || exit 97
  printf '%s\n' "$id"
  exit 0
fi
if has diff "$@" && [ "$mode" = plant-diff ]; then
  for run in "$state"/artifacts/*/; do
    ln -s "$state/victim" "${run}diff.patch" || exit 97
    printf '%s\n' "${run}diff.patch" >> "$state/planted"
  done
fi
if has rev-parse "$@" && has --verify "$@" && [ "$mode" = bad-rev ]; then
  printf '\377\n'
  exit 0
fi
if has worktree "$@" && has remove "$@" && [ "$mode" = fail-remove ]; then
  echo 'fatal: refused' >&2
  exit 1
fi
if has worktree "$@" && has add "$@" && [ "$mode" = hang-add ]; then
  added=
  for arg; do
    shift
    set -- "$@" "$arg"
    if [ -z "$added" ] && [ "$arg" = add ]; then
      set -- "$@" --lock
      added=1
    fi
  done
  "$real" "$@" || exit 1
  printf '%s' "$$" > "$state/ready.tmp" && mv "$state/ready.tmp" "$state/ready"
  exec sleep 600.125
fi
exec "$real" "$@"
"#;
