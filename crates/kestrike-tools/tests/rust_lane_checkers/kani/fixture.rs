//! Each batch plan preserves lexicographic harness order across batch boundaries.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use kestrike_tools::json::{self, Value};
use kestrike_tools::kani::judge::judge_sources;

use super::super::{
    borrowed, checkout, cleared, copied, items, made, member, object, parsed, record_cargo,
    record_launcher, string, text, written,
};
use super::{KANI, kani_command, kani_toolchain};
use crate::chaos_receipt_replay::defaulted;
use crate::pre_push_checks::push::Run;
use crate::restart::executable;
use crate::rust_lane::Lane;
use crate::rust_lane::fixture::{INIT, git, git_env};

pub(super) const HANG: Duration = Duration::from_secs(120);

const RUN: Duration = Duration::from_secs(300);

/// `ignoring` sets `signal` to `SIG_IGN` in `command`'s child. The child runs its `pre_exec`
/// closures in the order of their registration.
pub(super) fn ignoring(command: &mut Command, signal: libc::c_int) {
    // SAFETY: Between fork and `execve`, the closure uses async-signal-safe `libc::signal`. On
    // `SIG_ERR`, `io::Error::last_os_error()` captures `errno` without allocating.
    unsafe {
        command.pre_exec(move || {
            if libc::signal(signal, libc::SIG_IGN) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

pub(super) fn unheard(command: &mut Command) {
    // SAFETY: Between fork and `execve`, the closure uses async-signal-safe `libc::close`. On
    // failure, `io::Error::last_os_error()` captures `errno` without allocating.
    unsafe {
        command.pre_exec(|| {
            if libc::close(libc::STDERR_FILENO) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

struct Harness {
    covers: u64,
    unreachable: u64,
}

fn integer(value: &Value) -> u64 {
    let Value::Integer(number) = value else {
        panic!("{value:?} is no integer")
    };
    number
        .to_string()
        .parse()
        .expect("a harness count fits u64")
}

fn pairs(value: &Value) -> &json::Object {
    let Value::Object(object) = value else {
        panic!("{value:?} is no object")
    };
    object
}

fn harnesses(declaration: &Value) -> BTreeMap<String, Harness> {
    let mut all = BTreeMap::new();
    let mut add = |name: String, covers| {
        let unreachable = pairs(declaration)
            .get("unreachable")
            .map(pairs)
            .and_then(|pins| pins.get(name.as_str()))
            .map_or(0, integer);
        assert!(
            all.insert(
                name,
                Harness {
                    covers,
                    unreachable
                }
            )
            .is_none()
        );
    };
    for (name, covers) in pairs(member(declaration, "singles")).iter() {
        add(name.to_string(), integer(covers));
    }
    for (family, rule) in pairs(member(declaration, "families")).iter() {
        let module = string(member(rule, "module"));
        let covers = integer(member(rule, "covers"));
        for band in items(member(rule, "bands")) {
            let [lo, hi] = items(band) else {
                panic!("{band:?} is no band")
            };
            add(
                format!("{module}::{family}_units_{}_{}", integer(lo), integer(hi)),
                covers,
            );
        }
    }
    all
}

fn planned(
    declaration: &Value,
    names: impl IntoIterator<Item = String>,
    profile: &str,
) -> Vec<Vec<String>> {
    let mut names: Vec<_> = names.into_iter().collect();
    names.sort_unstable();
    names.dedup();
    let budget = integer(member(member(declaration, "batch_budget"), profile));
    let weights = pairs(declaration).get("weights").map(pairs);
    let mut batches: Vec<Vec<String>> = Vec::new();
    let mut left = 0;
    for name in names {
        let weight = weights
            .and_then(|weights| weights.get(name.as_str()))
            .map_or(1, integer);
        assert!(
            (1..=budget).contains(&weight),
            "{name} weighs {weight} of {budget}"
        );
        if weight > left {
            batches.push(Vec::new());
            left = budget;
        }
        batches
            .last_mut()
            .expect("a batch holds the harness")
            .push(name);
        left = left
            .checked_sub(weight)
            .expect("the harness fits the batch");
    }
    batches
}

#[test]
fn a_repeated_pr_name_leaves_the_batch_plan_unchanged() {
    let declaration = parsed(&checkout("verification/kani/expected.json"));
    let names: Vec<_> = items(member(&declaration, "pr"))
        .iter()
        .map(string)
        .collect();
    let mut repeated = names.clone();
    repeated.push(names.first().expect("PR declares a harness").clone());
    assert_eq!(
        planned(&declaration, names, "pr"),
        planned(&declaration, repeated, "pr")
    );
}

fn listed_by_source<'a>(declaration: &Value, names: impl Iterator<Item = &'a String>) -> Value {
    let sources: Vec<String> = items(member(declaration, "sources"))
        .iter()
        .map(string)
        .collect();
    let module = |source: &str| {
        let below = source
            .strip_prefix("crates/kestrike/src/")
            .and_then(|below| below.strip_suffix(".rs"))
            .unwrap_or_else(|| panic!("{source} is no Rust file of the package"));
        format!("{}::", below.replace('/', "::"))
    };
    let mut files: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for name in names {
        let source = sources
            .iter()
            .filter(|source| name.starts_with(&module(source)))
            .max_by_key(|source| source.len())
            .unwrap_or_else(|| panic!("no declared source holds {name}"));
        files.entry(source).or_default().push(text(name));
    }
    let keyed = files
        .into_iter()
        .map(|(source, names)| (source, Value::Array(names)))
        .collect();
    object(vec![("standard-harnesses", object(keyed))])
}

pub(super) struct BatchLane {
    pub(super) lane: Lane,
    pub(super) top: PathBuf,
    pub(super) evidence: PathBuf,
    pub(super) pr: Vec<Vec<String>>,
    pub(super) scheduled: Vec<Vec<String>>,
    env: Vec<(&'static str, OsString)>,
}
impl BatchLane {
    /// `new` gives the lane a private top whose `scripts/tool.sh` starts this package's binary on
    /// that top, with the judge's hashed sources copied to their checkout paths, so each
    /// `judge-kani` command of the lane reads and hashes the top's own committed files.
    pub(super) fn new() -> Self {
        let lane = Lane::new();
        let top = super::tools_in(super::super::private_top(&lane));
        for path in judge_sources() {
            let to = top.join(&path);
            made(to.parent().expect("a judge source has a directory"));
            copied(&checkout(&path), &to);
        }
        let declaration = parsed(&checkout("verification/kani/expected.json"));
        let harnesses = harnesses(&declaration);
        let pr = planned(
            &declaration,
            items(member(&declaration, "pr")).iter().map(string),
            "pr",
        );
        let scheduled = planned(&declaration, harnesses.keys().cloned(), "scheduled");
        let listing = listed_by_source(&declaration, harnesses.keys());
        written(&lane.path("listing.json"), json::line(&listing));
        let table: String = harnesses
            .into_iter()
            .map(|(name, h)| format!("{name}\t{}\t{}\n", h.covers, h.unreachable))
            .collect();
        written(&lane.path("harnesses"), table);
        let env = kani_toolchain(&lane);
        executable(
            &lane.path(&format!("home/.cache/kestrike-kani/{KANI}/bin/cargo-kani")),
            "#!/usr/bin/env bash\necho 'Kani Rust Verifier 0.68.0 (cargo plugin)'\necho 'CBMC 6.11.0'\n",
        );
        executable(&lane.bin().join("cargo"), CARGO);
        written(&top.join("tracked.txt"), "clean\n");
        git(&lane, &top, &INIT);
        git(&lane, &top, &["add", "--force", "--all"]);
        git(&lane, &top, &["commit", "--quiet", "-m", "lane inputs"]);
        let evidence = lane.path("evidence");
        Self {
            lane,
            top,
            evidence,
            pr,
            scheduled,
            env,
        }
    }

    /// `led` writes the top's launcher anew with `ahead` as its lines ahead of its start of the
    /// tool and commits it, so the lane finds its tree as the commit holds it.
    pub(super) fn led(&self, ahead: &str) {
        super::tools_led_in(self.top.clone(), ahead);
        git(&self.lane, &self.top, &["add", "--force", "--all"]);
        git(
            &self.lane,
            &self.top,
            &["commit", "--quiet", "-m", "launcher lines"],
        );
    }

    pub(super) fn command(&self, profile: &str, overrides: &[(&str, &str)]) -> Command {
        self.command_from(&[], profile, overrides, &[])
    }

    pub(super) fn command_from(
        &self,
        options: &[&str],
        profile: &str,
        overrides: &[(&str, &str)],
        ignored: &[libc::c_int],
    ) -> Command {
        self.started(options, &["kani", profile], overrides, ignored)
    }

    fn started(
        &self,
        options: &[&str],
        words: &[&str],
        overrides: &[(&str, &str)],
        ignored: &[libc::c_int],
    ) -> Command {
        let mut command = kani_command(&self.lane, &self.top, options, words, &[]);
        git_env(&mut command);
        for &signal in ignored {
            ignoring(&mut command, signal);
        }
        // Bash and lane-supervise keep an inherited ignored SIGHUP, and the batch case's SIGHUP row
        // ends its batch by the stand-in's own SIGHUP.
        defaulted(&mut command, &[libc::SIGHUP]);
        command
            .envs(borrowed(&self.env))
            .env("RUNNER_TEMP", self.lane.dir())
            .env("STUB_KANI_LOG", self.lane.path("kani-runs.txt"))
            .env("STUB_LISTING", self.lane.path("listing.json"))
            .env("STUB_TOP", &self.top)
            .env("STUB_HARNESSES", self.lane.path("harnesses"))
            .envs(overrides.iter().copied());
        command
    }

    pub(super) fn run(&self, profile: &str, overrides: &[(&str, &str)]) -> Run {
        self.run_from(&[], profile, overrides, &[])
    }

    pub(super) fn compared(&self, harness: &str, overrides: &[(&str, &str)]) -> Run {
        cleared(&self.lane.path("kani-runs.txt"));
        let words = ["kani-compare", harness];
        self.lane
            .run_within(self.started(&[], &words, overrides, &[]), RUN)
    }

    pub(super) fn run_from(
        &self,
        options: &[&str],
        profile: &str,
        overrides: &[(&str, &str)],
        ignored: &[libc::c_int],
    ) -> Run {
        cleared(&self.lane.path("kani-runs.txt"));
        self.lane
            .run_within(self.command_from(options, profile, overrides, ignored), RUN)
    }

    /// `run_unnamed` starts the lane with `GITHUB_STEP_SUMMARY` unset, so the lane's summary is
    /// `summary.md` in its evidence directory.
    pub(super) fn run_unnamed(&self, profile: &str, overrides: &[(&str, &str)]) -> Run {
        cleared(&self.lane.path("kani-runs.txt"));
        let mut command = self.command(profile, overrides);
        command.env_remove("GITHUB_STEP_SUMMARY");
        self.lane.run_within(command, RUN)
    }

    pub(super) fn summarized(&self, profile: &str) -> String {
        let summary = self.lane.path("summary.md");
        cleared(&summary);
        let words = ["summary", "kani", profile];
        let mut command = kani_command(&self.lane, &self.top, &[], &words, &[]);
        git_env(&mut command);
        command.envs(borrowed(&self.env));
        let step = self.lane.run_within(command, RUN);
        assert_eq!(step.code, Some(0), "{step:?}");
        fs::read_to_string(&summary)
            .unwrap_or_else(|error| panic!("{}: {error}", summary.display()))
    }

    pub(super) fn planned(&self, profile: &str) -> &[Vec<String>] {
        if profile == "pr" {
            &self.pr
        } else {
            &self.scheduled
        }
    }

    /// `PWD` lets Bash keep `start` as its logical working directory where `start` is a link.
    pub(super) fn run_at(&self, start: &Path, profile: &str, overrides: &[(&str, &str)]) -> Run {
        cleared(&self.lane.path("kani-runs.txt"));
        let mut command = self.command(profile, overrides);
        command.current_dir(start).env("PWD", start);
        self.lane.run_within(command, RUN)
    }

    pub(super) fn ran(&self) -> Vec<Vec<String>> {
        let log = self
            .lane
            .tree()
            .optional(std::path::Path::new("kani-runs.txt"), 1024 * 1024)
            .expect("the batch log is readable")
            .unwrap_or_default();
        std::str::from_utf8(&log)
            .expect("the batch log is UTF-8")
            .lines()
            .map(|line| line.split(' ').map(str::to_owned).collect())
            .collect()
    }

    pub(super) fn report(&self, step: &Run) -> Value {
        assert!(self.evidence.join("report.json").is_file(), "{step:?}");
        self.record("report.json")
    }

    pub(super) fn record(&self, name: &str) -> Value {
        let file = self.evidence.join(name);
        json::parse(&self.lane.read_path(&file)).unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    pub(super) fn dirty(&self) {
        fs::write(self.top.join("tracked.txt"), "changed after the commit\n")
            .expect("the tracked file changes");
    }

    /// `recording` puts a recorder in the place of the top's launcher and of the stand-in Cargo,
    /// commits the top with its new launcher, and returns the log both recorders append to.
    pub(super) fn recording(&self) -> PathBuf {
        let log = self.lane.path("starts.txt");
        record_launcher(&self.top, &self.top, &log);
        record_cargo(&self.lane, &log);
        git(&self.lane, &self.top, &["add", "--force", "--all"]);
        git(
            &self.lane,
            &self.top,
            &["commit", "--quiet", "-m", "recording launcher"],
        );
        log
    }
}

const CARGO: &str = r#"#!/usr/bin/env bash
set -eu
case " $* " in
  *" config "*) echo '{}' ; exit 0 ;;
esac
built() {
    [ -z "${STUB_NO_RECORD:-}" ] || return 0
    local at="$1/kani/stub/debug" top=${STUB_TOP// /\\ }
    mkdir -p "$at"
    printf '%s: %s %s%s /usr/lib/outside.a\n' "${at// /\\ }/libkestrike.rlib" \
        "$top/crates/kestrike/src/lib.rs" \
        "$top/crates/spdk-sys/../kestrike-tools/src/measure/sha256.rs" "$2" \
        >| "$at/libkestrike.d"
}
fresh() {
    local found=("$1"/kani/stub/debug/deps/lib*-earlier.rlib)
    [ ! -e "${found[0]}" ] || {
        printf 'error: %s of an earlier build stands in the target directory\n' "${found[0]}" >&2
        exit 101
    }
    [ -z "${STUB_LOCKS:-}" ] || {
        local answer=0
        flock -s -n "$1" true || answer=$?
        case $answer in 0) echo free ;; 1) echo held ;; *) echo "flock $answer" ;; esac >> "$STUB_LOCKS"
    }
    [ -z "${STUB_BUILDS:-}" ] || printf '%s\n' "${CARGO_BUILD_BUILD_DIR-}" >> "$STUB_BUILDS"
}
if [ "$1 ${2:-} ${3:-}" = 'kani --lib list' ]; then
    fresh "$CARGO_TARGET_DIR"
    [ -n "${STUB_NO_LISTING:-}" ] || cp "$STUB_LISTING" kani-list.json
    built "$CARGO_TARGET_DIR" ''
    exit 0
fi
case "$1 ${2:-} ${3:-} ${4:-}" in
    'kani -p kestrike --lib') ;;
    *) printf 'error: the batch %s names no library target\n' "$*" >&2; exit 101 ;;
esac
names=() target='' other='' unbuilt=''
while [ "$#" -gt 0 ]; do
    if [ "$1" = --harness ]; then names+=("$2"); shift; fi
    if [ "$1" = --target-dir ]; then target=$2; shift; fi
    shift
done
printf '%s\n' "${names[*]}" >> "$STUB_KANI_LOG"
fresh "$target"
for name in "${names[@]}"; do
    [ "$name" != "${STUB_REBUILT:-}" ] || other=" ${STUB_TOP// /\\ }/crates/kestrike/src/lib.rs.orig"
    [ "$name" != "${STUB_UNBUILT:-}" ] || unbuilt=1
done
[ -n "$unbuilt" ] || built "$target" "$other"
ended() {
    for name in "${names[@]}"; do
        if [ "$name" = "${STUB_EXITED:-}" ]; then exit "$STUB_EXIT_CODE"; fi
        if [ "$name" = "${STUB_KILLED:-}" ]; then kill -s "${STUB_SIGNAL:-KILL}" "$$"; fi
    done
}
[ -n "${STUB_WHOLE:-}" ] || ended
for name in "${names[@]}"; do
    if [ "$name" = "${STUB_ORPHANED:-}" ]; then exec kill -KILL "$PPID"; fi
    if [ "$name" = "${STUB_HANG:-}" ]; then
        echo "$$" >> "$STUB_PIDS"
        [ -z "${STUB_SAID:-}" ] || {
            eval "$STUB_SAID"
            trap 'said; trap - TERM; kill -TERM "$$"' TERM
            while :; do sleep 0.1 || true; done
        }
        exec sleep 600
    fi
    if [ "$name" = "${STUB_SLOW:-}" ]; then sleep 2; fi
done
for name in "${names[@]}"; do
    if [ "$name" = "${STUB_LINGER:-}" ]; then
        (
            trap 'echo "$BASHPID" > "$STUB_PIDS.drain"' TERM
            echo "$BASHPID" >> "$STUB_PIDS"
            while :; do sleep 0.05 || true; done
        ) &
        for ((attempt = 0; attempt < 1000; attempt++)); do
            [ ! -s "$STUB_PIDS" ] || break
            sleep 0.01
        done
        [ -s "$STUB_PIDS" ] || exit 92
    fi
done
declare -A covers unreachable
while IFS=$'\t' read -r name cover unreachable_count; do
    covers[$name]=$cover unreachable[$name]=$unreachable_count
done < "$STUB_HARNESSES"
echo 'Kani Rust Verifier 0.68.0 (cargo plugin)'
echo 'CBMC 6.11.0'
failed=0
for index in "${!names[@]}"; do
    name=${names[index]} thread=$((index % 2)) bad=0
    [ "$name" != "${STUB_FAIL:-}" ] || bad=1
    failed=$((failed + bad))
    total=40 extra=''
    if [ "${unreachable[$name]}" -gt 0 ]; then
        extra=" (${unreachable[$name]} unreachable)"
        if [ "$total" -le "${unreachable[$name]}" ]; then total=$((${unreachable[$name]} + 1)); fi
    fi
    printf 'Thread %d: Checking harness %s...\nThread %d: \n' "$thread" "$name" "$thread"
    printf 'VERIFICATION RESULT:\n ** %s of %s failed%s\n ** %s of %s cover properties satisfied\n' \
        "$bad" "$total" "$extra" "${covers[$name]}" "${covers[$name]}"
    if [ "$bad" -eq 1 ]; then echo 'VERIFICATION:- FAILED'; else echo 'VERIFICATION:- SUCCESSFUL'; fi
    echo 'Verification Time: 1.25s'
done
echo 'Manual Harness Summary:'
printf 'Complete - %d successfully verified harnesses, %d failures, %d total.\n' \
    "$((${#names[@]} - failed))" "$failed" "${#names[@]}"
ended
[ "$failed" -eq 0 ]
"#;
