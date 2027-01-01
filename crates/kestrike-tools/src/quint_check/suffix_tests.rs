use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
#[cfg(target_os = "linux")]
use std::{ffi::CString, os::fd::AsRawFd, os::unix::ffi::OsStrExt, thread};

use super::*;
use crate::json::{Object, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::quint_check::case_tests::{array, count, fields, object, text};
use crate::quint_check::keyops::tests::bound;
use crate::quint_check::recorded_tests::{other_blob, unmutated};
use crate::quint_check::sweep_tests::source_text;
use crate::quint_check::{DISPATCH, Refused, SessionModel, judge, names_tests, recorded_tests};

const RECORDED: &str = include_str!("suffix_recorded.json");

fn rows(member: &str) -> Vec<Value> {
    recorded_tests::rows(RECORDED, member).unwrap()
}

static CASES: LazyLock<Vec<Value>> = LazyLock::new(|| rows("cases"));
static STATES: LazyLock<Vec<Value>> = LazyLock::new(|| rows("refusals"));

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn texts(v: &Value) -> Vec<String> {
    array(v).iter().map(|v| text(v).into()).collect()
}

fn argv_text(argv: Vec<OsString>) -> Vec<String> {
    argv.into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect()
}

fn argv(case: &Case) -> Result<Vec<String>, Refusal> {
    let argv = command(
        case,
        OsStr::new("quint"),
        Path::new("/evidence"),
        Some(9999),
        None,
    )?;
    Ok(argv_text(argv))
}

const MODEL: &str = "quint/suffix.qnt";

fn standing() -> String {
    let mut text = source_text(&source(), "suffix.qnt");
    text.truncate(forms::opening_end(text.as_bytes()));
    text
}

fn recorded_model() -> String {
    let (path, id) = recorded_tests::blobs(RECORDED).unwrap().pop().unwrap();
    assert_eq!(path, MODEL);
    id
}

static OTHER: LazyLock<Option<String>> = LazyLock::new(|| {
    let recorded = recorded_model();
    let found = other_blob(&source().join("suffix.qnt"), &recorded)?;
    println!(
        "{MODEL} is blob {found}, recorded {recorded}: passed over are the model's digest and the mutations' application"
    );
    Some(found)
});

/// The file names of a recorded input row, the first with the row's model digest and the second
/// with the digest of the row's `case.qnt` text.
fn recorded_pairs(recorded: &Object) -> Result<Vec<(String, String)>, String> {
    let member = |key: &str| {
        recorded
            .get(key)
            .ok_or_else(|| format!("the input row holds no {key}"))
    };
    let files = texts(member("files")?);
    if files.len() != 2 {
        return Err("the input row names other files than the model and case.qnt".into());
    }
    let model = text(member("model")?).to_owned();
    let case = hexdigest(text(member("case")?).as_bytes());
    Ok(files.into_iter().zip([model, case]).collect())
}

fn texts_match(name: &str, seen: &InputTexts, recorded: &Object, same: bool) -> Result<(), String> {
    let pairs = recorded_pairs(recorded).map_err(|error| format!("{name}: {error}"))?;
    recorded_tests::texts_hold(name, seen, &pairs, "suffix.qnt", same)
}

fn rows_hold(rows: &[(Case, &Object)], source: &Path, same: bool) -> Result<(), String> {
    for (case, row) in rows {
        let name = &case.fields().name;
        let pairs = recorded_pairs(object(row.get("inputs").unwrap()))
            .map_err(|error| format!("{name}: {error}"))?;
        recorded_tests::row_holds(case, &pairs, source, "suffix.qnt", same)?;
    }
    Ok(())
}

fn case_texts_hold(source: &Path, same: bool) -> Result<(), String> {
    rows_hold(&paired(), source, same)
}

/// The cases that a recorded row holds: the family's less those of `added_cases.json`.
fn generated() -> Vec<Case> {
    let mut cases = cases(None).unwrap();
    cases.retain(|case| !names_tests::added(&case.fields().name));
    cases
}

fn paired() -> Vec<(Case, &'static Object)> {
    let generated: Vec<_> = DISPATCH
        .cases(&source())
        .unwrap()
        .into_iter()
        .filter(|c| c.fields().family == FAMILY && !names_tests::added(&c.fields().name))
        .collect();
    assert_eq!(generated.len(), CASES.len());
    generated
        .into_iter()
        .zip(CASES.iter().map(object))
        .map(|(case, row)| {
            let recorded = object(row.get("case").unwrap());
            assert_eq!(case.fields().name, text(recorded.get("name").unwrap()));
            (case, row)
        })
        .collect()
}

#[test]
fn the_cases_follow_the_recorded_cases_in_order_and_each_run_s_twin_departs_by_its_trace() {
    assert_eq!(
        CASES.len(),
        119,
        "recorded case count differs from the reviewed count"
    );
    let pairs = paired();
    let generated = generated();
    assert_eq!(generated.len(), pairs.len());
    let mut departed = Vec::new();
    for ((case, row), raw) in pairs.into_iter().zip(generated) {
        assert_eq!(case, raw);
        let recorded = row.get("case").unwrap();
        assert_eq!(object(recorded).len(), 16);
        if recorded_tests::departs(case.fields(), &fields(recorded)).unwrap() {
            departed.push(case.fields().name.clone());
        }
    }
    let twins: Vec<_> = RUNS
        .iter()
        .map(|row| format!("suffix-run-{}-reached", row.0))
        .filter(|name| !names_tests::added(name))
        .collect();
    assert_eq!(departed, twins);
    assert_eq!(departed.len(), 26);
}

#[test]
fn the_six_longest_searches_and_no_other_case_declare_a_deadline_of_their_own() {
    let own: Vec<(String, Option<Integer>)> = (cases(None).unwrap().iter())
        .map(|case| (case.fields().name.clone(), case.fields().deadline.clone()))
        .filter(|(_, deadline)| deadline.is_some())
        .collect();
    let longest = [
        "suffix-first-entry-on-unit-one-safety",
        "suffix-first-entry-on-unit-two-safety",
        "suffix-chain-one-safety",
        "suffix-chain-two-safety",
        "suffix-closed-first-entry-on-unit-one-safety",
        "suffix-closed-first-entry-on-unit-two-safety",
    ];
    assert_eq!(
        own,
        longest.map(|name| (name.into(), Some(5400_u64.into())))
    );
}

#[test]
fn each_case_s_input_texts_are_the_recorded_texts() {
    assert_eq!(case_texts_hold(&source(), OTHER.is_none()), Ok(()));
}

type Further = (&'static str, &'static str, usize, &'static [&'static str]);

const CLOSED_CASES: &[Further] = &[
    ("typecheck", "", 0, &[]),
    ("first-entry-on-unit-one-safety", "closedSafety", 13, &[]),
    ("first-entry-on-unit-two-safety", "closedSafety", 13, &[]),
    (
        "reach-neverClosedReleaseRecovered",
        "neverClosedReleaseRecovered",
        0,
        &[],
    ),
    (
        "reach-neverDrainedReleaseRecovered",
        "neverDrainedReleaseRecovered",
        0,
        &[],
    ),
    (
        "proved-cut-reach-neverDrainedEntryInCheckpoint",
        "neverDrainedEntryInCheckpoint",
        11,
        &[],
    ),
    (
        "mutant-close-read-ahead-of-the-gate-alone",
        "ClosedReturnUntaken",
        9,
        &["val closedUnderGate = false"],
    ),
    (
        "mutant-placement-granted-with-the-close-unread",
        "ClosedReturnUngranted",
        10,
        &["val closedAtGrant = false"],
    ),
    (
        "mutant-placement-writes-with-the-close-unread",
        "ClosedReleaseUnclaimed",
        11,
        &["val closedAtGrant = false", "val closedAtReceive = false"],
    ),
    (
        "mutant-capture-starts-behind-the-drain",
        "DrainedEntryRetained",
        9,
        &["action publish = { val barred = false all { not(barred), S::publish, keep } }"],
    ),
    (
        "gate-unread-writes-nothing",
        "ClosedReleaseUnclaimed",
        11,
        &["pure val BOUND = 10", "val closedUnderGate = false"],
    ),
    (
        "grant-unread-writes-nothing",
        "ClosedReleaseUnclaimed",
        11,
        &["pure val BOUND = 10", "val closedAtGrant = false"],
    ),
];

const ATTEMPT_CASES: &[Further] = &[
    ("typecheck", "", 0, &[]),
    ("safety", "attemptSafety", 19, &[]),
    ("removed-safety", "attemptSafety", 26, &[]),
    ("reach-neverFreshHit", "neverFreshHit", 0, &[]),
    ("reach-neverRecoveredHit", "neverRecoveredHit", 0, &[]),
    ("reach-neverOldBytesRefused", "neverOldBytesRefused", 0, &[]),
    (
        "reach-neverOldHeaderRefused",
        "neverOldHeaderRefused",
        0,
        &[],
    ),
    (
        "reach-neverRecoveredOldBytesRefused",
        "neverRecoveredOldBytesRefused",
        0,
        &[],
    ),
    (
        "removed-reach-neverRecoveredOldBytesRefused",
        "neverRecoveredOldBytesRefused",
        12,
        &[],
    ),
    (
        "mutant-visit-asks-no-right",
        "ReturnMeetsNoRight",
        4,
        &["val counted = false"],
    ),
    (
        "mutant-visit-and-return-ask-no-right",
        "FreeHoldsNoCommand",
        4,
        &["val counted = false", "val countedAtReturn = false"],
    ),
    (
        "mutant-right-ends-at-the-first-terminal",
        "FreeHoldsNoCommand",
        6,
        &["val last = true"],
    ),
    (
        "mutant-right-ends-at-the-first-terminal-and-loses-the-entry",
        "KeptContractKeepsEntry",
        12,
        &["val last = true"],
    ),
    (
        "mutant-read-asks-no-checksum",
        "StaleAttemptServesNoHit",
        13,
        &["val summed = true"],
    ),
    (
        "mutant-read-asks-the-key-alone",
        "StaleAttemptServesNoHit",
        16,
        &["val named = read.header.key == read.key"],
    ),
    (
        "mutant-hand-off-reads-the-unit-again",
        "StaleAttemptServesNoHit",
        13,
        &["val handed = bytes.get(read.unit)"],
    ),
    (
        "mutant-terminal-ends-the-first-member-alone",
        "RunEndsWhole",
        7,
        &["def members(c: Command): Set[Command] = Set(c)"],
    ),
    (
        "mutant-short-terminal-counts-the-members-ahead-of-the-cut",
        "FailedRunFailsEveryMember",
        6,
        &[
            "if (how != \"good\" and members(c).exists(o => o.id == f.id and members(c).forall(m => m.unit <= o.unit))) { ...f, failed: true } else f",
        ],
    ),
    (
        "mutant-publish-asks-the-other-member",
        "PublishedBehindItsRun",
        8,
        &[
            "filling, fill.sent == 2, commands.forall(c => c.id != second.id), not(right.contains(second.id)), not(fill.failed),",
        ],
    ),
    (
        "early-return-serves-no-hit",
        "StaleAttemptServesNoHit",
        13,
        &["val counted = false", "val countedAtReturn = false"],
    ),
    ("joined-safety", "joinedSafety", 15, &[]),
    (
        "joined-reach-neverBothMembersPublished",
        "neverBothMembersPublished",
        0,
        &[],
    ),
    (
        "joined-reach-neverEndedUnderItsRun",
        "neverEndedUnderItsRun",
        0,
        &[],
    ),
    (
        "joined-reach-neverEndedMemberBesideAnEntry",
        "neverEndedMemberBesideAnEntry",
        0,
        &[],
    ),
    (
        "joined-reach-neverFailedOverItsBytes",
        "neverFailedOverItsBytes",
        0,
        &[],
    ),
    ("joined-reach-neverJoinedHit", "neverJoinedHit", 0, &[]),
];

/// The handoff mutants that write the record out where an action keeps it. The last member of a row is the one
/// assignment that departs from the kept record.
const KEPT_RECORD_CASES: &[Further] = &[
    (
        "transfer-moves-cut",
        "HandoffCutIsExact",
        16,
        &["cut' = lsnHead"],
    ),
    (
        "transfer-moves-cut-at-transfer",
        "TransferKeepsRecord",
        15,
        &["cut' = lsnHead"],
    ),
    (
        "transfer-drops-checkpoint",
        "HandoffCutIsExact",
        16,
        &["base' = Set()"],
    ),
    (
        "transfer-drops-checkpoint-at-transfer",
        "TransferKeepsRecord",
        15,
        &["base' = Set()"],
    ),
    (
        "transfer-lowers-standing-cut",
        "TransferKeepsRecord",
        11,
        &["cut' = if (origin > 0 and not(drainPublished)) start else cut"],
    ),
    (
        "transfer-drops-chain",
        "TransferKeepsRecord",
        13,
        &["chain' = []"],
    ),
    (
        "certify-moves-sealed-cut",
        "TransferKeepsRecord",
        16,
        &["cut' = if (phase == \"sealed\") lsnHead else cut"],
    ),
];

/// The cases of a host loss inside the drain: the witness behind the drain's root, the three mutants, and the run with
/// its twin. The last member of a row is the lines of the model that the case changes.
const DRAIN_LOSS_CASES: &[Further] = &[
    ("handoff-reach-witnessDrainLostDamaged", "unreached", 5, &[]),
    (
        "mutant-drain-loss-drop-without-damage",
        "DrainLossAccountsDamage",
        10,
        &[
            r#"Set("lost", "transferred").contains(phase), named, tick("fallBack"), phase' = "dropped","#,
        ],
    ),
    (
        "mutant-drain-loss-drop-behind-older-damage",
        "DrainLossAccountsDamage",
        11,
        &[
            r#"Set("lost", "transferred").contains(phase), named, tick("fallBack"), phase' = "dropped","#,
        ],
    ),
    (
        "mutant-drain-loss-with-open-block",
        "DrainLossAccountsDamage",
        11,
        &["val sealed = true"],
    ),
    ("run-handoffLostDuringDrainDamaged", "runSafety", 0, &[]),
    (
        "run-handoffLostDuringDrainDamaged-reached",
        "unreached",
        14,
        &[],
    ),
];

fn changed(tree: &str, copy: &str) -> Vec<String> {
    assert_eq!(tree.lines().count(), copy.lines().count());
    let differs = tree
        .lines()
        .zip(copy.lines())
        .filter(|(old, new)| old != new);
    differs.map(|(_, new)| new.trim().to_owned()).collect()
}

/// The listed cases whose name `own` takes, each with its texts, its command and its count of states. No text is
/// rendered for any other case.
fn further(own: impl Fn(&str) -> bool) -> Vec<(CaseFields, InputTexts, String, usize)> {
    let listed = cases(None).unwrap().into_iter();
    let own = listed.filter(|case| own(&case.fields().name));
    own.map(|case| {
        let f = case.fields();
        let depth = f.depth.as_ref().map(|depth| depth.as_str().to_owned());
        let states = depth.or(f
            .trace
            .as_ref()
            .or(f.after.as_ref())
            .map(Integer::to_string));
        let states = states.map_or(0, |states| states.parse().unwrap());
        let texts = inputs(&case, &source()).unwrap();
        (f.clone(), texts, argv(&case).unwrap().join(" "), states)
    })
    .collect()
}

fn searched(f: &CaseFields) -> String {
    let head = "quint verify case.qnt --main suffixCase --server-endpoint 127.0.0.1:9999 --backend tlc \
                --tlc-config /evidence/tlc.json --invariant";
    let step = if f.recipe.is_empty() {
        f.step.clone()
    } else {
        Some("recipe".into())
    };
    let step = step.map_or(String::new(), |step| format!(" --step {step}"));
    format!("{head} {}{step}", f.invariant.as_deref().unwrap())
}

/// The action that the text `frame` of `case.qnt` schedules at each of its `bound` turns. `extra` is the whole text
/// between the model's import and that schedule.
fn scheduled<'a>(name: &str, frame: &'a str, bound: usize, extra: &str) -> Vec<&'a str> {
    let opening = format!(
        "module suffixCase {{\n  import suffix(BOUND = {bound}, UNCERTIFIED = 4).* from \"./suffix\"\n{extra}  \
         action recipe = any {{\n"
    );
    let lines = frame.strip_prefix(&opening).expect(name);
    let lines = lines.strip_suffix("  }\n}\n").expect(name);
    let mut turns = vec![""; bound];
    for line in lines.lines() {
        let line = line.strip_prefix("    all { Set(").expect(name);
        let line = line.strip_suffix(" },").expect(name);
        let (at, action) = line.split_once(").contains(turn), ").expect(name);
        for turn in at.split(", ") {
            let turn = &mut turns[turn.parse::<usize>().unwrap()];
            assert_eq!(std::mem::replace(turn, action), "", "{name}");
        }
    }
    turns
}

#[test]
fn the_closed_cases_check_the_second_module_of_the_whole_file_and_no_other_case_reads_it() {
    let whole = source_text(&source(), "suffix.qnt");
    let pinned = "module suffixClosed {\n  pure val BOUND = 12\n  import suffix(BOUND = BOUND, UNCERTIFIED = 4) as S\n";
    assert_eq!(whole.matches(pinned).count(), 1);
    let found = further(|name| name.starts_with("suffix-closed-") && name != CLOSED_REPLAY);
    assert_eq!(found.len(), CLOSED_CASES.len());
    for ((f, texts, argv, states), &(name, invariant, count, lines)) in
        found.iter().zip(CLOSED_CASES)
    {
        assert_eq!(f.name, format!("suffix-closed-{name}"));
        assert_eq!(f.invariant.as_deref().unwrap_or_default(), invariant);
        assert_eq!(*states, count, "{name}");
        assert!(f.recipe.is_empty() || f.recipe.len() + 1 == count, "{name}");
        let [(model, text), (_, frame)] = &texts[..] else {
            panic!("{name}: two texts")
        };
        assert_eq!(model, "suffix.qnt");
        assert_eq!(changed(&whole, text), lines, "{name}");
        let recipe: Vec<&str> = f.recipe.iter().map(String::as_str).collect();
        let recipe = grouped(Some(&recipe));
        assert_eq!(
            *frame,
            format!(
                "module suffixCase {{\n  import suffixClosed.* from \"./suffix\"\n{recipe}}}\n"
            )
        );
        if name == "typecheck" {
            assert_eq!(argv, "quint typecheck suffix.qnt");
        } else {
            assert_eq!(*argv, searched(f), "{name}");
        }
    }
    for case in cases(None).unwrap() {
        let f = case.fields();
        if f.command != Command::Replay && !f.name.starts_with("suffix-closed-") {
            let texts = inputs(&case, &source()).unwrap();
            assert!(!texts[0].1.contains("module suffixClosed"), "{}", f.name);
        }
    }
}

#[test]
fn the_attempt_cases_check_their_own_model_over_the_first_module_under_each_case_s_bound() {
    let model = source_text(&source(), "attempt.qnt");
    let found = further(|name| name.starts_with("suffix-attempt-"));
    assert_eq!(found.len(), ATTEMPT_CASES.len());
    for ((f, texts, argv, states), &(name, invariant, count, lines)) in
        found.iter().zip(ATTEMPT_CASES)
    {
        assert_eq!(f.name, format!("suffix-attempt-{name}"));
        assert_eq!(f.invariant.as_deref().unwrap_or_default(), invariant);
        assert_eq!(*states, count, "{name}");
        assert!(f.recipe.is_empty() || f.recipe.len() + 1 == count, "{name}");
        let [(suffix, first), (file, text), (_, frame)] = &texts[..] else {
            panic!("{name}: three texts")
        };
        assert_eq!(
            (suffix.as_str(), file.as_str()),
            ("suffix.qnt", "attempt.qnt")
        );
        assert_eq!(*first, standing(), "{name}");
        assert_eq!(changed(&model, text), lines, "{name}");
        let bound = match (f.trace.is_some(), name.starts_with("removed-")) {
            (true, _) => count - 1,
            (_, true) => 25,
            _ if name.starts_with("early-") => 12,
            _ if name.starts_with("joined-") => 14,
            _ => 18,
        };
        let opening = format!(
            "module suffixCase {{\n  import attempt(BOUND = {bound}).* from \"./attempt\"\n"
        );
        assert!(frame.starts_with(&opening), "{name}: {frame}");
        assert_eq!(
            frame.contains("all { turn >= 11, step }"),
            name.starts_with("removed-")
        );
        assert_eq!(
            frame.contains("  action joinedStep = any {"),
            name.starts_with("joined-")
        );
        assert_eq!(frame.contains("  action recipe = any {"), f.trace.is_some());
        if name == "typecheck" {
            assert_eq!(argv, "quint typecheck attempt.qnt");
        } else {
            assert_eq!(*argv, searched(f), "{name}");
        }
    }
}

#[test]
fn each_kept_record_case_writes_one_member_of_the_record_otherwise_and_keeps_every_other() {
    let whole = standing();
    let body = |head: &str| {
        let (_, rest) = whole.split_once(head).expect(head);
        rest.split_once('}').expect(head).0.trim().to_owned()
    };
    // The writes of `sameRecord` in the model, with those of `sameStore` in the place of its name.
    let store = body("  action sameStore = all {");
    let record = body("  action sameRecord = all {").replacen("sameStore,", &store, 1);
    let kept: Vec<&str> = record.split(',').map(str::trim).collect();
    let listed = cases(None).unwrap();
    let edits: Vec<&Case> = listed
        .iter()
        .filter(|case| {
            let mut mutations = case.fields().mutations.iter();
            mutations.any(|(old, new)| old.contains("sameRecord") && !new.contains("sameRecord"))
        })
        .collect();
    let names: Vec<&str> = edits.iter().map(|case| &*case.fields().name).collect();
    let rows = KEPT_RECORD_CASES.iter();
    let rows: Vec<String> = rows.map(|row| format!("suffix-mutant-{}", row.0)).collect();
    assert_eq!(names, rows);
    let drained = &named(&listed, "suffix-run-handoffCutExact").recipe;
    let sealed = &named(&listed, "suffix-run-handoffSealed").recipe;
    let completed = "nondet b = pending.oneOf() complete(b)";
    let standing_road = [
        "lose",
        "recover",
        "fill(1, 1, false)",
        "seal",
        completed,
        "certify",
        "publish",
        "stopFills",
        "stopMutations",
        "transfer",
    ];
    // The split record of Y ends at the reserved end, so the first tenure's cut stands there and the second hands it over.
    let chained = [
        "fill(1, 1, false)",
        "seal",
        completed,
        "certify",
        "fill(2, 2, true)",
        "seal",
        "publish",
        "lose",
        "recover",
        "stopFills",
        "stopMutations",
        "transfer",
    ];
    for (case, &(name, invariant, count, departs)) in edits.into_iter().zip(KEPT_RECORD_CASES) {
        let f = case.fields();
        if let Some(stem) = name.strip_suffix("-at-transfer") {
            let recovery = named(&listed, &format!("suffix-mutant-{stem}"));
            assert_eq!(f.mutations, recovery.mutations, "{name}");
        }
        assert_eq!(f.invariant.as_deref(), Some(invariant), "{name}");
        assert_eq!(f.trace, Some(Integer::from(count)), "{name}");
        assert_eq!(argv(case).unwrap().join(" "), searched(f), "{name}");
        match name {
            "transfer-lowers-standing-cut" => assert_eq!(f.recipe, standing_road),
            "transfer-drops-chain" => assert_eq!(f.recipe, chained),
            "certify-moves-sealed-cut" => assert_eq!(f.recipe, sealed[..count - 1]),
            _ => assert_eq!(f.recipe, drained[..count - 1], "{name}"),
        }
        let texts = inputs(case, &source()).unwrap();
        let [(model, text), (file, frame)] = &texts[..] else {
            panic!("{name}: two texts")
        };
        assert_eq!((&**model, &**file), ("suffix.qnt", "case.qnt"), "{name}");
        assert_eq!(f.recipe, scheduled(name, frame, count - 1, ""), "{name}");
        let ([(old, _)], [write]) = (&f.mutations[..], departs) else {
            panic!("{name}: one write of one edit departs")
        };
        let (variable, _) = write.split_once("' = ").expect(name);
        let own = format!("{variable}' = {variable}");
        let mut written = kept.clone();
        let at = written.iter().position(|kept| *kept == own).expect(name);
        written[at] = write;
        let line = whole
            .lines()
            .find(|line| line.contains(&**old))
            .expect(name);
        let line = line.trim().replacen("sameRecord", &written.join(", "), 1);
        assert_eq!(changed(&whole, text), [line], "{name}");
    }
}

#[test]
fn each_drain_loss_case_loses_the_host_ahead_of_the_transfer_over_the_model_with_its_one_edit() {
    let whole = standing();
    let of_a_drain_loss = ["drain-loss", "DrainLost", "DuringDrainDamaged"];
    let found = further(|name| of_a_drain_loss.iter().any(|part| name.contains(part)));
    assert_eq!(found.len(), DRAIN_LOSS_CASES.len());
    // The exit's own publish cuts at LSN 1, and X's REMOVE is sealed in block 1 and pending.
    let completed = "nondet b = pending.oneOf() complete(b)";
    let evicted = "nondet r = live.filter(x => x.key == 1).oneOf() evict(r)";
    let published = [
        "fill(1, 1, false)",
        "seal",
        completed,
        "stopFills",
        "publish",
        evicted,
        "seal",
    ];
    let damaged = [
        completed,
        "certify",
        "corrupt(1)",
        "lose",
        "fallBack",
        "recover",
    ];
    let unsealed = [
        "fill(1, 1, false)",
        "seal",
        completed,
        "certify",
        "stopFills",
        "publish",
        evicted,
        "stopMutations",
        "lose",
        "recover",
    ];
    let outcome = r#"ev == "coldOpen" and recovered == Set() and live == Set() and not(named) and drainLoss.phase == "published""#;
    let rooted = r#"module suffixCase {
  import suffix(BOUND = 14, UNCERTIFIED = 4).* from "./suffix"
  action prefix = any {
    all { turn == 0, fill(1, 1, false) },
    all { turn == 1, seal },
    all { turn == 2, nondet b = pending.oneOf() complete(b) },
    all { turn == 3, certify },
  }
  action prefixed = any { prefix, all { turn >= 4, drainStep } }
  val unreached = not(witnessDrainLostDamaged)
}
"#;
    for ((f, texts, argv, states), &(name, invariant, count, lines)) in
        found.iter().zip(DRAIN_LOSS_CASES)
    {
        assert_eq!(f.name, format!("suffix-{name}"));
        assert_eq!(f.invariant.as_deref(), Some(invariant), "{name}");
        assert_eq!(*states, count, "{name}");
        assert_eq!(*argv, searched(f), "{name}");
        let [(model, text), (file, frame)] = &texts[..] else {
            panic!("{name}: two texts")
        };
        assert_eq!((&**model, &**file), ("suffix.qnt", "case.qnt"), "{name}");
        assert_eq!(changed(&whole, text), lines, "{name}");
        let (recipe, extra) = match name {
            "handoff-reach-witnessDrainLostDamaged" => {
                assert_eq!(*frame, rooted);
                assert!(argv.ends_with(" --step prefixed"), "{argv}");
                continue;
            }
            "mutant-drain-loss-drop-without-damage" => (
                [&published[..], &["lose", "fallBack"]].concat(),
                String::new(),
            ),
            // Block 0 holds X's INSERT, which the exit's publish at cut 1 took into the checkpoint.
            "mutant-drain-loss-drop-behind-older-damage" => (
                [&published[..], &["corrupt(0)", "lose", "fallBack"]].concat(),
                String::new(),
            ),
            "mutant-drain-loss-with-open-block" => (unsealed.to_vec(), String::new()),
            "run-handoffLostDuringDrainDamaged" => (
                [&published[..], &damaged].concat(),
                format!("  val runSafety = safety and (turn == 13 implies ({outcome}))\n"),
            ),
            "run-handoffLostDuringDrainDamaged-reached" => (
                [&published[..], &damaged].concat(),
                format!("  val unreached = not(turn == 13 and ({outcome}))\n"),
            ),
            _ => panic!("{name}: no schedule stands here for it"),
        };
        assert_eq!(f.recipe, recipe, "{name}");
        let turns = scheduled(name, frame, recipe.len(), &extra);
        assert_eq!(turns, recipe, "{name}");
    }
}

#[test]
fn each_chain_search_reads_the_first_module_behind_its_root_and_the_second_one_reserves_one_block()
{
    let listed = cases(None).unwrap();
    let inputs = |name: &str| {
        inputs(
            &Case::try_from(named(&listed, name).clone()).unwrap(),
            &source(),
        )
    };
    let whole = standing();
    let reserves = "  pure val RESERVE = 3\n";
    assert_eq!(whole.matches(reserves).count(), 1);
    let short = whole.replace(reserves, "  pure val RESERVE = 1\n");
    let mut names = Vec::new();
    for (chain, model, lost, witness) in [
        ("one", &whole, 1, "witnessClosedBlock"),
        ("two", &short, 2, "witnessFourSuffixes"),
    ] {
        let safety = format!("suffix-chain-{chain}-safety");
        let reach = format!("suffix-chain-{chain}-reach-{witness}");
        let texts = [&safety, &reach].map(|name| inputs(name).unwrap());
        for text in &texts {
            assert_eq!(
                &text[0],
                &("suffix.qnt".to_owned(), model.clone()),
                "{chain}"
            );
            assert_eq!(text[1].1.matches("lose }").count(), lost, "{chain}");
            assert!(text[1].1.contains("all { turn >= 8, step }"), "{chain}");
            assert!(text[1].1.contains("suffix(BOUND = 20, UNCERTIFIED = 4)"));
        }
        assert!(
            texts[1][1]
                .1
                .contains(&format!("val unreached = not({witness})\n"))
        );
        let [safety_f, reach_f] = [&safety, &reach].map(|name| named(&listed, name));
        assert_eq!(safety_f.depth, Some(Depth::after(&Integer::from(20u64))));
        assert_eq!(safety_f.invariant.as_deref(), Some("safety"));
        assert_eq!(reach_f.after, Some(Integer::from(9u64)));
        names.extend([safety, reach]);
    }
    let chains = listed.iter().map(|case| case.fields().name.clone());
    let chains: Vec<_> = chains
        .filter(|name| name.starts_with("suffix-chain-"))
        .collect();
    assert_eq!(chains, names);
}

#[test]
fn no_value_of_the_file_s_second_module_takes_the_name_of_one_of_its_first() {
    let whole = source_text(&source(), "suffix.qnt");
    let (first, second) = whole.split_at(standing().len());
    let values = |text: &str| -> std::collections::BTreeSet<String> {
        let named = |line: &str| {
            let line = line.strip_prefix("  ")?;
            let line = line.strip_prefix("pure ").unwrap_or(line);
            let name = line.strip_prefix("val ")?;
            Some(name.split([' ', ':']).next()?.to_owned())
        };
        text.lines().filter_map(named).collect()
    };
    let (first, second) = (values(first), values(second));
    assert!(first.contains("safety") && second.contains("closedSafety"));
    assert_eq!(first.intersection(&second).count(), 0);
}

#[test]
fn a_model_with_another_blob_holds_each_case_text_and_passes_over_its_digest_and_mutations() {
    let tree = standing();
    let appended = Scratch::new("quint-suffix-appended");
    fs::write(
        appended.0.join("suffix.qnt"),
        format!("{tree}// another blob\n"),
    )
    .unwrap();
    let file = appended.0.join("suffix.qnt");
    assert!(other_blob(&file, &recorded_model()).is_some());
    assert_eq!(case_texts_hold(&appended.0, false), Ok(()));
    let error = case_texts_hold(&appended.0, true).unwrap_err();
    assert_eq!(
        error,
        "suffix-typecheck: suffix.qnt differs from its recorded digest"
    );

    let pairs = paired();
    let mutated = pairs
        .iter()
        .position(|(case, _)| !case.fields().mutations.is_empty())
        .unwrap();
    let last = pairs.len() - 1;
    assert!(0 < mutated && mutated < last, "three places of the list");
    for at in [0, mutated, last] {
        let (case, row) = &pairs[at];
        let name = &case.fields().name;
        let inputs = object(row.get("inputs").unwrap());
        // Each plant stands at its row's place in the whole list, with every other row as recorded.
        let held = |inputs: Object| {
            let mut planted = (*row).clone();
            planted.insert("inputs", Value::Object(inputs));
            let mut rows: Vec<(Case, &Object)> = pairs.clone();
            rows[at].1 = &planted;
            rows_hold(&rows, &appended.0, false)
        };
        assert_eq!(held(inputs.clone()), Ok(()), "{name}");
        let mut other_text = inputs.clone();
        other_text.insert("case", Value::String("module other {}\n".into()));
        assert_eq!(
            held(other_text),
            Err(format!("{name}: case.qnt differs from its recorded digest"))
        );
        let mut other_name = inputs.clone();
        let files = ["suffix.qnt", "casf.qnt"].map(|file| Value::String(file.into()));
        other_name.insert("files", Value::Array(files.into()));
        assert_eq!(
            held(other_name),
            Err(format!("{name}: the input texts differ in name"))
        );
        for digest in [None, Some("")] {
            let mut malformed = inputs.clone();
            let error = match digest {
                None => {
                    malformed.remove("model");
                    format!("{name}: the input row holds no model")
                }
                Some(digest) => {
                    malformed.insert("model", Value::String(digest.into()));
                    format!("{name}: the recorded digest of suffix.qnt is no SHA-256")
                }
            };
            assert_eq!(held(malformed), Err(error));
        }
    }

    let generated = generated();
    let mutant = generated
        .iter()
        .find(|case| !case.fields().mutations.is_empty())
        .unwrap();
    let lacking = Scratch::new("quint-suffix-lacking");
    fs::write(lacking.0.join("suffix.qnt"), "module suffix {}\n").unwrap();
    assert_eq!(case_texts_hold(&lacking.0, false), Ok(()));
    assert_eq!(
        DISPATCH.inputs(mutant, &lacking.0).unwrap_err().to_string(),
        format!("{}: mutation target is not unique", mutant.fields().name)
    );
}

#[test]
fn each_case_s_argv_is_the_recorded_argv() {
    for (case, row) in paired() {
        let argv = DISPATCH
            .command(
                &case,
                OsStr::new("quint"),
                Path::new("/evidence"),
                Some(9999),
                None,
            )
            .unwrap();
        let seen = argv_text(argv);
        let recorded = texts(row.get("argv").unwrap());
        assert_eq!(seen, recorded, "{}", case.fields().name);
    }
}

fn unhex(digits: &str) -> Vec<u8> {
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).unwrap())
        .collect()
}

const STRAY_TARGET: &str = "stray: mutation target is not unique";

fn refusal<T>(given: Result<T, Refusal>, args: &Value) -> Result<String, String> {
    match given {
        Ok(_) => Err(format!("no refusal for {args:?}")),
        Err(refusal) => Ok(refusal.to_string()),
    }
}

fn agree<T: PartialEq + std::fmt::Debug>(
    seen: &T,
    recorded: &T,
    args: &Value,
) -> Result<(), String> {
    if seen == recorded {
        return Ok(());
    }
    Err(format!(
        "{seen:?} differs from the recorded {recorded:?} for {args:?}"
    ))
}

/// Compares each row of `rows` under `label` and returns the counts of rows run and passed over.
/// A row with no model of its own reads the model in `tree`. While `other` says that model has
/// another blob than the recorded one, such a row with mutations runs without them where it is an
/// `inputs` row recorded as `ok`, and is passed over where it is an `inputs` row recorded as
/// [`STRAY_TARGET`]; every other row is compared as recorded.
fn compared(
    rows: &[Value],
    tree: &Path,
    other: bool,
    label: &str,
) -> Result<(usize, usize), String> {
    let (mut ran, mut passed_over) = (0, 0);
    for row in rows
        .iter()
        .map(object)
        .filter(|row| text(row.get("label").unwrap()) == label)
    {
        let args = row.get("args").unwrap();
        let case = Case::try_from(fields(args)).unwrap();
        let same = !(other && matches!(row.get("model").unwrap(), Value::Null));
        let drifted = !same && !case.fields().mutations.is_empty();
        let kind = text(row.get("kind").unwrap());
        let result = text(row.get("result").unwrap());
        let case = match (drifted, kind, result) {
            (true, "inputs", STRAY_TARGET) => {
                passed_over += 1;
                continue;
            }
            (true, "inputs", "ok") => unmutated(&case).unwrap(),
            _ => case,
        };
        ran += 1;
        let made = match row.get("model").unwrap() {
            Value::Null => None,
            model => Some((Scratch::new("quint-suffix-model"), text(model))),
        };
        let dir = made
            .as_ref()
            .map_or_else(|| tree.to_path_buf(), |(dir, _)| dir.0.clone());
        if let Some((dir, model)) = &made
            && *model != "absent"
        {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(dir.0.join("suffix.qnt"))
                .unwrap();
            file.write_all(&unhex(model)).unwrap();
        }
        let path = dir.join("suffix.qnt");
        match (kind, result) {
            ("inputs", "ok") => {
                let recorded = object(row.get("inputs").unwrap());
                let seen =
                    inputs(&case, &dir).map_err(|refusal| format!("{refusal} for {args:?}"))?;
                texts_match("stray", &seen, recorded, same)
                    .map_err(|error| format!("{error} for {args:?}"))?;
            }
            ("inputs", "raises FileNotFoundError") => agree(
                &refusal(inputs(&case, &dir), args)?,
                &format!(
                    "stray: {}: No such file or directory (os error 2)",
                    path.display()
                ),
                args,
            )?,
            ("inputs", "raises UnicodeDecodeError") => agree(
                &refusal(inputs(&case, &dir), args)?,
                &format!(
                    "stray: {}: stream did not contain valid UTF-8",
                    path.display()
                ),
                args,
            )?,
            ("inputs", message) => {
                agree(
                    &refusal(inputs(&case, &dir), args)?,
                    &message.to_owned(),
                    args,
                )?;
            }
            ("command", "ok") => {
                let recorded = array(row.get("argv").unwrap());
                if recorded.contains(&Value::Null) {
                    let nulls: Vec<_> = recorded.iter().map(|v| v == &Value::Null).collect();
                    let last = recorded.len() - 1;
                    assert_eq!(nulls.iter().filter(|&&null| null).count(), 1);
                    assert!(nulls[last] && text(&recorded[last - 1]) == "--invariant");
                    agree(
                        &refusal(argv(&case), args)?,
                        &"stray: a suffix command needs an invariant".to_owned(),
                        args,
                    )?;
                } else {
                    let recorded: Vec<_> = recorded.iter().map(|v| text(v).to_owned()).collect();
                    let seen = argv(&case).map_err(|refusal| format!("{refusal} for {args:?}"))?;
                    agree(&seen, &recorded, args)?;
                }
            }
            other => return Err(format!("unknown state row {other:?}")),
        }
    }
    Ok((ran, passed_over))
}

/// Checks each state row of `label` on the tree's model.
fn check(label: &str, expected_count: usize) {
    let (ran, passed_over) = compared(&STATES, &source(), OTHER.is_some(), label).unwrap();
    assert_eq!(ran + passed_over, expected_count, "{label}");
    assert!(ran > 0, "{label}: no row ran");
}

/// `rows` with the member `key` of the row at `index` set to `value`.
fn planted(rows: &[Value], index: usize, key: &str, value: Value) -> Vec<Value> {
    let mut rows = rows.to_vec();
    let Value::Object(row) = &mut rows[index] else {
        panic!("row {index} is no object");
    };
    row.insert(key, value);
    rows
}

/// The indexes of the `mutation` rows of [`STATES`] recorded with `result`.
fn mutation_rows(result: &str) -> Vec<usize> {
    let member = |row: &Value, key: &str| text(object(row).get(key).unwrap()).to_owned();
    (0..STATES.len())
        .filter(|&at| member(&STATES[at], "label") == "mutation")
        .filter(|&at| member(&STATES[at], "result") == result)
        .collect()
}

fn state_case(at: usize) -> Case {
    Case::try_from(fields(object(&STATES[at]).get("args").unwrap())).unwrap()
}

/// The tree's model as another blob that holds no mutation target of a `mutation` row recorded as
/// `ok`: each of those rows refuses its mutations on this model.
fn drifted_model() -> String {
    let tree = standing();
    let mut drifted = format!("{tree}// another blob\n");
    for at in mutation_rows("ok") {
        for (target, _) in &state_case(at).fields().mutations {
            drifted = drifted.replace(target.as_str(), "");
        }
    }
    drifted
}

#[test]
fn a_model_with_another_blob_passes_over_the_stray_target_refusals_alone() {
    let appended = Scratch::new("quint-suffix-states");
    fs::write(appended.0.join("suffix.qnt"), drifted_model()).unwrap();
    assert!(other_blob(&appended.0.join("suffix.qnt"), &recorded_model()).is_some());
    let (strays, oks) = (mutation_rows(STRAY_TARGET), mutation_rows("ok"));
    assert_eq!((strays.len(), oks.len()), (3, 2));
    for &at in &oks {
        assert_eq!(
            inputs(&state_case(at), &appended.0)
                .unwrap_err()
                .to_string(),
            STRAY_TARGET,
            "row {at}: the model lost a target of the row's mutations"
        );
    }
    let mutation = |rows: &[Value]| compared(rows, &appended.0, true, "mutation");
    assert_eq!(mutation(&STATES), Ok((2, 3)));
    let (stray, ok) = (strays[0], oks[0]);
    for (index, other) in [
        (stray, "raises FileNotFoundError"),
        (stray, "stray: another refusal"),
        (ok, "stray: another refusal"),
        (ok, "raises UnicodeDecodeError"),
    ] {
        let rows = planted(&STATES, index, "result", Value::String(other.into()));
        let error = mutation(&rows).unwrap_err();
        assert!(
            error.contains("differs from the recorded"),
            "row {index} as {other}: {error}"
        );
    }
    let unknown = planted(&STATES, stray, "kind", Value::String("command".into()));
    assert_eq!(
        mutation(&unknown).unwrap_err(),
        format!("unknown state row (\"command\", {STRAY_TARGET:?})")
    );
    let mut named = Vec::new();
    for &at in &oks {
        let row = object(&STATES[at]);
        let mut other_text = object(row.get("inputs").unwrap()).clone();
        other_text.insert("case", Value::String("module other {}\n".into()));
        let rows = planted(&STATES, at, "inputs", Value::Object(other_text));
        let args = row.get("args").unwrap();
        let error = format!("stray: case.qnt differs from its recorded digest for {args:?}");
        assert_eq!(mutation(&rows), Err(error.clone()), "row {at}");
        named.push(error);
    }
    assert_ne!(named[0], named[1], "each mismatch names its own row");
}

/// On a model with another blob, a row with mutations whose recorded result is a refusal other
/// than [`STRAY_TARGET`] is compared: the gate accepts the refusal the row records and reports
/// any other.
#[test]
fn a_model_with_another_blob_compares_a_refusal_other_than_the_stray_target_s() {
    let undecodable = Scratch::new("quint-suffix-undecodable");
    fs::write(undecodable.0.join("suffix.qnt"), [0xff, b'\n']).unwrap();
    let (strays, oks) = (mutation_rows(STRAY_TARGET), mutation_rows("ok"));
    let mutation = |rows: &[Value]| compared(rows, &undecodable.0, true, "mutation");
    let recorded_as = |result: &str| {
        let result = Value::String(result.into());
        let refused = planted(&STATES, strays[1], "result", result.clone());
        let refused = planted(&refused, oks[0], "result", result);
        [strays[0], strays[1], oks[0]].map(|at| refused[at].clone())
    };
    assert_eq!(
        mutation(&recorded_as("raises UnicodeDecodeError")),
        Ok((2, 1)),
        "the two rows that record the model's refusal ran and held"
    );
    for other in ["raises FileNotFoundError", "stray: another refusal"] {
        let error = mutation(&recorded_as(other)).unwrap_err();
        assert!(
            error.contains("differs from the recorded"),
            "{other}: {error}"
        );
    }
}

#[test]
fn a_mutation_target_must_occur_once_in_the_text_the_earlier_mutations_leave() {
    check("mutation", 5);
}

#[test]
fn a_recipe_adds_one_branch_for_each_distinct_action_in_first_appearance_order() {
    check("recipe", 2);
}

#[test]
fn each_constant_binds_its_setting_or_its_default_in_constant_order() {
    check("settings", 6);
}

#[test]
fn a_missing_or_undecodable_model_refuses_and_line_ends_become_line_feeds() {
    check("model", 3);
}

#[test]
fn a_verify_steps_under_the_recipe_or_a_nonempty_step_and_names_an_invariant() {
    check("command", 7);
    assert_eq!(STATES.len(), 5 + 2 + 6 + 3 + 7);
}

fn named<'c>(cases: &'c [Case], name: &str) -> &'c CaseFields {
    cases
        .iter()
        .map(Case::fields)
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("no case {name}"))
}

#[test]
fn original_mutants_use_their_runs_settings_and_the_selected_recipe() {
    let generated = cases(None).unwrap();
    let mut own = 0;
    for &(name, run, property, mutations) in MUTANTS {
        let f = named(&generated, &format!("suffix-mutant-{name}"));
        let run = named(&generated, &format!("suffix-run-{run}"));
        match MUTANT_RECIPES.iter().find(|row| row.0 == name) {
            Some(&(_, recipe)) => {
                own += 1;
                assert_eq!(f.recipe, recipe.concat(), "{name}");
            }
            None => assert_eq!(f.recipe, run.recipe, "{name}"),
        }
        let bound = ("BOUND".to_owned(), f.recipe.len().to_string());
        assert_eq!(f.settings.entries()[0], bound, "{name}");
        assert_eq!(
            f.settings.entries()[1..],
            run.settings.entries()[1..],
            "{name}"
        );
        assert_eq!(f.invariant.as_deref(), Some(property), "{name}");
        let pairs: Vec<_> = mutations
            .iter()
            .map(|&(old, new)| (old.to_owned(), new.to_owned()))
            .collect();
        assert_eq!(f.mutations, pairs, "{name}");
    }
    assert_eq!(own, MUTANT_RECIPES.len());
    for &(run, _) in RUN_SETTINGS {
        assert!(RUNS.iter().any(|row| row.0 == run), "{run}");
    }
}

#[test]
fn every_run_s_twin_and_every_mutant_declares_its_recipe_s_length_plus_one_states() {
    let mut generated = cases(None).unwrap();
    generated.retain(|case| !case.fields().name.starts_with(CLOSED) && !attempt::owns(case));
    for case in &generated {
        let f = case.fields();
        if !f.recipe.is_empty() {
            let bound = &f.settings.entries()[0];
            assert_eq!(
                bound,
                &("BOUND".into(), f.recipe.len().to_string()),
                "{}",
                f.name
            );
        }
    }
    let tables = [
        RUNS,
        HANDOFF_RUNS,
        RING_RUNS,
        COMMAND_RUNS,
        COMPLETED_RUNS,
        DRAIN_LOSS_RUNS,
    ];
    assert_eq!(tables.map(<[_]>::len), [33, 7, 14, 2, 2, 1]);
    let runs = tables.into_iter().flatten();
    let twins = runs.clone().map(|row| row.0);
    let twins = twins.map(|run| format!("suffix-run-{run}-reached"));
    let mutants = MUTANTS.iter().map(|row| row.0);
    let mutants = mutants.chain(HANDOFF_MUTANTS.iter().map(|row| row.0));
    let mutants = mutants.chain(RING_MUTANTS.iter().map(|row| row.0));
    let mutants = mutants.chain(COMPLETED_MUTANTS.iter().map(|row| row.0));
    let mutants = mutants.map(|name| format!("suffix-mutant-{name}"));
    let declared: Vec<_> = twins.chain(mutants).collect();
    for name in &declared {
        let f = named(&generated, name);
        assert!(!f.recipe.is_empty(), "{name}");
        assert_eq!(f.expected, Expected::Violation, "{name}");
        assert_eq!(f.trace, Some(Integer::from(f.recipe.len() + 1)), "{name}");
        assert_eq!(f.after, None, "{name}");
    }
    for case in &generated {
        let f = case.fields();
        assert_eq!(f.trace.is_some(), declared.contains(&f.name), "{}", f.name);
    }
    for &(run, recipe, _) in runs {
        let twin = named(&generated, &format!("suffix-run-{run}-reached"));
        assert_eq!(twin.recipe, recipe.concat(), "{run}");
    }
    let tomb_lost = named(&generated, "suffix-run-tombLost-reached");
    assert_eq!(tomb_lost.trace, Some(Integer::from(9u64)));
}

#[test]
fn the_recording_names_the_runner_and_pins_the_four_family_inputs() {
    let scripts = [
        "quint/check.py",
        "quint/suffix_check.py",
        "quint/tenure_check.py",
        "quint/detect_route_check.py",
    ];
    let model = "quint/suffix.qnt";
    let recorded = recorded_tests::blobs(RECORDED).unwrap();
    let names: Vec<_> = recorded.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, [scripts.as_slice(), &[model]].concat());
    recorded_tests::frozen_modules_hold(RECORDED, &scripts).unwrap();
}

#[test]
fn every_prefixed_violation_declares_the_states_its_trace_may_hold() {
    let listed = DISPATCH.cases(&source()).unwrap();
    let seen: Vec<_> = listed
        .iter()
        .map(Case::fields)
        .filter(|f| f.step.as_deref() == Some("prefixed") && f.expected == Expected::Violation)
        .map(|f| {
            assert!(
                f.after.is_some() || f.trace.is_some(),
                "{}: {}",
                f.family,
                f.name
            );
            (
                f.family.as_str(),
                f.name.as_str(),
                f.after.clone(),
                f.trace.clone(),
            )
        })
        .filter(|row| !crate::quint_check::names_tests::added(row.1))
        .collect();
    for family in ["detect", "tenure", "suffix"] {
        assert!(
            seen.iter().any(|row| row.0 == family),
            "no prefixed violation from {family}"
        );
    }
    let expected = rows("prefixed_violations");
    let expected: Vec<_> = expected
        .iter()
        .map(|row| {
            let row = object(row);
            assert_eq!(row.len(), 4);
            let get = |key| row.get(key).unwrap();
            (
                text(get("family")),
                text(get("name")),
                count(get("after")),
                count(get("trace")),
            )
        })
        .collect();
    assert_eq!(seen, expected);
}

#[test]
fn the_dispatch_registers_the_suffix_defaults_without_witness_text_and_with_bound_traces() {
    let loaded = DISPATCH.load_cases(&source()).unwrap();
    let case = loaded
        .cases()
        .iter()
        .find(|c| c.fields().family == FAMILY)
        .unwrap();
    assert_eq!(loaded.model(FAMILY), None);
    assert_eq!(
        DISPATCH.constants(case).unwrap().entries(),
        &[
            ("BOUND".into(), "12".into()),
            ("UNCERTIFIED".into(), "4".into())
        ]
    );
    assert!(matches!(
        DISPATCH.family_checks(case).unwrap().binds_traces,
        Traces::Bound(_)
    ));
}

/// The family's two replays, the closed one ahead of the other, which is the family's last case, with the fields that a
/// replay has.
fn replays() -> [Case; 2] {
    let listed = cases(None).unwrap();
    let replays = |case: &&Case| case.fields().command == Command::Replay;
    let found: Vec<Case> = listed.iter().filter(replays).cloned().collect();
    assert_eq!(found.last(), listed.last());
    for (replay, name) in found.iter().zip([CLOSED_REPLAY, "suffix-replay"]) {
        let fields = CaseFields {
            command: Command::Replay,
            family: "suffix".into(),
            ..CaseFields::new(name)
        };
        assert_eq!(replay.fields(), &fields);
    }
    found.try_into().unwrap()
}

fn replay() -> Case {
    let [_, replay] = replays();
    replay
}

/// The replay of the closed runs names its own test, its case text imports the second module of the whole file, and its
/// result and receipt state the bounds that the module binds and the steps driven, all of them.
#[test]
fn the_closed_replay_names_its_test_reads_the_whole_file_and_states_the_module_s_bounds() {
    let [replay, _] = replays();
    let test = "storage::join_replay_tests::closed::generated_closed_traces_replay";
    assert_eq!(argv(&replay), Ok(argv_text(forms::replay_argv(test))));
    let texts = DISPATCH.inputs(&replay, &source()).unwrap();
    let case = "module suffixCase {\n  import suffixClosed.* from \"./suffix\"\n}\n";
    let whole = source_text(&source(), "suffix.qnt");
    let wanted = [("suffix.qnt", &*whole), ("case.qnt", case)];
    assert_eq!(texts, wanted.map(|(file, text)| (file.into(), text.into())));
    let (member, stated) = DISPATCH.stated(&replay).unwrap();
    assert_eq!(member, "trace_bounds");
    assert_eq!(
        crate::json::line_sorted(&Value::Object(stated)),
        "{\"witnessClosedReleaseRecovered\": {\"BOUND\": 12, \"UNCERTIFIED\": 4, \"driven\": 8}, \
         \"witnessDrainedReleaseRecovered\": {\"BOUND\": 12, \"UNCERTIFIED\": 4, \"driven\": 8}}"
    );
}

#[test]
fn the_closed_replay_binds_the_committed_traces_and_refuses_each_departure_from_its_declaration() {
    let [replay, _] = replays();
    bound(
        &replay,
        ("witnessClosedReleaseRecovered", FAMILY, super::MODEL),
        &["suffix.qnt", "case.qnt"],
    );
    // A trace of the closed runs pins the whole file, where one of the other replay pins the first module alone.
    let scratch = Scratch::new("closed-whole");
    let directory = scratch.0.join(CLOSED_FIXTURES);
    fs::create_dir_all(&directory).unwrap();
    fs::create_dir(scratch.0.join("quint")).unwrap();
    for (name, _) in CLOSED_RUNS {
        let leaf = format!("{name}.itf.json");
        let from = source().join("..").join(CLOSED_FIXTURES).join(&leaf);
        fs::copy(from, directory.join(&leaf)).unwrap();
    }
    let whole = source_text(&source(), "suffix.qnt");
    let changed = whole.replacen("closed or covered,", "covered,", 1);
    assert_ne!(changed, whole);
    fs::write(scratch.0.join("quint/suffix.qnt"), changed).unwrap();
    let refused = DISPATCH.inputs(&replay, &scratch.0.join("quint"));
    assert_eq!(
        refused.unwrap_err().to_string(),
        "witnessClosedReleaseRecovered: fixture model, recipe or bounds drifted"
    );
}

#[test]
fn the_replay_s_argv_names_its_test_and_its_case_text_binds_the_defaults() {
    let replay = replay();
    let argv = command(
        &replay,
        OsStr::new("quint"),
        Path::new("/run/x"),
        None,
        None,
    );
    let test = "storage::suffix_replay_tests::generated_suffix_traces_replay";
    assert_eq!(argv, Ok(forms::replay_argv(test)));
    let texts = DISPATCH.inputs(&replay, &source()).unwrap();
    assert_eq!(
        texts[1],
        (
            "case.qnt".into(),
            "module suffixCase {\n  import suffix(BOUND = 12, UNCERTIFIED = 4).* from \"./suffix\"\n}\n"
                .into()
        )
    );
}

#[test]
fn the_replay_declares_a_trace_for_each_run_of_two_tables_with_its_recipe_steps_limit_and_model() {
    let declared = DISPATCH.replay_traces(&replay()).unwrap().unwrap();
    let key = (declared.directory(), declared.key());
    assert_eq!(key, (FIXTURES, "suffix"));
    let runs = RUNS.iter().chain(HANDOFF_RUNS);
    assert_eq!(declared.traces().len(), 40);
    assert_eq!(runs.clone().count(), 40);
    let mut steps = 0;
    for (trace, (name, recipe, _)) in declared.traces().iter().zip(runs) {
        let recipe = recipe.concat();
        steps += recipe.len();
        let limit = if *name == "uncertifiedCap" { 2 } else { 4u64 };
        let actions = recipe.iter().map(|&action| Value::String(action.into()));
        let mut metadata = Object::new();
        metadata.insert("recipe", Value::Array(actions.collect()));
        metadata.insert("steps", Value::Integer(Integer::from(recipe.len())));
        metadata.insert("uncertified", Value::Integer(Integer::from(limit)));
        assert_eq!((trace.name(), trace.model()), (*name, "suffix.qnt"));
        assert_eq!(trace.metadata(), &metadata, "{name}");
    }
    assert_eq!(steps, 495);
}

/// The replay's result and its receipt state what each trace ran under and the steps driven of it, in the place of
/// the case's constants: the run whose limit binds, one of the other limit, the one that drives no step, and the one
/// that stops ahead of a step of an action the replay drives.
#[test]
fn the_replay_states_what_each_trace_ran_under_and_its_driven_steps() {
    let (member, stated) = DISPATCH.stated(&replay()).unwrap();
    assert_eq!(member, "trace_bounds");
    assert_eq!(stated.iter().count(), 40);
    for (trace, own) in [
        (
            "uncertifiedCap",
            r#"{"BOUND": 9, "UNCERTIFIED": 2, "driven": 9}"#,
        ),
        ("tombLost", r#"{"BOUND": 8, "UNCERTIFIED": 4, "driven": 6}"#),
        (
            "handoffResumeAdmitsFill",
            r#"{"BOUND": 3, "UNCERTIFIED": 4, "driven": 0}"#,
        ),
        (
            "frontierBehindHole",
            r#"{"BOUND": 11, "UNCERTIFIED": 4, "driven": 8}"#,
        ),
    ] {
        assert_eq!(crate::json::line_sorted(stated.get(trace).unwrap()), own);
    }
}

/// A trace's recorded limit is the one its case text binds, also where a run's settings name it twice: the last value
/// stands in both.
#[test]
fn a_trace_records_the_uncertified_limit_that_its_case_text_binds() {
    let limit = |value: u64| Value::Integer(Integer::from(value));
    let twice = settings(3, &[("UNCERTIFIED", "3"), ("UNCERTIFIED", "2")]);
    let text = case_text(&twice, "", &["seal"]);
    assert!(
        text.contains("suffix(BOUND = 3, UNCERTIFIED = 2)"),
        "{text}"
    );
    assert_eq!(uncertified(&twice), limit(2));
    assert_eq!(uncertified(&settings(3, &[])), limit(4));
}

#[test]
fn the_replay_binds_the_committed_traces_and_refuses_each_departure_from_its_declaration() {
    bound(
        &replay(),
        ("tombLost", FAMILY, super::MODEL),
        &["suffix.qnt", "case.qnt"],
    );
}

fn member<'a>(value: &'a Value, name: &str) -> &'a Value {
    object(value).get(name).unwrap()
}

/// The leading steps of the committed trace `name` that take an action of `own`, as Quint recorded it, and no `land`
/// of a pending block with another ahead of it.
fn leading(name: &str, own: &[&str]) -> usize {
    let written = source_text(&source().join(".."), &format!("{FIXTURES}/{name}.itf.json"));
    let trace = crate::json::parse(&written).unwrap();
    let lsn = |block: &Value| -> i64 {
        let lsn = text(member(member(block, "lsn"), "#bigint"));
        lsn.parse().unwrap()
    };
    let driven = |states: &&[Value]| {
        let action = text(member(&states[1], "mbt::actionTaken"));
        own.contains(&action)
            && (action != "land" || {
                let pending = member(&states[0], "suffixCase::suffix::pending");
                let pending = array(member(pending, "#set"));
                let pick = member(member(&states[1], "mbt::nondetPicks"), "b");
                let block = member(pick, "value");
                assert!(
                    pending.contains(block),
                    "{name}: a land of no pending block"
                );
                pending.iter().map(lsn).min() == Some(lsn(block))
            })
    };
    let states = array(member(&trace, "states"));
    states.windows(2).take_while(driven).count()
}

#[test]
fn the_replay_s_driven_steps_are_those_the_committed_traces_give_and_the_judge_holds_its_report_to_them()
 {
    let replay = replay();
    let declared = DISPATCH.replay_traces(&replay).unwrap().unwrap();
    let steps = DISPATCH.replay_steps(&replay).unwrap().unwrap();
    assert_eq!(steps.len(), declared.traces().len());
    let own = [
        "certify",
        "complete",
        "evict",
        "extend",
        "fill",
        "land",
        "publish",
        "publishPass",
        "replace",
        "seal",
        "startPass",
    ];
    let manifest = ["lose", "recover", "stopFills", "stopMutations", "transfer"];
    for (trace, driven) in declared.traces().iter().zip(&steps) {
        let taken = match trace.name() {
            "handoffSealed"
            | "handoffOnEarlierPublish"
            | "handoffPassUnderWay"
            | "appenderWrap" => [&own[..], &manifest].concat(),
            _ => own.to_vec(),
        };
        let leading = leading(trace.name(), &taken);
        assert_eq!(*driven, Integer::from(leading), "{}", trace.name());
    }
    assert_eq!(Integer::sum(&steps), Some(Integer::from(308usize)));
    let session = SessionModel::no_session();
    let zero = Value::Integer(Integer::from(0u64));
    for (actions, held) in [(308, true), (309, false), (495, false), (228, false)] {
        let log = format!(
            "core replay: traces=40 actions={actions} agreement=all\ntest result: ok. 1 passed;\n"
        );
        let judged = judge(&DISPATCH, &replay, &log, &zero, &session);
        let refused = "suffix-replay: core replay failed or reported no agreement";
        match held {
            true => assert!(judged.is_ok(), "{judged:?}"),
            false => assert_eq!(judged, Err(Refused::Mismatch(refused.into()))),
        }
    }
}

#[test]
fn the_dispatch_refuses_an_unknown_suffix_setting_before_reading_the_model() {
    let mut f = CaseFields {
        family: "suffix".into(),
        invariant: Some("safety".into()),
        ..CaseFields::new("stray")
    };
    f.settings.insert("OTHER".into(), "1".into());
    let case = Case::try_from(f).unwrap();
    assert!(inputs(&case, &source()).is_ok());
    let empty = Scratch::new("quint-suffix-empty");
    assert!(inputs(&case, &empty.0).is_err());
    assert_eq!(
        DISPATCH.inputs(&case, &empty.0).unwrap_err().to_string(),
        "stray: settings ['OTHER'] name no suffix constant"
    );
}

#[test]
fn the_argv_takes_the_caller_s_quint_directory_and_port() {
    let loaded = DISPATCH.load_cases(&source()).unwrap();
    let named = |name| {
        loaded
            .cases()
            .iter()
            .find(|c| c.fields().family == FAMILY && c.fields().name == name)
            .unwrap()
    };
    let quint = OsStr::new("/opt/q/bin/quint");
    let directory = Path::new("/tmp/./run-7//out");
    let given =
        |name, port| argv_text(loaded.command(named(name), quint, directory, port).unwrap());
    assert_eq!(
        given("suffix-typecheck", Some(7)),
        ["/opt/q/bin/quint", "typecheck", "suffix.qnt"]
    );
    for (name, invariant, step) in [
        ("suffix-run-tombLost", "runSafety", "recipe"),
        ("suffix-handoff-safety", "safety", "prefixed"),
    ] {
        for (port, endpoint) in [(Some(4711), "127.0.0.1:4711"), (None, "127.0.0.1:None")] {
            assert_eq!(
                given(name, port),
                [
                    "/opt/q/bin/quint",
                    "verify",
                    "case.qnt",
                    "--main",
                    "suffixCase",
                    "--server-endpoint",
                    endpoint,
                    "--backend",
                    "tlc",
                    "--tlc-config",
                    "/tmp/run-7/out/tlc.json",
                    "--invariant",
                    invariant,
                    "--step",
                    step,
                ],
                "{name}"
            );
        }
    }
}

#[test]
fn a_run_s_twin_declares_its_recipe_s_length_plus_one_states_and_its_safety_case_none() {
    let [run, reached] = run_cases("given", &["seal", "lose"], "done", TIGHT).unwrap();
    assert_eq!(run.fields().trace, None);
    assert_eq!(reached.fields().trace, Some(Integer::from(3u64)));
    assert_eq!(reached.fields().name, "suffix-run-given-reached");
    let entry = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    assert_eq!(
        run.fields().settings.entries(),
        [entry("BOUND", "2"), entry("UNCERTIFIED", "2")]
    );
    assert_eq!(reached.fields().settings, run.fields().settings);
    let recipe = ["seal", "lose", "recover"];
    let [_, longer] = run_cases("given", &recipe, "done", &[]).unwrap();
    assert_eq!(longer.fields().trace, Some(Integer::from(4u64)));
    assert_eq!(longer.fields().settings.entries(), [entry("BOUND", "3")]);
    let bounded = run_cases("given", &["seal", "lose"], "done", &[("BOUND", "1")]);
    assert_eq!(
        bounded.map(|_| ()).unwrap_err().to_string(),
        "suffix-run-given: BOUND comes from the recipe's length"
    );
    let mutated = mutant(
        "given",
        "runSafety",
        &[&["seal", "lose"]],
        &[],
        &[("BOUND", "1")],
    );
    assert_eq!(
        mutated.map(|_| ()).unwrap_err().to_string(),
        "suffix-mutant-given: BOUND comes from the recipe's length"
    );
    let empty = run_cases("given", &[], "done", &[]);
    assert_eq!(
        empty.map(|_| ()).unwrap_err().to_string(),
        "suffix-run-given: a recipe holds an action"
    );
    let parts = mutant("given", "runSafety", &[&[]], &[], &[]);
    assert_eq!(
        parts.map(|_| ()).unwrap_err().to_string(),
        "suffix-mutant-given: a recipe holds an action"
    );
    let [one, _] = run_cases("given", &["seal"], "done", &[]).unwrap();
    assert_eq!(one.fields().settings.entries(), [entry("BOUND", "1")]);
}

#[test]
fn a_source_spelled_past_the_path_limit_reads_the_model_its_pure_form_names() {
    let case = &generated()[16];
    let plain = inputs(case, &source()).unwrap();
    let mut padded = OsString::from(source());
    padded.push("/.".repeat(2100));
    assert!(padded.len() > 4096);
    assert_eq!(inputs(case, Path::new(&padded)).unwrap(), plain);
}

#[test]
fn a_failed_close_of_the_model_is_the_read_s_error() {
    let failing = |file: File| {
        close(file)?;
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let scratch = Scratch::new("quint-suffix-close");
    for (name, bytes) in [
        ("readable", b"module suffix {}\n".as_slice()),
        ("undecodable", b"\xff\n"),
    ] {
        let path = scratch.0.join(name);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.write_all(bytes).unwrap();
        let error = read(&path, failing).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::EIO), "{name}");
    }
}

#[test]
fn a_failed_close_stands_ahead_of_a_failed_read_of_the_model() {
    let scratch = Scratch::new("quint-suffix-directory");
    let error = read(&scratch.0, close).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EISDIR));
    let failing = |file: File| {
        close(file)?;
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let error = read(&scratch.0, failing).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EIO));
}

#[cfg(target_os = "linux")]
#[test]
fn a_model_served_in_pipe_packets_is_read_whole() {
    let scratch = Scratch::new("quint-suffix-packet");
    let path = scratch.0.join("suffix.qnt");
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that lives across the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo: {}", io::Error::last_os_error());
    let model = crate::quint_check::sweep_tests::read_bytes(&source(), "suffix.qnt").unwrap()
        [..9000]
        .to_vec();
    // The writer's open waits for `inputs` to open the FIFO for reading.
    let writer = thread::spawn({
        let (path, model) = (path.clone(), model.clone());
        move || {
            let mut pipe = fs::OpenOptions::new().write(true).open(&path).unwrap();
            // SAFETY: `fcntl` takes a descriptor that `pipe` keeps open across the call and integer
            // arguments, and reads or writes no memory of the process.
            let set = unsafe {
                libc::fcntl(
                    pipe.as_raw_fd(),
                    libc::F_SETFL,
                    libc::O_WRONLY | libc::O_DIRECT,
                )
            };
            assert_eq!(set, 0, "fcntl: {}", io::Error::last_os_error());
            for packet in model.chunks(3000) {
                assert_eq!(pipe.write(packet).unwrap(), packet.len());
            }
        }
    });
    let texts = inputs(&generated()[1], &scratch.0).unwrap();
    writer.join().unwrap();
    assert_eq!(texts[0].1.len(), model.len());
    assert_eq!(texts[0].1.as_bytes(), model);
}

#[test]
fn a_temporal_case_passes_an_empty_invariant_on_and_refuses_an_unset_one() {
    let mut f = forms::declaration(FAMILY, "stray".into());
    f.temporal = Some("live".into());
    assert_eq!(
        argv(&Case::try_from(f.clone()).unwrap())
            .unwrap_err()
            .to_string(),
        "stray: a suffix command needs an invariant"
    );
    f.invariant = Some(String::new());
    assert_eq!(
        argv(&Case::try_from(f).unwrap()).unwrap(),
        [
            "quint",
            "verify",
            "case.qnt",
            "--main",
            "suffixCase",
            "--server-endpoint",
            "127.0.0.1:9999",
            "--backend",
            "tlc",
            "--tlc-config",
            "/evidence/tlc.json",
            "--invariant",
            "",
        ]
    );
}

#[test]
fn a_source_through_a_link_and_its_parent_reads_the_model_the_file_system_reaches() {
    let scratch = Scratch::new("quint-suffix-link");
    fs::create_dir_all(scratch.0.join("real/sub")).unwrap();
    std::os::unix::fs::symlink("real/sub", scratch.0.join("a")).unwrap();
    for (place, model) in [
        ("suffix.qnt", "module suffix { val folded = 1 }\n"),
        ("real/suffix.qnt", "module suffix { val reached = 2 }\n"),
    ] {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(scratch.0.join(place))
            .unwrap();
        file.write_all(model.as_bytes()).unwrap();
    }
    let texts = inputs(&generated()[1], &scratch.0.join("a/..")).unwrap();
    assert_eq!(texts[0].1, "module suffix { val reached = 2 }\n");
}
