use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::super::admit::{Checkout, WORKFLOW};
use super::super::command::Judged;
use super::super::credit::Refused;
use super::super::pointer_links::{Judge, Selection};
use super::super::pointer_sides::Tree;
use super::super::quint_cases::Runner;
use super::super::quint_declaration::QuintDeclaration;
use super::super::row::{Arm, Mutant, Run, weighed};
use super::super::row_receipt::Outcome;
use super::super::row_workspace::Ended;
use super::super::starts::Starts;
use super::{
    Answer, HARNESS, HOSTED_STEPS, Kani, PROVISION, WORKFLOW_VALUES, answer, environment, stopped,
    words,
};
use crate::environ::{self, Environ};
use crate::json::{self, Value};
use crate::kani::run::expected_command;
use crate::kani::{Declaration, EXPECTED, INVENTORY, VERUS, declaration};
use crate::measurement_frame::tracked_tree::{self, commit, repository};
use crate::paths::tests::Scratch;

/// A harness of the repository's own declaration, with 11 covers and 7 unreachable checks.
const CODEC: &str =
    "failover::records::verification::ancestry_codec_admits_exactly_ordered_bounded_chains";
/// A second harness of the same profile, with 2 covers and no unreachable check.
const FLOOR: &str = "failover::records::verification::prefix_floor_formula";
/// What Kani 0.68.0 printed of [`CODEC`] on the tree of the commit `5609402b7b1f`, less the lines
/// of the build, and with a time of this file's own.
const VERIFIED: &str = "Kani Rust Verifier 0.68.0 (cargo plugin)
CBMC 6.11.0
   Compiling kestrike v0.1.0
Thread 1: Checking harness failover::records::verification::ancestry_codec_admits_exactly_ordered_bounded_chains...
Thread 1: 
VERIFICATION RESULT:
 ** 0 of 1412 failed (7 unreachable)

 ** 11 of 11 cover properties satisfied


VERIFICATION:- SUCCESSFUL
Verification Time: 1.25s

Manual Harness Summary:
Complete - 1 successfully verified harnesses, 0 failures, 1 total.
";
/// What it printed on the same tree with `suffix.start <= suffix.certified` in the place of the
/// range that bounds the certified epoch of a suffix, and with the same time.
const KILLED: &str = "Kani Rust Verifier 0.68.0 (cargo plugin)
CBMC 6.11.0
   Compiling kestrike v0.1.0
Thread 1: Checking harness failover::records::verification::ancestry_codec_admits_exactly_ordered_bounded_chains...
Thread 1: 
VERIFICATION RESULT:
 ** 2 of 1412 failed (7 unreachable)

 ** 11 of 11 cover properties satisfied

Failed Checks: assertion failed: admitted && !tail_zero
 File: \"crates/kestrike/src/failover/records.rs\", line 7910, in failover::records::verification::ancestry_codec_admits_exactly_ordered_bounded_chains
Failed Checks: assertion failed: admitted && tail_zero
 File: \"crates/kestrike/src/failover/records.rs\", line 7882, in failover::records::verification::ancestry_codec_admits_exactly_ordered_bounded_chains

VERIFICATION:- FAILED
Verification Time: 1.25s

Manual Harness Summary:
Verification failed for - failover::records::verification::ancestry_codec_admits_exactly_ordered_bounded_chains
Complete - 0 successfully verified harnesses, 1 failures, 1 total.
";
const EXPECT: &str = "assertion failed: admitted && tail_zero";
const LINE: &str = "Failed Checks: assertion failed: admitted && tail_zero";

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn declared() -> Declaration {
    declaration(&top()).expect("the repository's declaration")
}

#[test]
fn a_harness_rejects_the_mutant_by_a_failed_check_of_the_row_s_whole_description_alone() {
    let declared = declared();
    let ended = |status: i32, output: &str, expect: &str| {
        answer(&declared, CODEC, status, output.as_bytes(), expect)
    };
    assert_eq!(ended(0, VERIFIED, EXPECT), Answer::Verified);
    assert_eq!(ended(1, KILLED, EXPECT), Answer::Rejected(LINE.to_owned()));
    let unrelated = |status: i32, output: &str, expect: &str, why: &str| {
        let Answer::Unrelated(said) = ended(status, output, expect) else {
            panic!("{why}: an answer");
        };
        assert!(said.contains(why), "{said}");
    };
    let failed = format!("{CODEC} fails 2 of 1412 checks");
    for part in [
        "admitted && tail_zero",
        "assertion failed: admitted",
        "assertion failed: admitted && tail_zero ",
        "assertion failed: another",
    ] {
        unrelated(1, KILLED, part, &failed);
    }
    unrelated(0, KILLED, EXPECT, &failed);
    unrelated(101, KILLED, EXPECT, &failed);
    // A run of another release, one with no result of the harness, as where the build fails, one
    // whose result names the check behind the harness's own lines and one that leaves a cover out.
    let other = KILLED.replace("Verifier 0.68.0", "Verifier 0.67.0");
    unrelated(1, &other, EXPECT, "the identified Kani is");
    let (built, _) = KILLED.split_once("Thread 1: Checking").expect("a result");
    let unbuilt = format!("{built}error: could not compile `kestrike`\n{LINE}\n");
    unrelated(1, &unbuilt, EXPECT, "no result for");
    let moved = KILLED.replace(&format!("{LINE}\n"), "") + LINE + "\n";
    unrelated(1, &moved, EXPECT, &failed);
    let uncovered = VERIFIED.replace("** 11 of 11", "** 10 of 11");
    unrelated(1, &uncovered, EXPECT, "satisfies 10 of 11 covers");
    // A result that fails no check and holds the line all the same, one that ends ahead of its
    // verdict, one whose description has a blank at its end and one that goes on behind its line.
    let none = KILLED.replace("** 2 of 1412", "** 0 of 1412");
    let stray = none.replace("** 11 of 11", "** 10 of 11");
    unrelated(1, &stray, EXPECT, "satisfies 10 of 11 covers");
    let (cut, _) = KILLED
        .split_once("VERIFICATION:- FAILED")
        .expect("a verdict");
    unrelated(1, cut, EXPECT, "a failed result is");
    let blank = KILLED.replace(LINE, &format!("{LINE} "));
    unrelated(1, &blank, EXPECT, "none of which is the row's");
    let longer = KILLED.replace(LINE, &format!("{LINE}\nbehind it"));
    unrelated(1, &longer, EXPECT, "'behind it'");
    let mut bytes = KILLED.as_bytes().to_vec();
    bytes.push(0xff);
    let unread = answer(&declared, CODEC, 1, &bytes, EXPECT);
    assert!(matches!(unread, Answer::Unrelated(why) if why.ends_with("is no UTF-8")));
    unrelated(1, "", EXPECT, "the run reports Kani");
    unrelated(127, "", EXPECT, "the run reports Kani");
}

#[test]
fn the_words_of_a_harness_are_a_batch_of_the_lane_that_its_judge_takes() {
    let declared = declared();
    let words = words(&declared, CODEC, Path::new("/copy/kani-target"));
    let words: Vec<String> = words
        .into_iter()
        .map(|word| word.into_string().expect("plain words"))
        .collect();
    let taken = expected_command(&declared, &[CODEC.to_owned()], &words);
    assert_eq!(taken.expect("a batch of the lane"), 2);
    assert_eq!(
        words.join(" "),
        format!(
            "cargo kani -p kestrike --lib --exact --harness {CODEC} -j 2 --output-format terse --target-dir /copy/kani-target -Z unstable-options --cbmc-args --max-field-sensitivity-array-size 128"
        )
    );
}

#[test]
fn a_limit_and_a_signal_stop_a_child_and_every_other_status_is_its_answer() {
    let codes = [
        (Ended::Signal(15), Some("interrupted")),
        (Ended::Exit(124), Some("timeout")),
        (Ended::Exit(137), Some("interrupted")),
        (Ended::Exit(143), Some("interrupted")),
        (Ended::Exit(-9), Some("interrupted")),
        (Ended::Exit(0), None),
        (Ended::Exit(1), None),
        (Ended::Exit(101), None),
        (Ended::Exit(125), None),
        (Ended::Exit(127), None),
    ];
    for (ended, code) in codes {
        assert_eq!(stopped(&ended).map(|(code, _)| code), code, "{ended:?}");
    }
}

#[test]
fn the_recipe_is_the_kani_job_s_steps_and_a_rerun_has_the_lane_s_own_limits() {
    let read = |path: &str| fs::read_to_string(top().join(path)).expect("a file of the tree");
    let workflow = read(WORKFLOW);
    let (shared, jobs) = workflow.split_once("\njobs:\n").expect("the jobs");
    for name in WORKFLOW_VALUES {
        let stated = format!("\n  {name}: \"");
        assert!(shared.contains(&stated), "the workflow states {name}");
    }
    let (_, job) = jobs.split_once("\n  kani:\n").expect("the kani job");
    let job = job.split("\n  tlc:\n").next().unwrap_or_default();
    assert!(
        !job.contains("CARGO_BUILD_JOBS"),
        "the job or a step of it states a count of its own, and the arm reads the workflow's"
    );
    let words = job.split_whitespace().collect::<Vec<_>>().join(" ");
    let step = |step: &str| step.replace("\"$1\"", "\"$KANI_PROFILE\"");
    let summary = step(HOSTED_STEPS[1]);
    let summary = summary.strip_prefix("exec ").expect("the summary step");
    let mut rest = words.as_str();
    for held in [
        format!("run: >- {}", step(HOSTED_STEPS[0])),
        format!("run: {summary}"),
    ] {
        let (_, behind) = rest
            .split_once(&held)
            .unwrap_or_else(|| panic!("the kani job holds, in order: {held}"));
        rest = behind;
    }
    let script = read("scripts/rust-lane.sh");
    let provision = PROVISION
        .strip_prefix("exec timeout --kill-after=60s ")
        .expect("the step under its limit");
    assert!(script.contains(&format!("\n  step provision deadline {provision}\n")));
    let limit = HARNESS.split(' ').nth(3).expect("the limit of a harness");
    assert!(script.contains(&format!("KANI_TOTAL=\"${{KANI_TOTAL:-{limit}}}\"")));
}

const TARGET: &str = "crates/kestrike/src/failover/records.rs";
const OLD: &str = "(suffix.start..=suffix.end).contains(&suffix.certified)";
/// The line that the stand-in of Kani fails [`CODEC`] on, and one that it verifies.
const BREAKS: &str = "suffix.start <= suffix.certified";
const KEEPS: &str = "(suffix.start..suffix.end + 1).contains(&suffix.certified)";
/// The stand-in of the lane's script: the step that installs Kani alone. It holds its environment
/// to the workflow's values, and leaves the stand-in of `cargo-kani` where the lane leaves Kani, a
/// build of the tools where the launcher leaves the lane's, and a file of its evidence.
const LANE: &str = r#"#!/bin/bash
[ "$*" = kani-toolchain ] || exit 3
[ "$STABLE:$NIGHTLY:$KANI:$CARGO_BUILD_JOBS" = "$STATED" ] || { echo "error: other pins" >&2; exit 4; }
[ -z "${RUSTUP_TOOLCHAIN-}${RUSTFLAGS-}${CARGO_ALIAS_KANI-}${KANI_JOBS-}${RUNNER_TEMP-}${SPDK_SYS_BINDINGS_ONLY-}" ] \
  || { echo "error: a variable of the caller's" >&2; exit 4; }
mkdir -p target/tools && echo '{}' > target/tools/.rustc_info.json || exit 5
mkdir -p "${EVIDENCE:=$PWD/evidence}" && echo installed > "$EVIDENCE/provision.txt" || exit 5
case $STANDIN in
  no-install) echo "error: no release $KANI" >&2; exit 1 ;;
  kill-install) kill -KILL "$$" ;;
  edit-target) echo >> crates/kestrike/src/failover/records.rs ;;
esac
root="$HOME/.cache/kestrike-kani/$KANI"
mkdir -p "$root/bin" "$root/home" || exit 1
[ "$STANDIN" = no-tool ] || cp "$OUT/cargo-kani" "$root/bin/cargo-kani"
"#;
/// The stand-in of Cargo: the configuration in effect, and the subcommand that stands on the
/// search path.
const CARGO: &str = r#"#!/bin/bash
case "$*" in
  *"-Zunstable-options config get --format json")
    case $STANDIN in
      flags) echo '{"build": {"rustflags": ["-Copt-level=0"]}}' ;;
      alias) echo '{"alias": {"kani": ["kani", "--only-codegen"]}}' ;;
      *) echo '{"build": {"jobs": 2}}' ;;
    esac
    exit 0 ;;
  kani\ *) command -v cargo-kani > /dev/null && exec cargo-kani "$@" ;;
esac
echo "error: no such command" >&2
exit 101
"#;
/// The stand-in of Kani: it keeps its words, and ends each harness as `STANDIN` and the line of
/// the mutant's target say.
const PROVER: &str = r#"#!/bin/bash
[ "$KANI_HOME:$MALLOC_ARENA_MAX" = "$HOME/.cache/kestrike-kani/$KANI/home:2" ] || exit 5
echo "$*" >> "$OUT/calls"
harness=codec
[[ "$*" != *prefix_floor_formula* ]] || harness=floor
case $STANDIN:$harness in
  unbuilt:*) echo 'error: could not compile `kestrike`' >&2; exit 1 ;;
  kill-harness:*) kill -KILL "$$" ;;
  late:*) exit 124 ;;
  edit-copy:*) echo >> scripts/rust-lane.sh ;;
  floor-fails:floor) cat "$OUT/floor-killed"; exit 1 ;;
esac
if [ "$harness" = codec ] && grep -qF 'suffix.start <= suffix.certified' crates/kestrike/src/failover/records.rs; then
  cat "$OUT/codec-killed"; exit 1
fi
cat "$OUT/$harness"
"#;

/// The outcome of a run with its detail and what is said, or the reason of its refusal.
type Ends = Result<(Outcome, String, String), String>;

/// A repository with one commit that a Kani row can be judged at, and the caller beside it.
struct Fixture {
    repository: Scratch,
    beside: Scratch,
    head: String,
    environ: Environ,
    /// The file and the line of it that the row's mutant changes.
    line: [&'static str; 2],
}

impl Fixture {
    fn new(workflow: impl Fn(String) -> String) -> Self {
        let read = |path: &str| fs::read(top().join(path)).expect("a file of the tree");
        let text = String::from_utf8(read(WORKFLOW)).expect("the workflow's text");
        let (workflow, own) = (workflow(text), format!("    {OLD}\n"));
        let [declared, verus, inventory] = [EXPECTED, VERUS, INVENTORY].map(read);
        let repository = repository(
            "row-kani",
            &[
                (WORKFLOW, workflow.as_bytes()),
                (EXPECTED, &declared),
                (VERUS, &verus),
                (INVENTORY, &inventory),
                (TARGET, own.as_bytes()),
                ("scripts/rust-lane.sh", LANE.as_bytes()),
            ],
        );
        let head = commit(&repository.0, "a commit");
        let beside = Scratch::new("row-kani-beside");
        let at = |path: &str| beside.0.join(path);
        for directory in ["bin", "home", "out", "stored", "tmp"] {
            fs::create_dir(at(directory)).expect("a directory of the caller's");
        }
        let floor = |text: &str| {
            let counted = text.replace("of 1412 failed (7 unreachable)", "of 90 failed");
            let counted = counted.replace("** 11 of 11", "** 2 of 2");
            counted.replace(CODEC, FLOOR)
        };
        for (path, text) in [
            ("bin/cargo", CARGO.to_owned()),
            ("out/cargo-kani", PROVER.to_owned()),
            ("out/codec", VERIFIED.to_owned()),
            ("out/codec-killed", KILLED.to_owned()),
            ("out/floor", floor(VERIFIED)),
            (
                "out/floor-killed",
                floor(KILLED).replace("admitted", "floored"),
            ),
        ] {
            fs::write(at(path), text).expect("a stand-in");
            fs::set_permissions(at(path), fs::Permissions::from_mode(0o755)).expect("its mode");
        }
        let mut environ = tracked_tree::environ();
        let path = environ::get(&environ, "PATH")
            .cloned()
            .expect("a search path");
        let path = std::iter::once(at("bin")).chain(std::env::split_paths(&path));
        let path = std::env::join_paths(path).expect("a search path");
        let stated = "1.99.0:nightly-2026-07-27:0.68.0:4";
        for (name, value) in [
            ("PATH", path),
            ("HOME", at("home").into()),
            ("TMPDIR", at("tmp").into()),
            ("OUT", at("out").into()),
            ("STATED", stated.into()),
            // A caller names a stored run's evidence here, which a mutant run leaves as it stands.
            ("EVIDENCE", at("stored").into()),
            // What a caller's shell can hold, none of which reaches a child.
            ("KANI", "0.1.0".into()),
            ("KANI_JOBS", "9".into()),
            ("RUNNER_TEMP", at("out").into()),
            ("RUSTFLAGS", "-Copt-level=3".into()),
            ("RUSTUP_TOOLCHAIN", "beta".into()),
            ("CARGO_ALIAS_KANI", "check".into()),
            ("SPDK_SYS_BINDINGS_ONLY", "x86_64-unknown-linux-gnu".into()),
        ] {
            environ::set(&mut environ, name, value);
        }
        Self {
            repository,
            beside,
            head,
            environ,
            line: [TARGET, OLD],
        }
    }

    /// The end of a mutant run of `record` under `standin`: the outcome with the detail and what
    /// is said, or the reason of the refusal; and the words that the stand-in of Kani was given.
    fn mutant(
        &self,
        standin: &str,
        record: &'static str,
        new: &str,
        expect: &str,
    ) -> (Ends, Vec<String>) {
        let mut environ = self.environ.clone();
        environ::set(&mut environ, "STANDIN", standin.into());
        let calls = self.beside.0.join("out/calls");
        // The Kani that an earlier run installed goes, so that each run rests on its own.
        for left in ["home/.cache", "out/calls"] {
            let left = self.beside.0.join(left);
            let _ = fs::remove_dir_all(&left).or_else(|_| fs::remove_file(&left));
        }
        let ended = self.run(&environ, record, [new, expect], |run| {
            let _ = Kani.planned(run, true)?;
            Kani.mutant(run)
        });
        let ended = match ended {
            Ok(Ok(verdict)) => Ok((verdict.outcome, verdict.detail, verdict.said)),
            Ok(Err(interrupted)) => panic!("{standin}: {interrupted}"),
            Err(refused) => Err(refused.reason().to_string()),
        };
        for (place, said) in [
            ("tmp", "a copy stays behind"),
            ("stored", "the stored run changed"),
        ] {
            let left = fs::read_dir(self.beside.0.join(place)).expect("the directory lists");
            assert_eq!(left.count(), 0, "{standin}: {said}");
        }
        let calls = fs::read_to_string(calls).unwrap_or_default();
        (ended, calls.lines().map(str::to_owned).collect())
    }

    fn run<T>(
        &self,
        environ: &Environ,
        record: &'static str,
        [new, expect]: [&str; 2],
        work: impl FnOnce(&Run<'_>) -> T,
    ) -> T {
        let top = self.repository.0.as_path();
        let checkout = Checkout {
            top,
            quint: Runner::new(Starts::own(top)),
            declaration: QuintDeclaration::new(top),
            catalog: catalog(),
            committed: Value::Null,
            inventory: Value::Null,
            fuzz: Vec::new(),
            qualified: Vec::new(),
        };
        let judge = Judge {
            ledger: "verification/e/ledger.json",
            project: None,
            row: "e-the-codec-admits-its-chains",
            job: "kani",
            module: Some("pr"),
            selection: Selection::Record(record),
        };
        work(&Run {
            top,
            environ,
            checkout: &checkout,
            commit: &self.head,
            side: Tree::new(top, environ).at(&self.head),
            judge: &judge,
            mutant: Mutant {
                path: self.line[0],
                old: self.line[1],
                new,
                expect,
            },
            reported: None,
        })
    }
}

fn catalog() -> Value {
    let record = |id: &str, job: &str, module: &str, tests: &[&str]| {
        let tests = tests.iter().map(|test| format!("{test:?}"));
        let tests = tests.collect::<Vec<_>>().join(", ");
        format!(
            r#"{{"id": "{id}", "job": "{job}", "module": "{module}", "tests": [{tests}], "controls": []}}"#
        )
    };
    let records = [
        record("codec", "kani", "pr", &[CODEC]),
        record("both", "kani", "pr", &[FLOOR, CODEC]),
        record("none", "kani", "pr", &[]),
        record("nightly", "kani", "scheduled", &[CODEC]),
        record("model", "tlc", "pr", &[CODEC]),
    ];
    let planted = format!(
        r#"{{"id": "planted", "job": "kani", "module": "pr", "tests": ["{FLOOR}"], "controls": [{{"test": "{FLOOR}"}}, {{"test": "{CODEC}"}}]}}"#
    );
    let records = records.join(", ");
    json::parse(&format!(r#"{{"records": [{records}, {planted}]}}"#)).expect("a catalog")
}

#[test]
fn a_mutant_run_ends_as_the_record_s_harnesses_end_on_the_changed_line() {
    let fixture = Fixture::new(|workflow| workflow);
    let head = &fixture.head;
    let killed = || {
        let detail = format!("{CODEC} FAILED: {EXPECT}");
        Ok((Outcome::Mismatch, detail, LINE.to_owned()))
    };
    let survived = |harnesses: &[&str]| {
        let passed = harnesses
            .iter()
            .map(|harness| format!("{harness} ... ok"))
            .collect::<Vec<_>>();
        let detail = format!("the mutant survived at {head}; {}", passed.join("; "));
        Ok((Outcome::Credited, detail, String::new()))
    };
    let stopped = |code: &str, said: String| {
        let detail = format!("codec: kani {code}");
        Ok((Outcome::Incomplete, detail, said))
    };
    let of = |harness: &str, why: &str| format!("the run of {harness} stopped: {why}");
    let by_signal = "status -9, by which a signal ended it";
    for (standin, record, new, ends) in [
        ("", "codec", BREAKS, killed()),
        ("", "codec", KEEPS, survived(&[CODEC])),
        ("", "both", BREAKS, killed()),
        ("", "both", KEEPS, survived(&[FLOOR, CODEC])),
        ("", "planted", BREAKS, killed()),
        ("", "planted", KEEPS, survived(&[FLOOR, CODEC])),
        ("floor-fails", "both", BREAKS, killed()),
        (
            "kill-install",
            "codec",
            BREAKS,
            stopped("interrupted", "the install of Kani stopped: ".to_owned()),
        ),
        (
            "kill-harness",
            "codec",
            BREAKS,
            stopped("interrupted", of(CODEC, by_signal)),
        ),
        (
            "late",
            "codec",
            BREAKS,
            stopped("timeout", of(CODEC, "its limit passed")),
        ),
    ] {
        let (ended, calls) = fixture.mutant(standin, record, new, EXPECT);
        let case = format!("{standin:?} {record} {new}");
        let (outcome, detail, said) = ended.unwrap_or_else(|why| panic!("{case}: {why}"));
        let (wanted, line, open) = ends.unwrap_or_else(|why: String| panic!("{why}"));
        assert_eq!((outcome, detail), (wanted, line), "{case}");
        assert!(said.starts_with(&open), "{case}: {said}");
        let of = |harness: &str| {
            format!("kani -p kestrike --lib --exact --harness {harness} -j 2 --output-format terse")
        };
        let wanted: &[&str] = match (standin, record) {
            ("kill-install", _) => &[],
            (_, "both" | "planted") => &[FLOOR, CODEC],
            _ => &[CODEC],
        };
        assert_eq!(calls.len(), wanted.len(), "{case}: {calls:?}");
        for (call, harness) in calls.iter().zip(wanted) {
            assert!(call.starts_with(&of(harness)), "{case}: {call}");
        }
    }
}

#[test]
fn an_end_that_is_no_rejection_by_the_row_s_check_gives_no_verdict_on_the_mutant() {
    let fixture = Fixture::new(|workflow| workflow);
    let no_rejection =
        "and one does not verify, which is no rejection through the row's own check: ";
    for (standin, record, new, expect, why) in [
        (
            "",
            "codec",
            BREAKS,
            "assertion failed: another",
            format!("{no_rejection}{CODEC} fails 2 of 1412 checks"),
        ),
        (
            "floor-fails",
            "both",
            KEEPS,
            EXPECT,
            format!("{no_rejection}{FLOOR} fails 2 of 90 checks"),
        ),
        (
            "unbuilt",
            "codec",
            BREAKS,
            EXPECT,
            format!("{no_rejection}the run reports Kani"),
        ),
        (
            "no-tool",
            "codec",
            BREAKS,
            EXPECT,
            format!("{no_rejection}the run reports Kani"),
        ),
        (
            "no-install",
            "codec",
            BREAKS,
            EXPECT,
            "the lane's step installs no Kani 0.68.0: the lane's first step ended its error stream with: \"error: no release 0.68.0\"".to_owned(),
        ),
        (
            "edit-target",
            "codec",
            BREAKS,
            EXPECT,
            format!("the scratch copy differs from the judged commit at {TARGET} behind the lane's install step"),
        ),
        (
            "edit-copy",
            "codec",
            BREAKS,
            EXPECT,
            format!("the scratch copy differs from the judged commit at scripts/rust-lane.sh, beside {TARGET}"),
        ),
        (
            "flags",
            "codec",
            BREAKS,
            EXPECT,
            "no run of Kani: the cargo configuration sets build.rustflags".to_owned(),
        ),
        (
            "alias",
            "codec",
            BREAKS,
            EXPECT,
            "no run of Kani: the cargo configuration sets alias.kani".to_owned(),
        ),
        (
            "",
            "none",
            BREAKS,
            EXPECT,
            "the selection none holds no harness to run".to_owned(),
        ),
        (
            "",
            "nightly",
            BREAKS,
            EXPECT,
            "its judge names the module \"pr\", and its record nightly states the module \"scheduled\"".to_owned(),
        ),
        (
            "",
            "model",
            BREAKS,
            EXPECT,
            "holds no record model of the job kani, which the judge names".to_owned(),
        ),
    ] {
        let (ended, _) = fixture.mutant(standin, record, new, expect);
        let refused = ended.expect_err("no verdict");
        assert!(refused.contains(&why), "{standin:?} {record}: {refused}");
    }
}

#[test]
fn a_workflow_that_states_no_kani_is_refused_ahead_of_any_run_whatever_the_caller_names() {
    let fixture = Fixture::new(|workflow| {
        let stated = "\n  KANI: \"0.68.0\"";
        assert_eq!(workflow.matches(stated).count(), 1);
        workflow.replace(stated, "")
    });
    for mutant in [false, true] {
        let refused = fixture.run(&fixture.environ, "codec", [BREAKS, EXPECT], |run| {
            Kani.planned(run, mutant)
                .map_err(|why| why.reason().to_string())
        });
        let refused = refused.expect_err("no pin");
        assert!(refused.contains("states no KANI"), "{refused}");
    }
}

/// A receipt of a refused run lists no harness, so a harness of the row's record reads as missing
/// whatever it was refused for: the refusal decides the row where it names that harness, and a
/// run refused for another one, for one whose name opens with the harness's or for the profile
/// gives no verdict.
#[test]
fn a_refused_run_is_the_record_s_mismatch_only_where_its_reason_names_the_record_s_harness() {
    let fixture = Fixture::new(|workflow| workflow);
    let held = |credited: bool, reason: &str| {
        let receipt = format!(
            r#"{{"completion": "completed", "executed": [], "selection": {{"credited": {credited}, "reason": {reason}}}}}"#
        );
        let receipt = json::parse(&receipt).expect("a receipt");
        fixture.run(&fixture.environ, "codec", [BREAKS, EXPECT], |run| {
            let held = Kani.attributed(run, &receipt);
            held.map_err(|refused| refused.reason().to_string())
        })
    };
    assert_eq!(held(true, "null"), Ok(None));
    let reason = format!("{CODEC} fails 2 of 1412 checks (batch 3 of 5)");
    assert_eq!(held(false, &format!("{reason:?}")), Ok(Some(reason)));
    for reason in [
        format!(r#""{FLOOR} fails 1 of 90 checks (batch 1 of 5)""#),
        format!(r#""{CODEC}_again fails 1 of 90 checks (batch 1 of 5)""#),
        format!(r#""the listing lacks {CODEC} ""#),
        "null".to_owned(),
    ] {
        let refused = held(false, &reason).expect_err("no verdict on the row");
        let open = "the lane's judge refused the profile's run as a whole";
        assert!(refused.starts_with(open), "{reason}: {refused}");
    }
}

/// The declaration and the installer of a mutant run are those of the judged commit: a change of the
/// checkout that is in no commit reaches neither, and a row whose line stands in the lane's own
/// script changes no install.
#[test]
fn a_mutant_run_takes_the_declaration_and_the_installer_of_the_judged_commit() {
    let mut fixture = Fixture::new(|workflow| workflow);
    let declared = fixture.repository.0.join(EXPECTED);
    let stated = fs::read_to_string(&declared).expect("the declaration");
    let other = stated.replacen(r#""package": "kestrike""#, r#""package": "another""#, 1);
    assert_ne!(other, stated);
    fs::write(&declared, other).expect("the checkout's declaration");
    let (ended, calls) = fixture.mutant("", "codec", BREAKS, EXPECT);
    assert!(matches!(ended, Ok((Outcome::Mismatch, _, _))), "{ended:?}");
    assert!(calls[0].starts_with("kani -p kestrike --lib "), "{calls:?}");
    fs::write(&declared, stated).expect("the checkout's declaration");
    fixture.line = [
        "scripts/rust-lane.sh",
        "[ \"$*\" = kani-toolchain ] || exit 3",
    ];
    let (ended, calls) = fixture.mutant("", "codec", "exit 9", EXPECT);
    assert!(matches!(ended, Ok((Outcome::Credited, _, _))), "{ended:?}");
    assert_eq!(calls.len(), 1, "{calls:?}");
}

/// A stored run that lies inside a directory where the lane's step installs, or that holds one, is
/// refused ahead of the install, by resolved paths; so is an expected text that no one line can equal
/// as a whole description.
#[test]
fn a_mutant_run_that_could_remove_its_stored_run_or_find_no_text_is_refused_ahead_of_the_install() {
    let fixture = Fixture::new(|workflow| workflow);
    let at = |path: &str| fixture.beside.0.join(path);
    let planned = |stored: PathBuf, expect: &str| {
        let mut caller = fixture.environ.clone();
        environ::set(&mut caller, "EVIDENCE", stored.into());
        environ::set(&mut caller, "CARGO_HOME", at("cargo").into());
        environ::set(&mut caller, "RUSTUP_HOME", "".into());
        fixture.run(&caller, "codec", [BREAKS, expect], |run| {
            let planned = Kani.planned(run, true).map(|_| ());
            planned.map_err(|refused| refused.reason().to_string())
        })
    };
    assert_eq!(planned(at("stored"), EXPECT), Ok(()));
    let release = at("home/.cache/kestrike-kani/0.68.0/home/run");
    fs::create_dir_all(&release).expect("a run below the release");
    std::os::unix::fs::symlink(&release, at("linked")).expect("a link to the run");
    for stored in [
        release,
        at("linked"),
        at("cargo/registry/run"),
        at("home/.rustup/run"),
        at(""),
    ] {
        let refused = planned(stored.clone(), EXPECT).expect_err("an overlap");
        assert!(
            refused.contains("lie one inside the other"),
            "{stored:?}: {refused}"
        );
    }
    for expect in [
        format!("{EXPECT} "),
        format!(" {EXPECT}"),
        format!("{EXPECT}\nmore"),
    ] {
        let refused = planned(at("stored"), &expect).expect_err("no whole description");
        assert!(
            refused.contains("which is one line with no blank"),
            "{refused}"
        );
    }
}

#[test]
fn a_child_has_the_workflow_s_values_and_none_of_the_caller_s_that_shape_a_build() {
    let fixture = Fixture::new(|workflow| workflow);
    let mut caller = fixture.environ.clone();
    let shaping = [
        "RUSTC_WRAPPER",
        "RUSTFLAGS",
        "RUSTUP_TOOLCHAIN",
        "CARGO_ALIAS_KANI",
        "CARGO_BUILD_TARGET_DIR",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER",
        "CARGO_PROFILE_DEV_OPT_LEVEL",
        "CARGO_UNSTABLE_HOST_CONFIG",
        "SPDK_SYS_BINDINGS_ONLY",
        "SPDK_SYS_ARCHIVES",
        "KANI_JOBS",
        "KANI_TOTAL",
        "RUNNER_TEMP",
    ];
    for name in shaping.into_iter().chain(["KANI", "STABLE"]) {
        environ::set(&mut caller, name, "9".into());
    }
    let held = fixture.run(&caller, "codec", [BREAKS, EXPECT], |run| {
        environment(run).map_err(|refused| refused.reason().to_string())
    });
    let held = held.expect("the environment");
    let value = |name: &str| environ::get(&held, name).and_then(|value| value.to_str());
    for name in shaping {
        assert_eq!(value(name), None, "{name}");
    }
    assert_eq!(value("KANI"), Some("0.68.0"));
    assert_eq!(value("STABLE"), Some("1.99.0"));
    assert_eq!(value("CARGO_BUILD_JOBS"), Some("4"));
    assert_eq!(value("HOME"), fixture.beside.0.join("home").to_str());
}

/// A profile's run ends the row as the record's own harness ended: credited, a mismatch where the
/// lane's judge refused the run for that harness, incomplete where the run was stopped, and no verdict
/// where the judge refused it for another reason. Under `--mutant` a run that is no credit leaves no
/// mismatch, since the mutant was not applied.
#[test]
fn a_profile_s_run_ends_the_row_as_the_record_s_own_harness_ended() {
    let fixture = Fixture::new(|workflow| workflow);
    let refused = |code: &'static str, record: Option<&str>, reason: &str| Refused {
        code,
        record: record.map_or(Value::Null, |id| Value::String(id.into())),
        reason: Value::String(reason.into()),
    };
    let lane = |reason: Option<&str>, refusals: Vec<Refused>| {
        let (credited, reason) = match reason {
            None => (true, "null".to_owned()),
            Some(reason) => (false, format!("{reason:?}")),
        };
        let receipt = format!(r#"{{"selection": {{"credited": {credited}, "reason": {reason}}}}}"#);
        let records = credited.then(|| match catalog() {
            Value::Object(catalog) => match catalog.get("records") {
                Some(Value::Array(records)) => records.clone(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        });
        Judged {
            records: records.unwrap_or_default(),
            refusals,
            receipt: json::parse(&receipt).expect("a receipt"),
            imported_sha256: None,
            passed: Vec::new(),
        }
    };
    let ended = |lane: &Judged, mutated: bool| {
        fixture.run(&fixture.environ, "codec", [BREAKS, EXPECT], |run| {
            let weighed = weighed(run, &Kani, lane, &[], mutated, || {
                Kani.search(run.top, &lane.receipt, false)
            });
            let weighed = weighed.map(|ended| (ended.outcome, ended.detail));
            weighed.map_err(|refused| refused.reason().to_string())
        })
    };
    let credited = lane(None, Vec::new());
    let detail = format!("codec: kani credited at {}; {CODEC} ... ok", fixture.head);
    for mutated in [false, true] {
        let wanted = (Outcome::Credited, detail.clone());
        assert_eq!(ended(&credited, mutated), Ok(wanted));
    }
    let missing = format!("{CODEC} has no ok outcome");
    let unmet = |reason: &str| {
        let refusals = vec![
            refused("selection-refused", None, reason),
            refused("zero-executions", None, "the receipt counts no executions"),
            refused("missing-result", Some("codec"), &missing),
        ];
        lane(Some(reason), refusals)
    };
    let reason = format!("{CODEC} fails 2 of 1412 checks (batch 1 of 5)");
    let own = unmet(&reason);
    let detail = format!("codec: kani missing-result: {reason}");
    assert_eq!(ended(&own, false), Ok((Outcome::Mismatch, detail)));
    let outcome = ended(&own, true).map(|(outcome, _)| outcome);
    assert_eq!(outcome, Ok(Outcome::Failure));
    let other = unmet(&format!("{FLOOR} fails 1 of 90 checks (batch 1 of 5)"));
    for mutated in [false, true] {
        let reason = ended(&other, mutated).expect_err("no verdict on the row");
        assert!(
            reason.contains(&format!("the row: {FLOOR} fails")),
            "{reason}"
        );
    }
    let stopped = "the pr run stopped at its deadline";
    for code in ["timeout", "exhausted"] {
        let stopped = lane(Some(stopped), vec![refused(code, None, stopped)]);
        let wanted = (Outcome::Incomplete, format!("codec: kani {code}"));
        assert_eq!(ended(&stopped, false), Ok(wanted));
    }
}
