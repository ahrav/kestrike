//! Holds the trace writers that lay whole model files, the joins' and that of `suffixClosed`, to their committed traces over
//! a stand-in Quint, and to the text of every file they lay.

use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use kestrike_tools::json::{self, Value};

use crate::fixture_writers::{BINARY, top, write_script};
use crate::paths::tests::Scratch;

/// A writer and what its calls of Quint name.
struct Writer {
    tool: &'static str,
    /// The member of a trace's `#meta` that holds its record, and the stem of its case text's module.
    model: &'static str,
    /// The invariant of the run of a witness with a count of steps.
    invariant: fn(&str, usize) -> String,
    /// The member of a state that counts the run's steps.
    turn: &'static str,
    seed: &'static str,
}

const JOINS: Writer = Writer {
    tool: "joins_fixtures",
    model: "joins",
    invariant: |witness, steps| {
        format!("safety and (BOUND == {steps}) and ({witness} iff turn == {steps})")
    },
    turn: "turn",
    seed: "0x1015",
};

/// The runs of `suffixClosed`, which binds its own bound.
const CLOSED: Projection = Projection {
    writer: &Writer {
        tool: "suffix_closed_fixtures",
        model: "suffix",
        invariant: |witness, steps| {
            format!(
                "closedSafety and ({witness} iff turn == {steps}) and (BOUND == 12) and (S::BOUND == 12) \
                 and (S::UNCERTIFIED == 4)"
            )
        },
        turn: "suffixClosed::S::turn",
        seed: "0x5f00",
    },
    mode: &[],
    fixtures: "crates/kestrike/src/storage/closed_replay_fixtures",
    witnesses: &[
        ("witnessClosedReleaseRecovered", 8),
        ("witnessDrainedReleaseRecovered", 8),
    ],
    files: &["suffix.qnt"],
};

/// One projection that a writer makes traces of.
struct Projection {
    writer: &'static Writer,
    /// The words that select it.
    mode: &'static [&'static str],
    fixtures: &'static str,
    /// Each witness with the steps of its recipe.
    witnesses: &'static [(&'static str, usize)],
    files: &'static [&'static str],
}

const CAPTURE_SUFFIX: Projection = Projection {
    writer: &JOINS,
    mode: &[],
    fixtures: "crates/kestrike/src/storage/join_replay_fixtures",
    witnesses: &[
        ("witnessSavedExcluded", 18),
        ("witnessSavedKept", 16),
        ("witnessReuseAfterDurable", 25),
        ("witnessLostMidPass", 11),
        ("witnessRefusedInPass", 12),
    ],
    files: &["joins.qnt", "capture.qnt", "suffix.qnt"],
};

const COVERAGE_PRESERVE: Projection = Projection {
    writer: &JOINS,
    mode: &["--coverage-preserve"],
    fixtures: "crates/kestrike/src/net/takeover_history_tests/join_replay_fixtures",
    witnesses: &[
        ("witnessAckedExcludedRetained", 18),
        ("witnessSuccessorRefusesAcked", 19),
        ("witnessFailedCasRetained", 17),
        ("witnessLostReplyExcluded", 18),
    ],
    files: &["joins.qnt", "coverage.qnt", "preserve.qnt"],
};

const PASS_PUBLICATION: Projection = Projection {
    writer: &JOINS,
    mode: &["--pass-publication"],
    fixtures: "crates/kestrike/src/storage/join_pass_replay_fixtures",
    witnesses: &[
        ("witnessLostBeforeCommit", 19),
        ("witnessUnknownPublishRecovered", 22),
        ("witnessLostAfterCommit", 25),
        ("witnessAppliedBehindLoss", 22),
        ("witnessLostBeforeCommitPaired", 19),
    ],
    files: &["joins.qnt", "capture.qnt", "suffix.qnt", "prefix.qnt"],
};

/// The recipe of `witnessLostMidPass`, as its case text ends.
const LOST_MID_PASS: &str = "  action recipe = any {
    all { turn == 0, bind(0, 1) },
    all { turn == 1, publish(0) },
    all { turn == 2, seal },
    all { turn == 3, blockDone },
    all { turn == 4, bind(1, 2) },
    all { turn == 5, publish(1) },
    all { turn == 6, seal },
    all { turn == 7, blockDone },
    all { turn == 8, start },
    all { turn == 9, lose },
    all { turn == 10, recover },
  }
}
";

/// Replies with the committed trace of the work directory's name, less the writer's own record, and refuses a work
/// directory without the case text and the models.
const STAND_IN: &str = r#"#!/bin/sh
set -eu
root=$(dirname "$0")
printf '%s\n' "${PWD##*/}" "$@" >> "$root/calls"
for file in case.qnt FILES; do
  [ -s "$file" ] || { echo "the work directory lacks $file" >&2; exit 3; }
done
cat "$root/${PWD##*/}.reply" > quint.itf.json
"#;

fn write(top: &Path, projection: &Projection, quint: &OsStr, output: &Path) -> Output {
    let mut command = Command::new(BINARY);
    let writer = projection.writer;
    command.arg(top).arg(writer.tool).args(projection.mode);
    command.arg("--quint").arg(quint);
    command.arg("--output").arg(output);
    command
        .args(["--jobs", "1", "--timeout", "0"])
        .output()
        .unwrap()
}

fn committed(projection: &Projection, witness: &str) -> String {
    let leaf = format!("{witness}.itf.json");
    fs::read_to_string(top().join(projection.fixtures).join(leaf)).unwrap()
}

/// `text`, a committed trace, as Quint wrote it: its `#meta` holds the format and a member the writer drops.
fn raw(text: &str, model: &str) -> String {
    let Value::Object(mut trace) = json::parse_unique(text).unwrap() else {
        panic!("a trace is an object")
    };
    let Some(Value::Object(meta)) = trace.get_mut("#meta") else {
        panic!("a trace holds its #meta")
    };
    assert!(meta.remove(model).is_some());
    meta.insert("description", Value::Bool(true));
    json::dump(&Value::Object(trace))
}

/// The writer's run for `projection` over a stand-in Quint that answers each witness with `reply` of its committed trace
/// and steps. The runs' output lies under `out`.
fn answered(projection: &Projection, reply: impl Fn(String, usize) -> String) -> (Scratch, Output) {
    let scratch = Scratch::new("joins-writer");
    let (quint, output) = (scratch.0.join("quint"), scratch.0.join("out"));
    write_script(
        &quint,
        &STAND_IN.replace("FILES", &projection.files.join(" ")),
    );
    for (witness, steps) in projection.witnesses {
        let raw = raw(&committed(projection, witness), projection.writer.model);
        let told = reply(raw, *steps);
        fs::write(scratch.0.join(format!("{witness}.reply")), told).unwrap();
    }
    let done = write(&top(), projection, quint.as_os_str(), &output);
    (scratch, done)
}

/// Writes the traces of `projection`, holds each to its committed bytes and each run's directory to its models, and
/// returns the scratch directory with the runs' output under `out`.
fn written(projection: &Projection) -> Scratch {
    let (scratch, done) = answered(projection, |committed, _| committed);
    let output = scratch.0.join("out");
    assert_eq!(
        done.status.code(),
        Some(0),
        "{}",
        done.stderr.escape_ascii()
    );
    assert!(done.stdout.is_empty() && done.stderr.is_empty());
    for (witness, steps) in projection.witnesses {
        let written = fs::read_to_string(output.join(format!("{witness}.itf.json"))).unwrap();
        assert!(
            written == committed(projection, witness),
            "{witness} differs from its committed trace"
        );
        for &file in projection.files {
            let laid = fs::read(output.join(witness).join(file)).unwrap();
            assert!(
                laid == model(file),
                "{witness}: {file} differs from the model's"
            );
        }
        let case = fs::read_to_string(output.join(witness).join("case.qnt")).unwrap();
        let bound: Vec<_> = case
            .lines()
            .filter(|line| line.contains("val BOUND ="))
            .collect();
        let own =
            (projection.writer.model == "joins").then(|| format!("  pure val BOUND = {steps}"));
        assert_eq!(bound, Vec::from_iter(own.as_deref()), "{witness}");
    }
    let calls = fs::read_to_string(scratch.0.join("calls")).unwrap();
    // Each argument stands on a line of its own.
    let wanted = projection.witnesses.iter().map(|(witness, steps)| {
        let Writer {
            model,
            invariant,
            seed,
            ..
        } = projection.writer;
        let invariant = invariant(witness, *steps);
        format!(
            "{witness}\nrun\ncase.qnt\n--main\n{model}Case\n--step\nrecipe\n--backend\ntypescript\n--mbt\n\
             --invariant\n{invariant}\n\
             --seed\n{seed}\n--max-samples\n1\n--max-steps\n{steps}\n--n-traces\n1\n\
             --out-itf\nquint.itf.json\n"
        )
    });
    assert_eq!(calls, wanted.collect::<String>());
    scratch
}

fn model(file: &str) -> Vec<u8> {
    fs::read(top().join("quint").join(file)).unwrap()
}

#[test]
fn each_committed_joint_trace_is_written_byte_for_byte_beside_its_models() {
    written(&COVERAGE_PRESERVE);
    let scratch = written(&PASS_PUBLICATION);
    let case = scratch.0.join("out/witnessLostBeforeCommitPaired/case.qnt");
    let again = "\n  val witnessLostBeforeCommitPaired = witnessLostBeforeCommit\n";
    assert!(fs::read_to_string(case).unwrap().contains(again));
    let scratch = written(&CAPTURE_SUFFIX);
    let output = scratch.0.join("out");
    // The case text is the projection's module of `joins.qnt` under another name and with its bound set, with the recipe
    // ahead of its closing brace.
    let joins = String::from_utf8(model("joins.qnt")).unwrap();
    let from = joins.find("module captureSuffix {\n").unwrap();
    let end = from + joins[from..].find("\n}\n").unwrap() + 1;
    let module = joins[from..end]
        .replacen("module captureSuffix {", "module joinsCase {", 1)
        .replacen("  const BOUND: int\n", "  pure val BOUND = 11\n", 1);
    let case = fs::read_to_string(output.join("witnessLostMidPass/case.qnt")).unwrap();
    assert!(case == module + LOST_MID_PASS, "{case}");
}

/// The writer of the closed runs gives each the module `suffixClosed` of the one whole file that it lays, with the recipe.
#[test]
fn each_committed_closed_trace_is_written_byte_for_byte_beside_the_whole_model() {
    let scratch = written(&CLOSED);
    let case = scratch
        .0
        .join("out/witnessDrainedReleaseRecovered/case.qnt");
    let wanted = "module suffixCase {
  import suffixClosed.* from \"./suffix\"
  action recipe = any {
    all { Set(0).contains(turn), fill(1, 1, false) },
    all { Set(1).contains(turn), seal },
    all { Set(2).contains(turn), complete },
    all { Set(3).contains(turn), close },
    all { Set(4).contains(turn), drain(1) },
    all { Set(5).contains(turn), service(1) },
    all { Set(6).contains(turn), lose },
    all { Set(7).contains(turn), recover },
  }
}
";
    assert_eq!(fs::read_to_string(case).unwrap(), wanted);
}

/// A run of full length whose last state repeats the turn ahead of it ends the writer, and no trace is published.
#[test]
fn a_run_whose_last_step_leaves_the_turn_is_refused() {
    for projection in [
        &CAPTURE_SUFFIX,
        &COVERAGE_PRESERVE,
        &PASS_PUBLICATION,
        &CLOSED,
    ] {
        let Writer { tool, turn, .. } = projection.writer;
        let turn = |at: usize| format!("\"{turn}\":{{\"#bigint\":\"{at}\"}}");
        let (scratch, ended) = answered(projection, |committed, steps| {
            assert_eq!(committed.matches(&turn(steps)).count(), 1);
            committed.replace(&turn(steps), &turn(steps - 1))
        });
        let (witness, steps) = projection.witnesses[0];
        let told = String::from_utf8(ended.stderr).unwrap();
        let error = format!("{tool}: {witness}: state {steps} records another turn\n");
        assert_eq!((ended.status.code(), told), (Some(1), error));
        let trace = format!("out/{witness}.itf.json");
        assert!(!scratch.0.join(trace).exists());
    }
}

/// Replies as [`STAND_IN`] does where the invariant states the three values that the model file laid beside the case text
/// binds, and else ends as Quint does over an invariant that is violated.
const BOUND_STAND_IN: &str = r#"#!/bin/sh
set -eu
root=$(dirname "$0")
while [ "$1" != --invariant ]; do shift; done
bound=$(sed -n 's/^  pure val BOUND = \([0-9]*\)$/\1/p' suffix.qnt)
import='s/^  import suffix(BOUND = \([A-Z0-9]*\), UNCERTIFIED = \([0-9]*\)) as S$'
own=$(sed -n "$import/\\1/p" suffix.qnt)
limit=$(sed -n "$import/\\2/p" suffix.qnt)
[ "$own" != BOUND ] || own=$bound
for binding in "BOUND == $bound" "S::BOUND == $own" "S::UNCERTIFIED == $limit"; do
  case "$2" in
    *"($binding)"*) ;;
    *) echo 'error: Invariant violated' >&2; exit 1 ;;
  esac
done
cat "$root/${PWD##*/}.reply" > quint.itf.json
"#;

/// Each binding of the module `suffixClosed`, changed alone in a copy of the model, ends the writer with no trace
/// published: the trace would record the values of the committed text.
#[test]
fn a_closed_run_over_another_binding_than_its_trace_records_is_refused() {
    const OWN: &str = "  pure val BOUND = 12\n";
    const IMPORT: &str = "  import suffix(BOUND = BOUND, UNCERTIFIED = 4) as S\n";
    let text = String::from_utf8(model("suffix.qnt")).unwrap();
    for (from, to, code) in [
        (OWN, OWN, 0),
        (OWN, "  pure val BOUND = 13\n", 1),
        (
            IMPORT,
            "  import suffix(BOUND = 13, UNCERTIFIED = 4) as S\n",
            1,
        ),
        (
            IMPORT,
            "  import suffix(BOUND = BOUND, UNCERTIFIED = 5) as S\n",
            1,
        ),
    ] {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        let scratch = Scratch::new("closed-writer-bound");
        let (quint, output) = (scratch.0.join("stand-in"), scratch.0.join("out"));
        write_script(&quint, BOUND_STAND_IN);
        fs::create_dir(scratch.0.join("quint")).unwrap();
        fs::write(scratch.0.join("quint/suffix.qnt"), text.replace(from, to)).unwrap();
        for (witness, _) in CLOSED.witnesses {
            let raw = raw(&committed(&CLOSED, witness), CLOSED.writer.model);
            fs::write(scratch.0.join(format!("{witness}.reply")), raw).unwrap();
        }
        let ended = write(&scratch.0, &CLOSED, quint.as_os_str(), &output);
        let told = String::from_utf8(ended.stderr).unwrap();
        assert_eq!(ended.status.code(), Some(code), "{to}: {told}");
        assert_eq!(
            told.contains("Invariant violated"),
            code == 1,
            "{to}: {told}"
        );
        for (witness, _) in CLOSED.witnesses {
            let published = output.join(format!("{witness}.itf.json")).exists();
            assert_eq!(published, code == 0, "{to}: {witness}");
        }
    }
}

/// A source that the checkout lacks or that is no UTF-8, and a text of `joins.qnt` that does not hold the projection's
/// module once with one parameter for its bound and the scheduler that the recipes were read against, end the writer ahead
/// of its first run of Quint.
#[test]
fn a_missing_source_or_projection_module_starts_no_quint() {
    const OPENING: &str = "module captureSuffix {\n  const BOUND: int\n";
    let model = |file: &str| fs::read_to_string(top().join("quint").join(file)).unwrap();
    let joins = |new: &str| model("joins.qnt").replacen(OPENING, new, 1).into_bytes();
    let twice = "module captureSuffix {\n}\nmodule captureSuffix {\n  const BOUND: int\n";
    let doubled =
        "/*\nmodule captureSuffix {\n}\n*/\nmodule captureSuffix { \n  const BOUND: int\n";
    let bound = "module captureSuffix {\n  pure val BOUND = 40\n";
    const STEP: &str = "  action step = any {\n";
    const BIND: &str = "any { bind(s, u), publish(s), remove(s), release(s) },";
    let held = "any { all { turn != 1, bind(s, u) }, publish(s), remove(s), release(s) },";
    let scheduler = model("joins.qnt");
    let scheduler = &scheduler[scheduler.find(STEP).unwrap()..];
    let scheduler = &scheduler[..scheduler.find("\n  }\n").unwrap() + 5];
    let commented = format!("/*\n{scheduler}*/\n");
    let held = scheduler.replacen(BIND, held, 1);
    let unread = [held.clone(), commented.clone(), commented + &held];
    let unread = unread.map(|step| {
        model("joins.qnt")
            .replacen(scheduler, &step, 1)
            .into_bytes()
    });
    let [held, step_commented, held_beside_comment] = unread;
    let unread = "captureSuffix: replay recipes have not been checked against this scheduler";
    let bytes = [b"\xff", model("suffix.qnt").as_bytes()].concat();
    let absent = "No such file or directory (os error 2)";
    let refused = "joins_fixtures: joins.qnt";
    for (edited, text, error) in [
        ("suffix.qnt", None, format!("quint/suffix.qnt: {absent}")),
        ("capture.qnt", None, format!("quint/capture.qnt: {absent}")),
        (
            "suffix.qnt",
            Some(bytes),
            "quint/suffix.qnt: invalid utf-8 sequence of 1 bytes from index 0".into(),
        ),
        (
            "joins.qnt",
            Some(joins("module other {\n")),
            format!("{refused} declares no module captureSuffix"),
        ),
        (
            "joins.qnt",
            Some(joins(twice)),
            format!("{refused} opens the module captureSuffix more than once"),
        ),
        (
            "joins.qnt",
            Some(joins(doubled)),
            format!("{refused} opens the module captureSuffix more than once"),
        ),
        ("joins.qnt", Some(held), unread.into()),
        ("joins.qnt", Some(step_commented), unread.into()),
        ("joins.qnt", Some(held_beside_comment), unread.into()),
        (
            "joins.qnt",
            Some(joins(bound)),
            format!("{refused} gives captureSuffix no single parameter BOUND"),
        ),
    ] {
        let scratch = Scratch::new("joins-writer-absent");
        let (quint, output) = (scratch.0.join("stand-in"), scratch.0.join("out"));
        write_script(&quint, STAND_IN);
        fs::create_dir(scratch.0.join("quint")).unwrap();
        for &file in CAPTURE_SUFFIX.files {
            let text = match file == edited {
                true => text.clone(),
                false => Some(model(file).into_bytes()),
            };
            if let Some(text) = text {
                fs::write(scratch.0.join("quint").join(file), text).unwrap();
            }
        }
        let ended = write(&scratch.0, &CAPTURE_SUFFIX, quint.as_os_str(), &output);
        assert_eq!(ended.status.code(), Some(1), "{error}");
        let told = String::from_utf8(ended.stderr).unwrap();
        assert!(told.ends_with(&format!("{error}\n")), "{error}: {told}");
        assert!(!scratch.0.join("calls").exists(), "{error}: Quint ran");
    }
}
