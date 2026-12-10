use std::fs;
use std::path::Path;

use super::{Expected, Facts, Judgment, Side, judgment};
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::plants::proof_log::LOG_BOUND;
use crate::text::Text;

const HEAD: &str = "1111111111111111111111111111111111111111";
const DIGEST: &str = "abababababababababababababababababababababababababababababababab";
const CAUGHT: (&str, &str, &str) = ("r01-caught", "lib", "a::serve_tests::one");
const MISSED: (&str, &str, &str) = ("r02-missed", "failover_unit", "a::owner::tests::two");
const ENVIRONMENT: &str = r#"{"cause": "environment", "evidence": "no profile runs the file"}"#;

fn parsed(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

/// `logged` writes the record of one rerun under `work` and returns the member a score names it by.
fn logged(work: &Path, label: &str, exit: u64, (_, target, test): (&str, &str, &str)) -> String {
    let place = work.join("proof/artifacts").join(label).join("run-1-local");
    fs::create_dir_all(&place).expect("the rerun's directory is made");
    let record = format!(
        r#"{{"exit": {exit}, "package": "kestrike", "revision": "{HEAD}", "target": "{target}", "test_id": "{test}"}}"#
    );
    fs::write(place.join("artifact.json"), &record).expect("the record is written");
    format!(
        r#"{{"path": "proof/artifacts/{label}/run-1-local/artifact.json", "sha256": "{}"}}"#,
        crate::python::hexdigest(record.as_bytes())
    )
}

fn logs(work: &Path, number: usize, plant: (&str, &str, &str)) -> String {
    format!(
        r#"{{"head": {}, "plant": {}}}"#,
        logged(work, &format!("head-{number}"), 0, plant),
        logged(work, &format!("plant-{}", plant.0), 1, plant)
    )
}

/// `run` writes the four records of a run of two plants under `work` and returns the score that run
/// writes: the first plant caught, the second missed with the cause its record declares.
fn run(work: &Path) -> Value {
    parsed(&format!(
        r#"{{"commit": "{HEAD}", "sentence": "1 of 2 plants at commit {HEAD}",
            "settings": {{"campaign_sha256": "{DIGEST}"}}, "plants": [
            {{"id": "r01-caught", "proof_exits": {{"head": 0, "plant": 1}}, "proof_logs": {},
              "result": "caught", "reason": "a confirmed violation in upload"}},
            {{"id": "r02-missed", "proof_exits": {{"head": 0, "plant": 1}}, "proof_logs": {},
              "result": "missed", "reason": "no expected profile; no sweep ran",
              "miss_cause": {ENVIRONMENT}}}]}}"#,
        logs(work, 0, CAUGHT),
        logs(work, 1, MISSED)
    ))
}

fn expected(missed_cause: &str) -> Vec<Expected> {
    [(CAUGHT, "null"), (MISSED, missed_cause)]
        .map(|((id, target, proof), cause)| Expected {
            id: Text::from(id),
            rerun: (Text::from(target), Text::from(proof)),
            cause: parsed(cause),
        })
        .to_vec()
}

fn attempted(
    score: &Value,
    expected: &[Expected],
    code: u64,
    work: Option<&Path>,
) -> Result<Judgment, Text> {
    let facts = Facts {
        head: HEAD,
        named: &[],
        expected,
        code: &Integer::from(code),
        workers: &Text::from("28"),
        work,
    };
    judgment(score, &facts)
}

fn judged(score: &Value, expected: &[Expected], code: u64, work: Option<&Path>) -> Judgment {
    attempted(score, expected, code, work).expect("the score is judged")
}

fn shown(lines: &[Text]) -> Vec<String> {
    lines.iter().map(Text::to_string).collect()
}

fn plant(score: &mut Value, number: usize) -> &mut Object {
    match &mut plants(score)[number] {
        Value::Object(plant) => plant,
        _ => panic!("a plant is an object"),
    }
}

fn top(score: &mut Value) -> &mut Object {
    match score {
        Value::Object(score) => score,
        _ => panic!("the score is an object"),
    }
}

fn record_of(label: &str) -> String {
    format!("proof/artifacts/{label}/run-1-local/artifact.json")
}

/// `relogged` writes another record for one rerun and names it in the score with its own digest, as
/// a run does when its test, target or exit code differs from what the score declares.
fn relogged(
    score: &mut Value,
    work: &Path,
    number: usize,
    side: &str,
    label: &str,
    exit: u64,
    of: (&str, &str, &str),
) {
    let named = parsed(&logged(work, label, exit, of));
    logs_of(score, number).insert(side, named);
}

#[test]
fn a_run_s_score_is_credited_and_its_summary_holds_the_heading_and_one_line_a_plant() {
    let scratch = Scratch::new("judge-credited");
    let score = run(&scratch.0);
    let credited = judged(&score, &expected(ENVIRONMENT), 0, Some(&scratch.0));
    assert_eq!(shown(&credited.reasons), Vec::<String>::new());
    assert_eq!(
        shown(&credited.summary),
        [
            "### Plants: credited, 1 of 2 caught, 1 missed with their declared cause (runner exit 0)"
                .to_owned(),
            format!(
                "- 1 of 2 plants at commit {HEAD}; selected: the whole store; 28 workers; campaign \
                 sha256 {DIGEST}"
            ),
            "- `r01-caught`: caught (a confirmed violation in upload); proof exits {'head': 0, \
             'plant': 1}"
                .to_owned(),
            "- `r02-missed`: missed (no expected profile; no sweep ran); proof exits {'head': 0, \
             'plant': 1}; declared cause `environment`"
                .to_owned(),
        ]
    );
}

#[test]
fn a_selection_stands_in_the_summary_in_the_order_named() {
    let scratch = Scratch::new("judge-selected");
    let score = run(&scratch.0);
    let named = [Text::from("r02-missed"), Text::from("r01-caught")];
    let facts = Facts {
        head: HEAD,
        named: &named,
        expected: &expected(ENVIRONMENT),
        code: &Integer::from(0u64),
        workers: &Text::from("5"),
        work: Some(&scratch.0),
    };
    let credited = judgment(&score, &facts).expect("the score is judged");
    assert_eq!(shown(&credited.reasons), Vec::<String>::new());
    assert_eq!(
        credited.summary[1].to_string(),
        format!(
            "- 1 of 2 plants at commit {HEAD}; selected: r02-missed, r01-caught; 5 workers; \
             campaign sha256 {DIGEST}"
        )
    );
}

type Change = fn(&mut Value, &Path);

fn plants(score: &mut Value) -> &mut Vec<Value> {
    match top(score).get_mut("plants") {
        Some(Value::Array(plants)) => plants,
        _ => panic!("the score lists its plants"),
    }
}

#[test]
fn each_reason_of_the_lane_s_judgment_stands_in_its_words_for_a_score_that_breaks_it_alone() {
    let zero = "0".repeat(40);
    let revision = |id: &str, label: &str, on: &str| {
        format!(
            "{id}: the record {} of the rerun on the {on} is of the revision {HEAD}, and the score \
             names the commit {zero}",
            record_of(label)
        )
    };
    let rows: [(&str, Change, &str, u64, Vec<String>); 11] = [
        (
            "exits that are a string",
            |score, _| plant(score, 0).insert("proof_exits", Value::String(Text::from("lost"))),
            ENVIRONMENT,
            0,
            vec![
                "r01-caught: the proof's exits are lost, not 0 on the head and 1 on the plant"
                    .to_owned(),
            ],
        ),
        (
            "a miss whose cause is a string",
            |score, _| plant(score, 1).insert("miss_cause", Value::String(Text::from("lost"))),
            ENVIRONMENT,
            0,
            vec![
                "r02-missed: the miss carries the cause lost, and the plant's record declares \
                 {'cause': 'environment', 'evidence': 'no profile runs the file'}"
                    .to_owned(),
            ],
        ),
        (
            "another commit",
            |score, _| top(score).insert("commit", Value::String(Text::from("0".repeat(40)))),
            ENVIRONMENT,
            0,
            vec![
                format!("the score names the commit {zero}, and the checkout's HEAD is {HEAD}"),
                revision("r01-caught", "head-0", "head"),
                revision("r01-caught", "plant-r01-caught", "plant"),
                revision("r02-missed", "head-1", "head"),
                revision("r02-missed", "plant-r02-missed", "plant"),
            ],
        ),
        (
            "a plant the score lacks",
            |score, _| drop(plants(score).pop()),
            ENVIRONMENT,
            0,
            vec![
                "the score holds the plants r01-caught, and the run selected r01-caught, r02-missed"
                    .to_owned(),
            ],
        ),
        (
            "no plant",
            |score, _| plants(score).clear(),
            ENVIRONMENT,
            0,
            vec![
                "the score holds the plants none, and the run selected r01-caught, r02-missed"
                    .to_owned(),
            ],
        ),
        (
            "a proof that passes on its plant",
            |score, _| plant(score, 1).insert("proof_exits", parsed(r#"{"head": 0, "plant": 0}"#)),
            ENVIRONMENT,
            0,
            vec![
                "r02-missed: the proof's exits are {'head': 0, 'plant': 0}, not 0 on the head and 1 \
                 on the plant"
                    .to_owned(),
                format!(
                    "r02-missed: the record {} of the rerun on the plant states the exit 1, and the \
                     score states 0",
                    record_of("plant-r02-missed")
                ),
            ],
        ),
        (
            "a miss with another cause than its record's",
            |score, _| {
                let cause = r#"{"cause": "workload", "evidence": "no profile runs the file"}"#;
                plant(score, 1).insert("miss_cause", parsed(cause));
            },
            ENVIRONMENT,
            0,
            vec![
                "r02-missed: the miss carries the cause {'cause': 'workload', 'evidence': 'no \
                 profile runs the file'}, and the plant's record declares {'cause': 'environment', \
                 'evidence': 'no profile runs the file'}"
                    .to_owned(),
            ],
        ),
        (
            "a miss whose record declares no cause",
            |score, _| plant(score, 1).insert("miss_cause", Value::Null),
            "null",
            0,
            vec![
                "r02-missed: the miss carries the cause None, and the plant's record declares None"
                    .to_owned(),
            ],
        ),
        (
            "a plant with no verdict",
            |score, _| {
                let plant = plant(score, 0);
                plant.insert("result", Value::String(Text::from("no verdict")));
                plant.insert("reason", Value::String(Text::from("the sweep exited 2")));
            },
            ENVIRONMENT,
            0,
            vec!["r01-caught: no verdict (the sweep exited 2)".to_owned()],
        ),
        (
            "a runner that exits 3",
            |_, _| {},
            ENVIRONMENT,
            3,
            vec!["the plant runner exited 3".to_owned()],
        ),
        (
            "a runner that exits 1",
            |_, _| {},
            ENVIRONMENT,
            1,
            vec!["the plant runner exited 1".to_owned()],
        ),
    ];
    for (name, change, declared, code, reasons) in rows {
        let scratch = Scratch::new("judge-reason");
        let mut score = run(&scratch.0);
        change(&mut score, &scratch.0);
        let refused = judged(&score, &expected(declared), code, Some(&scratch.0));
        assert_eq!(shown(&refused.reasons), reasons, "{name}");
        assert_eq!(
            refused.summary[0].to_string(),
            format!("### Plants: red (runner exit {code})"),
            "{name}"
        );
    }
}

#[test]
fn a_score_without_a_member_the_judgment_reads_gives_no_judgment() {
    let rows: [(&str, Change, &str); 8] = [
        (
            "a reason that is null",
            |score, _| plant(score, 1).insert("reason", Value::Null),
            "a plant's record in the score holds a `reason` that is no string",
        ),
        (
            "no plant list",
            |score, _| drop(top(score).remove("plants")),
            "the score holds no `plants`",
        ),
        (
            "a plant without its proof's exits",
            |score, _| drop(plant(score, 0).remove("proof_exits")),
            "a plant's record in the score holds no `proof_exits`",
        ),
        (
            "a plant list that holds no record",
            |score, _| top(score).insert("plants", Value::String(Text::from("none"))),
            "the score's `plants` are no list",
        ),
        (
            "a plant that is no object",
            |score, _| plants(score).push(Value::Null),
            "the score's `plants` hold an entry that is no object",
        ),
        (
            "a commit that is no string",
            |score, _| top(score).insert("commit", Value::Null),
            "the score holds a `commit` that is no string",
        ),
        (
            "no settings",
            |score, _| drop(top(score).remove("settings")),
            "the score holds no `settings`",
        ),
        (
            "settings without the campaign's digest",
            |score, _| top(score).insert("settings", parsed("{}")),
            "the score's `settings` holds no `campaign_sha256`",
        ),
    ];
    for (name, change, why) in rows {
        let scratch = Scratch::new("judge-unread");
        let mut score = run(&scratch.0);
        change(&mut score, &scratch.0);
        let refused =
            attempted(&score, &expected(ENVIRONMENT), 0, Some(&scratch.0)).expect_err(name);
        assert_eq!(refused.to_string(), why, "{name}");
    }
    let whole = attempted(&parsed("[]"), &[], 0, None);
    assert_eq!(
        whole.expect_err("a list").to_string(),
        "the score is no JSON object"
    );
}

const LONE: &str = r#""half \ud800 of a pair""#;

#[test]
fn a_lone_surrogate_in_a_text_the_summary_takes_gives_no_judgment_and_names_its_member() {
    let rows: [(&str, Change); 8] = [
        ("sentence", |score, _| {
            top(score).insert("sentence", parsed(LONE));
        }),
        ("settings.campaign_sha256", |score, _| {
            let settings = format!(r#"{{"campaign_sha256": {LONE}}}"#);
            top(score).insert("settings", parsed(&settings));
        }),
        ("plants[0].id", |score, _| {
            plant(score, 0).insert("id", parsed(LONE));
        }),
        ("plants[1].result", |score, _| {
            plant(score, 1).insert("result", parsed(LONE));
        }),
        ("plants[0].reason", |score, _| {
            plant(score, 0).insert("reason", parsed(LONE));
        }),
        ("plants[1].proof_exits", |score, _| {
            plant(score, 1).insert("proof_exits", parsed(LONE));
        }),
        ("plants[1].miss_cause.cause", |score, _| {
            let cause = format!(r#"{{"cause": {LONE}}}"#);
            plant(score, 1).insert("miss_cause", parsed(&cause));
        }),
        ("sentence", |score, _| {
            plant(score, 0).insert("reason", parsed(LONE));
            top(score).insert("sentence", parsed(LONE));
        }),
    ];
    for (member, change) in rows {
        let scratch = Scratch::new("judge-surrogate");
        let mut score = run(&scratch.0);
        change(&mut score, &scratch.0);
        let refused =
            attempted(&score, &expected(ENVIRONMENT), 0, Some(&scratch.0)).expect_err(member);
        assert_eq!(
            refused.to_string(),
            format!(
                "the score holds a lone surrogate in `{member}`, which the summary cannot hold"
            )
        );
    }
}

#[test]
fn a_lone_surrogate_the_summary_takes_as_an_escape_or_leaves_out_is_judged() {
    let rows: [(&str, Change, bool); 3] = [
        (
            "a commit, which the summary leaves out",
            |score, _| top(score).insert("commit", parsed(LONE)),
            false,
        ),
        (
            "a caught plant's cause, which the summary leaves out",
            |score, _| {
                let cause = format!(r#"{{"cause": {LONE}}}"#);
                plant(score, 0).insert("miss_cause", parsed(&cause));
            },
            true,
        ),
        (
            "an exit inside the proof's exits, which the summary quotes",
            |score, _| {
                let exits = format!(r#"{{"head": 0, "plant": {LONE}}}"#);
                plant(score, 0).insert("proof_exits", parsed(&exits));
            },
            false,
        ),
    ];
    for (name, change, credited) in rows {
        let scratch = Scratch::new("judge-escaped");
        let mut score = run(&scratch.0);
        change(&mut score, &scratch.0);
        let judged = judged(&score, &expected(ENVIRONMENT), 0, Some(&scratch.0));
        assert_eq!(judged.reasons.is_empty(), credited, "{name}");
        for line in &judged.summary {
            assert!(line.to_str().is_some(), "{name}: {line}");
        }
    }
}

#[test]
fn a_run_that_named_no_work_directory_is_refused_once_and_no_record_is_read() {
    let scratch = Scratch::new("judge-unnamed");
    let score = run(&scratch.0);
    let refused = judged(&score, &expected(ENVIRONMENT), 0, None);
    assert_eq!(
        shown(&refused.reasons),
        ["the run named no work directory, so no record of a proof rerun is read"]
    );
}

fn logs_of(score: &mut Value, number: usize) -> &mut Object {
    match plant(score, number).get_mut("proof_logs") {
        Some(Value::Object(logs)) => logs,
        _ => panic!("a plant names its proof's records"),
    }
}

fn rewritten(score: &mut Value, work: &Path, number: usize, side: &str, label: &str, bytes: &[u8]) {
    fs::write(work.join(record_of(label)), bytes).expect("the record is written");
    let named = format!(
        r#"{{"path": "{}", "sha256": "{}"}}"#,
        record_of(label),
        crate::python::hexdigest(bytes)
    );
    logs_of(score, number).insert(side, parsed(&named));
}

fn digest_at(work: &Path, label: &str) -> String {
    crate::python::hexdigest(&fs::read(work.join(record_of(label))).expect("the record reads"))
}

type Reasons = fn(&Path, &Value) -> Vec<String>;

fn of_head(id: &str, label: &str, rest: &str) -> Vec<String> {
    vec![format!(
        "{id}: the record {} of the rerun on the head {rest}",
        record_of(label)
    )]
}

fn named_digest(score: &Value, number: usize, side: &str) -> String {
    let mut score = score.clone();
    match logs_of(&mut score, number).get(side) {
        Some(Value::Object(log)) => match log.get("sha256") {
            Some(Value::String(digest)) => digest.to_string(),
            _ => panic!("a named record has its digest"),
        },
        _ => panic!("the side names its record"),
    }
}

const OTHER_REVISION: &str = "2222222222222222222222222222222222222222";

#[test]
fn each_rerun_s_record_is_held_to_the_name_the_digest_and_the_members_the_score_gives() {
    let rows: [(&str, Change, Reasons); 19] = [
        (
            "a path that goes on behind the record's name",
            |score, _| {
                let named = format!(r#"{{"path": "{}/x", "sha256": ""}}"#, record_of("head-0"));
                logs_of(score, 0).insert("head", parsed(&named));
            },
            |_, _| {
                vec![format!(
                    "r01-caught: the score names {}/x for the rerun on the head, which is no record \
                     of that rerun under proof/artifacts",
                    record_of("head-0")
                )]
            },
        ),
        (
            "a record that is missing",
            |_, work| fs::remove_file(work.join(record_of("head-0"))).expect("removed"),
            |_, _| {
                of_head(
                    "r01-caught",
                    "head-0",
                    "cannot be read: No such file or directory",
                )
            },
        ),
        (
            "a record whose bytes changed behind the score",
            |_, work| {
                let record = work.join(record_of("head-0"));
                let mut bytes = fs::read(&record).expect("the record reads");
                bytes.push(b'\n');
                fs::write(&record, bytes).expect("the record is written");
            },
            |work, before| {
                let (found, named) = (digest_at(work, "head-0"), named_digest(before, 0, "head"));
                let rest = format!("has the SHA-256 {found}, and the score names {named}");
                of_head("r01-caught", "head-0", &rest)
            },
        ),
        (
            "the record of another run of the same test",
            |_, work| {
                let record = format!(
                    r#"{{"exit": 0, "package": "kestrike", "revision": "{HEAD}", "run_id": "another", "target": "lib", "test_id": "a::serve_tests::one"}}"#
                );
                fs::write(work.join(record_of("head-0")), record).expect("written");
            },
            |work, before| {
                let (found, named) = (digest_at(work, "head-0"), named_digest(before, 0, "head"));
                let rest = format!("has the SHA-256 {found}, and the score names {named}");
                of_head("r01-caught", "head-0", &rest)
            },
        ),
        (
            "a record that states another exit than the score",
            |score, work| relogged(score, work, 0, "head", "head-0", 1, CAUGHT),
            |_, _| {
                of_head(
                    "r01-caught",
                    "head-0",
                    "states the exit 1, and the score states 0",
                )
            },
        ),
        (
            "a record whose exit is no integer",
            |score, work| {
                let record = format!(
                    r#"{{"exit": 0.0, "package": "kestrike", "revision": "{HEAD}", "target": "lib", "test_id": "a::serve_tests::one"}}"#
                );
                rewritten(score, work, 0, "head", "head-0", record.as_bytes());
            },
            |_, _| {
                of_head(
                    "r01-caught",
                    "head-0",
                    "states the exit 0.0, and the score states 0",
                )
            },
        ),
        (
            "a record of another test",
            |score, work| {
                let other = ("r01-caught", "lib", "a::other");
                relogged(score, work, 0, "head", "head-0", 0, other);
            },
            |_, _| {
                let rest = "is of the test a::other in the target lib, and the plant's record names \
                            the proof a::serve_tests::one in the target lib";
                of_head("r01-caught", "head-0", rest)
            },
        ),
        (
            "a record of another target",
            |score, work| {
                let other = ("r01-caught", "net_unit", "a::serve_tests::one");
                relogged(score, work, 0, "head", "head-0", 0, other);
            },
            |_, _| {
                let rest = "is of the test a::serve_tests::one in the target net_unit, and the \
                            plant's record names the proof a::serve_tests::one in the target lib";
                of_head("r01-caught", "head-0", rest)
            },
        ),
        (
            "a record of another package",
            |score, work| {
                let record = format!(
                    r#"{{"exit": 0, "package": "kestrike-tools", "revision": "{HEAD}", "target": "lib", "test_id": "a::serve_tests::one"}}"#
                );
                rewritten(score, work, 0, "head", "head-0", record.as_bytes());
            },
            |_, _| {
                let rest = "is of the package kestrike-tools, and the runner reruns in kestrike";
                of_head("r01-caught", "head-0", rest)
            },
        ),
        (
            "a record of another revision",
            |score, work| {
                let record = format!(
                    r#"{{"exit": 0, "package": "kestrike", "revision": "{OTHER_REVISION}", "target": "lib", "test_id": "a::serve_tests::one"}}"#
                );
                rewritten(score, work, 0, "head", "head-0", record.as_bytes());
            },
            |_, _| {
                let rest = format!(
                    "is of the revision {OTHER_REVISION}, and the score names the commit {HEAD}"
                );
                of_head("r01-caught", "head-0", &rest)
            },
        ),
        (
            "a record that is no JSON object",
            |score, work| rewritten(score, work, 0, "head", "head-0", b"[]"),
            |_, _| of_head("r01-caught", "head-0", "is no JSON object"),
        ),
        (
            "a record with a repeated member",
            |score, work| {
                rewritten(
                    score,
                    work,
                    0,
                    "head",
                    "head-0",
                    br#"{"exit": 0, "exit": 0}"#,
                )
            },
            |_, _| {
                let rest = "is no JSON with unique members: repeated member exit";
                of_head("r01-caught", "head-0", rest)
            },
        ),
        (
            "a record that is no UTF-8 text",
            |score, work| rewritten(score, work, 0, "head", "head-0", b"\xff"),
            |_, _| {
                let rest = "is no JSON with unique members: invalid utf-8 sequence of 1 bytes from \
                            index 0";
                of_head("r01-caught", "head-0", rest)
            },
        ),
        (
            "a record that is a link to its bytes",
            |_, work| {
                let record = work.join(record_of("head-0"));
                let kept = record.with_file_name("kept.json");
                fs::rename(&record, &kept).expect("the record moves");
                std::os::unix::fs::symlink(&kept, &record).expect("the link is made");
            },
            |_, _| {
                let rest = "cannot be read: Too many levels of symbolic links";
                of_head("r01-caught", "head-0", rest)
            },
        ),
        (
            "a record that is a directory",
            |_, work| {
                let record = work.join(record_of("head-0"));
                fs::remove_file(&record).expect("removed");
                fs::create_dir(&record).expect("the directory is made");
            },
            |_, _| {
                of_head(
                    "r01-caught",
                    "head-0",
                    "cannot be read: it is no regular file",
                )
            },
        ),
        (
            "a record past the bound",
            |_, work| {
                crate::plants::tests::sizable(LOG_BOUND + 1);
                fs::File::create(work.join(record_of("head-0")))
                    .and_then(|file| file.set_len(LOG_BOUND + 1))
                    .expect("the record takes its length");
            },
            |_, _| {
                let rest = format!("cannot be read: it holds more than {LOG_BOUND} bytes");
                of_head("r01-caught", "head-0", &rest)
            },
        ),
        (
            "a side the score names no record for",
            |score, _| logs_of(score, 0).insert("head", Value::Null),
            |_, _| {
                vec![
                    "r01-caught: the score names no record of the proof's rerun on the head"
                        .to_owned(),
                ]
            },
        ),
        (
            "a plant whose record in the score names no records",
            |score, _| drop(plant(score, 0).remove("proof_logs")),
            |_, _| {
                ["head", "plant"]
                    .map(|on| {
                        format!(
                            "r01-caught: the score names no record of the proof's rerun on the {on}"
                        )
                    })
                    .to_vec()
            },
        ),
        (
            "a plant's side that names the record of the rerun on the head",
            |score, _| {
                let head = logs_of(score, 0)
                    .get("head")
                    .expect("the head's record")
                    .clone();
                logs_of(score, 0).insert("plant", head);
            },
            |_, _| {
                vec![format!(
                    "r01-caught: the score names {} for the rerun on the plant, which is no record of \
                     that rerun under proof/artifacts",
                    record_of("head-0")
                )]
            },
        ),
    ];
    for (name, change, reasons) in rows {
        let scratch = Scratch::new("judge-record");
        let before = run(&scratch.0);
        let mut score = before.clone();
        change(&mut score, &scratch.0);
        let refused = judged(&score, &expected(ENVIRONMENT), 0, Some(&scratch.0));
        assert_eq!(
            shown(&refused.reasons),
            reasons(&scratch.0, &before),
            "{name}"
        );
    }
}

#[test]
fn a_side_takes_the_one_path_form_of_its_label_under_the_artifacts() {
    let id = Text::from("r01-caught");
    let taken = |side: Side, path: &str| side.names(&id, &Text::from(path));
    assert!(taken(
        Side::Head,
        "proof/artifacts/head-12/run/artifact.json"
    ));
    assert!(taken(
        Side::Plant,
        "proof/artifacts/plant-r01-caught/run/artifact.json"
    ));
    for path in [
        "proof/artifacts/head-/run/artifact.json",
        "proof/artifacts/head-x/run/artifact.json",
        "proof/artifacts/plant-r01-caught/run/artifact.json",
        "proof/artifacts/head-0/../artifact.json",
        "proof/artifacts/head-0/./artifact.json",
        "proof/artifacts/head-0//artifact.json",
        "proof/artifacts/head-0/run/other.json",
        "proof/artifacts/head-0/run/deeper/artifact.json",
        "proof/artifacts/head-0/run/artifact.json/",
        "proof/artifacts/head-0/run/artifact.json/x/y",
        "proof/artifacts/head-0/artifact.json",
        "/proof/artifacts/head-0/run/artifact.json",
        "../proof/artifacts/head-0/run/artifact.json",
        "proof/kept/head-0/run/artifact.json",
    ] {
        assert!(!taken(Side::Head, path), "{path}");
    }
    for path in [
        "proof/artifacts/head-0/run/artifact.json",
        "proof/artifacts/plant-r02-missed/run/artifact.json",
        "proof/artifacts/plant-/run/artifact.json",
    ] {
        assert!(!taken(Side::Plant, path), "{path}");
    }
}
