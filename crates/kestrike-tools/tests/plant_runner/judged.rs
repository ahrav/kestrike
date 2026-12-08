//! These tests run `plant-runner judge` against the score and the work directory a run of the tool
//! leaves beside the stand-ins: the credit, each exit, and each way a rerun's record and the score
//! can disagree. Each record or score change models a runner defect.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;

use super::fixture::{CAUSE, Done, Fixture, shown, text_of, write_plant};
use super::standins::NO_RECORD;

/// `judge` starts the judge in the fixture's repository on the run's score and work directory, with
/// the run's exit `code` and the plants `names`. Returns `(done, summary)`, where `done` is the
/// judge's process result and `summary` is `None` if `summary.md` cannot be read as UTF-8.
fn judge(fx: &Fixture, names: &[&str], code: &str) -> (Done, Option<String>) {
    judge_with(fx, names, code, fx.work.as_os_str().to_os_string())
}

fn judge_with(fx: &Fixture, names: &[&str], code: &str, work: OsString) -> (Done, Option<String>) {
    let summary = fx.scratch.join("summary.md");
    let _ = fs::remove_file(&summary);
    let mut option = OsString::from("--summary=");
    option.push(&summary);
    let done = judge_into(fx, names, code, work, option);
    (done, fs::read_to_string(&summary).ok())
}

fn judge_into(fx: &Fixture, names: &[&str], code: &str, work: OsString, summary: OsString) -> Done {
    let mut args: Vec<OsString> = vec![
        "judge".into(),
        "--score".into(),
        fx.score.clone().into_os_string(),
        "--work".into(),
        work,
        summary,
        "--runner-exit".into(),
        code.into(),
        "--workers".into(),
        "2".into(),
    ];
    args.extend(
        names
            .iter()
            .map(|name| OsString::from(format!("--plant={name}"))),
    );
    fx.run_with(&args, &fx.environment(&[]), &fx.repo)
}

/// `ran` runs the tool on `names` and asserts that it exits 0, so the judgment that follows is of a
/// run the runner itself sums up as credited.
fn ran(fx: &mut Fixture, names: &[&str]) {
    let done = fx.run(names, &[]);
    assert_eq!(done.code, 0, "{}", done.stderr);
}

/// `log_of` is the path and the digest the score names for `side` of the plant `name`.
fn log_of(fx: &Fixture, name: &str, side: &str) -> (String, String) {
    let (_, plants) = fx.results();
    let Some(Value::Object(logs)) = plants[name].get("proof_logs") else {
        panic!("{name} names its proof's records")
    };
    let Some(Value::Object(log)) = logs.get(side) else {
        panic!("{name} names its record on the {side}")
    };
    let member = |name: &str| text_of(log.get(name).expect("a named record's member"));
    (member("path"), member("sha256"))
}

fn altered(fx: &Fixture, change: impl FnOnce(&mut Object)) {
    let text = fs::read_to_string(&fx.score).expect("the score reads");
    let Ok(Value::Object(mut score)) = json::parse(&text) else {
        panic!("the score is a JSON object")
    };
    change(&mut score);
    fs::write(&fx.score, json::indented_in_order(&Value::Object(score)))
        .expect("the score is written");
}

/// `rescored` rewrites the run's score with `change` applied to the record of the plant `name`.
fn rescored(fx: &Fixture, name: &str, change: impl FnOnce(&mut Object)) {
    altered(fx, |score| {
        let Some(Value::Array(plants)) = score.get_mut("plants") else {
            panic!("the score lists its plants")
        };
        let record = plants.iter_mut().find_map(|plant| match plant {
            Value::Object(plant) if plant.get("id").is_some_and(|id| text_of(id) == name) => {
                Some(plant)
            }
            _ => None,
        });
        change(record.expect("the score holds the plant"));
    });
}

fn renamed(fx: &Fixture, name: &str, side: &str, path: &str, bytes: &[u8]) {
    let named = format!(
        r#"{{"path": {}, "sha256": "{}"}}"#,
        json::text(&Value::String(path.into())),
        hexdigest(bytes)
    );
    rescored(fx, name, |record| match record.get_mut("proof_logs") {
        Some(Value::Object(logs)) => {
            logs.insert(side, json::parse(&named).expect("the member parses"));
        }
        _ => panic!("the record names its proof's records"),
    });
}

fn record_at(fx: &Fixture, path: &str) -> PathBuf {
    fx.work.join(Path::new(path))
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn the_score_names_each_rerun_s_record_with_the_digest_of_the_bytes_that_stand_there() {
    let mut fx = Fixture::new();
    ran(&mut fx, &["p-catch", "p-miss"]);
    for name in ["p-catch", "p-miss"] {
        let (head, head_digest) = log_of(&fx, name, "head");
        let (planted, planted_digest) = log_of(&fx, name, "plant");
        assert!(
            head.starts_with("proof/artifacts/head-0/stand-in-")
                && head.ends_with("-1-local/artifact.json"),
            "{head}"
        );
        assert!(
            planted.starts_with(&format!("proof/artifacts/plant-{name}/stand-in-"))
                && planted.ends_with("-1-local/artifact.json"),
            "{planted}"
        );
        for (path, digest, exit) in [(&head, &head_digest, 0), (&planted, &planted_digest, 1)] {
            let bytes = fs::read(record_at(&fx, path)).expect("the named record reads");
            assert_eq!(*digest, hexdigest(&bytes), "{path}");
            let Ok(Value::Object(record)) = json::parse(&String::from_utf8_lossy(&bytes)) else {
                panic!("{path} holds a JSON object")
            };
            assert_eq!(shown(record.get("exit")), exit.to_string(), "{path}");
        }
    }
    assert_eq!(
        log_of(&fx, "p-catch", "head"),
        log_of(&fx, "p-miss", "head")
    );
}

#[test]
fn a_rerun_whose_helper_leaves_no_record_keeps_its_result_and_the_judge_refuses_the_score() {
    let mut fx = Fixture::new();
    let done = fx.run(&["p-catch", "p-miss"], &[(NO_RECORD, r#"["pass"]"#)]);
    assert_eq!(done.code, 0, "{}", done.stderr);
    let unnamed = "\np-miss: the record of the proof's rerun on the plant cannot be named: No such \
                   file or directory\n";
    assert!(done.stderr.contains(unnamed), "{}", done.stderr);
    let record = fx.verdict("p-miss", "missed", "");
    assert_eq!(shown(record.get("proof_exits")), r#"{"head":0,"plant":1}"#);
    let Some(Value::Object(logs)) = record.get("proof_logs") else {
        panic!("p-miss names its proof's records")
    };
    assert_eq!(shown(logs.get("plant")), "null");
    assert!(matches!(logs.get("head"), Some(Value::Object(_))));
    let (judged, _) = judge(&fx, &["p-catch", "p-miss"], "0");
    assert_eq!(judged.code, 1, "{}", judged.stderr);
    assert_eq!(
        judged.stdout,
        "p-miss: the score names no record of the proof's rerun on the plant\n"
    );
}

#[test]
fn a_plant_whose_reruns_give_no_verdict_names_no_record() {
    let mut fx = Fixture::new();
    let done = fx.run(&["p-brokenproof"], &[]);
    assert_eq!(done.code, 3, "{}", done.stderr);
    let record = fx.verdict("p-brokenproof", "no verdict", "exited 3");
    assert_eq!(shown(record.get("proof_exits")), "null");
    assert_eq!(shown(record.get("proof_logs")), "null");
}

#[test]
fn the_judge_credits_a_run_whose_score_and_records_agree_and_writes_the_summary() {
    let mut fx = Fixture::new();
    ran(&mut fx, &["p-catch", "p-miss"]);
    let (written, plants) = fx.results();
    let (judged, summary) = judge(&fx, &["p-miss", "p-catch"], "0");
    assert_eq!(
        (judged.code, judged.stdout.as_str(), judged.stderr.as_str()),
        (0, "", "")
    );
    let Some(Value::Object(settings)) = written.get("settings") else {
        panic!("the score holds its settings")
    };
    let reason = |name: &str| text_of(plants[name].get("reason").expect("a reason"));
    assert_eq!(
        summary.expect("the judge wrote the summary"),
        format!(
            "### Plants: credited, 1 of 2 caught, 1 missed with their declared cause (runner exit 0)\n\
             - 1 of 2 plants at commit {}; selected: p-miss, p-catch; 2 workers; campaign sha256 {}\n\
             - `p-catch`: caught ({}); proof exits {{'head': 0, 'plant': 1}}\n\
             - `p-miss`: missed ({}); proof exits {{'head': 0, 'plant': 1}}; declared cause `workload`\n",
            fx.head,
            text_of(
                settings
                    .get("campaign_sha256")
                    .expect("the campaign's digest")
            ),
            reason("p-catch"),
            reason("p-miss"),
        )
    );
}

#[test]
fn the_judge_refuses_a_score_whose_record_disagrees_is_missing_or_is_another_run_s() {
    let mut fx = Fixture::new();
    ran(&mut fx, &["p-catch", "p-miss"]);
    let (path, _) = log_of(&fx, "p-miss", "plant");
    let kept = fs::read(record_at(&fx, &path)).expect("the record reads");
    let passed = String::from_utf8_lossy(&kept).replace(r#""exit":1"#, r#""exit":0"#);
    assert_ne!(passed.as_bytes(), kept, "the record states its exit");
    fs::write(record_at(&fx, &path), &passed).expect("the record is written");
    renamed(&fx, "p-miss", "plant", &path, passed.as_bytes());
    let (judged, summary) = judge(&fx, &["p-catch", "p-miss"], "0");
    assert_eq!(judged.code, 1, "{}", judged.stderr);
    assert_eq!(
        judged.stdout,
        format!(
            "p-miss: the record {path} of the rerun on the plant states the exit 0, and the score \
             states 1\n"
        )
    );
    let summary = summary.expect("the judge wrote the summary");
    assert!(
        summary.starts_with("### Plants: red (runner exit 0)\n"),
        "{summary}"
    );

    let mut fx = Fixture::new();
    ran(&mut fx, &["p-catch", "p-miss"]);
    let (path, named) = log_of(&fx, "p-catch", "head");
    let kept = fs::read(record_at(&fx, &path)).expect("the record reads");
    fs::remove_file(record_at(&fx, &path)).expect("the record is removed");
    let (judged, _) = judge(&fx, &["p-catch", "p-miss"], "0");
    assert_eq!(judged.code, 1, "{}", judged.stderr);
    let missing = |name: &str| {
        format!(
            "{name}: the record {path} of the rerun on the head cannot be read: No such file or \
             directory"
        )
    };
    assert_eq!(
        judged.stdout,
        format!("{}; {}\n", missing("p-catch"), missing("p-miss"))
    );

    let mut other = Fixture::new();
    ran(&mut other, &["p-catch", "p-miss"]);
    let (elsewhere, _) = log_of(&other, "p-catch", "head");
    let another = fs::read(record_at(&other, &elsewhere)).expect("the other run's record reads");
    assert_ne!(another, kept, "two runs leave two records of one proof");
    fs::write(record_at(&fx, &path), &another).expect("the record is written");
    let (judged, _) = judge(&fx, &["p-catch", "p-miss"], "0");
    assert_eq!(judged.code, 1, "{}", judged.stderr);
    let swapped = |name: &str| {
        format!(
            "{name}: the record {path} of the rerun on the head has the SHA-256 {}, and the score \
             names {named}",
            hexdigest(&another)
        )
    };
    assert_eq!(
        judged.stdout,
        format!("{}; {}\n", swapped("p-catch"), swapped("p-miss"))
    );
}

#[test]
fn the_judge_refuses_a_run_that_named_no_work_directory_and_a_runner_that_exited_nonzero() {
    let mut fx = Fixture::new();
    ran(&mut fx, &["p-catch", "p-miss"]);
    let (judged, _) = judge_with(&fx, &["p-catch", "p-miss"], "0", OsString::new());
    assert_eq!(judged.code, 1, "{}", judged.stderr);
    assert_eq!(
        judged.stdout,
        "the run named no work directory, so no record of a proof rerun is read\n"
    );
    let (judged, summary) = judge(&fx, &["p-catch", "p-miss"], "3");
    assert_eq!(judged.code, 1, "{}", judged.stderr);
    assert_eq!(judged.stdout, "the plant runner exited 3\n");
    let summary = summary.expect("the judge wrote the summary");
    assert!(
        summary.starts_with("### Plants: red (runner exit 3)\n"),
        "{summary}"
    );
}

#[test]
fn a_plant_named_twice_counts_once_and_stands_for_no_other() {
    let mut fx = Fixture::new();
    ran(&mut fx, &["p-miss"]);
    let (judged, summary) = judge(&fx, &["p-miss", "p-miss"], "0");
    assert_eq!(judged.code, 0, "{}{}", judged.stdout, judged.stderr);
    let summary = summary.expect("the judge wrote the summary");
    assert!(
        summary.contains("; selected: p-miss; 2 workers; "),
        "{summary}"
    );
    let (judged, _) = judge(&fx, &["p-catch", "p-miss", "p-miss"], "0");
    assert_eq!(judged.code, 1, "{}", judged.stderr);
    assert_eq!(
        judged.stdout,
        "the score holds the plants p-miss, and the run selected p-catch, p-miss\n"
    );
    let mut fx = Fixture::new();
    ran(&mut fx, &["p-catch", "p-miss"]);
    let (judged, _) = judge(&fx, &["p-miss", "p-miss"], "0");
    assert_eq!(judged.code, 1, "{}", judged.stderr);
    assert_eq!(
        judged.stdout,
        "the score holds the plants p-catch, p-miss, and the run selected p-miss\n"
    );
}

#[test]
fn the_judge_makes_no_judgment_of_a_score_or_a_command_line_it_cannot_read() {
    let mut fx = Fixture::new();
    ran(&mut fx, &["p-catch", "p-miss"]);
    let whole = fs::read_to_string(&fx.score).expect("the score reads");
    let score = fx.score.display().to_string();
    let twice = whole.replacen("{\n", "{\n  \"commit\": \"another\",\n", 1);
    assert_ne!(twice, whole, "the score opens with its commit");
    let rows: [(&str, Option<&str>, String); 4] = [
        (
            "a repeated member",
            Some(twice.as_str()),
            format!(
                "plant-runner judge: the score {score} is no JSON with unique members: repeated \
                 member commit\n"
            ),
        ),
        (
            "no plant list",
            Some(r#"{"commit": "c", "sentence": "s", "settings": {"campaign_sha256": "d"}}"#),
            "plant-runner judge: the score holds no `plants`\n".to_owned(),
        ),
        (
            "no JSON",
            Some("a score\n"),
            format!(
                "plant-runner judge: the score {score} is no JSON with unique members: expected a \
                 value at byte 0\n"
            ),
        ),
        (
            "no score",
            None,
            format!(
                "plant-runner judge: the score {score} cannot be read: No such file or directory\n"
            ),
        ),
    ];
    for (name, text, refusal) in rows {
        match text {
            Some(text) => fs::write(&fx.score, text).expect("the score is written"),
            None => fs::remove_file(&fx.score).expect("the score is removed"),
        }
        let (judged, summary) = judge(&fx, &["p-catch", "p-miss"], "0");
        assert_eq!(
            (judged.code, judged.stdout.as_str(), judged.stderr.as_str()),
            (2, "", refusal.as_str()),
            "{name}"
        );
        assert_eq!(summary, None, "{name}");
    }
    fs::write(&fx.score, &whole).expect("the score is written");
    let (judged, summary) = judge(&fx, &["p-absent"], "0");
    assert_eq!(
        (judged.code, judged.stdout.as_str(), judged.stderr.as_str()),
        (2, "", "plant-runner judge: no plant named p-absent\n")
    );
    assert_eq!(summary, None);
    let args = ["judge", "--score", "score.json"].map(OsString::from);
    let refused = fx.run_with(&args, &fx.environment(&[]), &fx.repo);
    assert_eq!((refused.code, refused.stdout.as_str()), (2, ""));
    assert!(
        refused
            .stderr
            .starts_with("usage: plant-runner judge [-h] --score PATH --work DIR ")
            && refused.stderr.contains("\nplant-runner judge: error: "),
        "{}",
        refused.stderr
    );
}

#[test]
fn the_help_of_the_judge_and_of_the_run_say_what_a_credit_holds() {
    let fx = Fixture::new();
    let env = fx.environment(&[]);
    let help = fx.run_with(&["judge", "-h"].map(OsString::from), &env, &fx.repo);
    assert_eq!((help.code, help.stderr.as_str()), (0, ""));
    assert!(
        help.stdout.starts_with("usage: plant-runner judge [-h] "),
        "{}",
        help.stdout
    );
    for words in [
        "a run that sums its reruns up wrongly",
        "a run that writes false records is credited",
    ] {
        assert!(
            flat(&help.stdout).contains(words),
            "{words:?} in {}",
            help.stdout
        );
    }
    let run = fx.run_with(&[OsString::from("-h")], &env, &fx.repo);
    assert_eq!((run.code, run.stderr.as_str()), (0, ""));
    for words in ["plant-runner judge", "`proof_logs`"] {
        assert!(
            flat(&run.stdout).contains(words),
            "{words:?} in {}",
            run.stdout
        );
    }
}

#[test]
fn the_judge_appends_its_summary_and_makes_no_judgment_where_it_cannot_write_it() {
    let mut fx = Fixture::new();
    ran(&mut fx, &["p-catch", "p-miss"]);
    let work = fx.work.as_os_str().to_os_string();
    let kept = fx.scratch.join("kept.md");
    fs::write(&kept, "an earlier line\n").expect("the summary is written");
    let mut option = OsString::from("--summary=");
    option.push(&kept);
    let judged = judge_into(&fx, &["p-catch", "p-miss"], "0", work.clone(), option);
    assert_eq!(judged.code, 0, "{}{}", judged.stdout, judged.stderr);
    let appended = fs::read_to_string(&kept).expect("the summary reads");
    let lines: Vec<&str> = appended.lines().collect();
    assert_eq!(lines.len(), 5, "{appended}");
    assert_eq!(lines[0], "an earlier line");
    assert!(
        lines[1].starts_with("### Plants: credited, 1 of 2 caught, "),
        "{appended}"
    );
    assert!(lines[3].starts_with("- `p-catch`: caught ("), "{appended}");

    let absent = fx.scratch.join("absent").join("summary.md");
    let mut option = OsString::from("--summary=");
    option.push(&absent);
    let judged = judge_into(&fx, &["p-catch", "p-miss"], "0", work.clone(), option);
    assert_eq!(
        (judged.code, judged.stdout.as_str(), judged.stderr.as_str()),
        (
            2,
            "",
            format!(
                "plant-runner judge: the summary {} cannot be written: No such file or directory\n",
                absent.display()
            )
            .as_str()
        )
    );

    let full = OsString::from("--summary=/dev/full");
    let judged = judge_into(&fx, &["p-catch", "p-miss"], "0", work.clone(), full);
    assert_eq!(
        (judged.code, judged.stdout.as_str(), judged.stderr.as_str()),
        (
            2,
            "",
            "plant-runner judge: the summary /dev/full cannot be written: No space left on device\n"
        )
    );

    let dashed = OsString::from("--summary=-report.md");
    let judged = judge_into(&fx, &["p-catch", "p-miss"], "0", work, dashed);
    assert_eq!(judged.code, 0, "{}{}", judged.stdout, judged.stderr);
    let report = fs::read_to_string(fx.repo.join("-report.md")).expect("the summary reads");
    assert!(report.starts_with("### Plants: credited, "), "{report}");
}

#[test]
fn a_value_with_a_line_break_stays_on_one_line_and_a_lone_surrogate_gets_no_judgment() {
    let mut fx = Fixture::new();
    ran(&mut fx, &["p-catch", "p-miss"]);
    let credited = fs::read(&fx.score).expect("the score reads");
    fn lone() -> Value {
        json::parse(r#""half \ud800 of a pair""#).expect("the text parses")
    }
    type Change = fn(&Fixture);
    let kept = fx.scratch.join("kept.md");
    let mut option = OsString::from("--summary=");
    option.push(&kept);
    let rows: [(&str, Change); 3] = [
        ("plants[0].reason", |fx| {
            rescored(fx, "p-catch", |record| record.insert("reason", lone()));
        }),
        ("sentence", |fx| {
            altered(fx, |score| score.insert("sentence", lone()));
        }),
        ("settings.campaign_sha256", |fx| {
            altered(fx, |score| match score.get_mut("settings") {
                Some(Value::Object(settings)) => settings.insert("campaign_sha256", lone()),
                _ => panic!("the score holds its settings"),
            });
        }),
    ];
    for (member, change) in rows {
        fs::write(&fx.score, &credited).expect("the score is written");
        change(&fx);
        fs::write(&kept, "an earlier line\n").expect("the summary is written");
        let work = fx.work.as_os_str().to_os_string();
        let judged = judge_into(&fx, &["p-catch", "p-miss"], "0", work, option.clone());
        assert_eq!(
            (judged.code, judged.stdout.as_str(), judged.stderr.as_str()),
            (
                2,
                "",
                format!(
                    "plant-runner judge: the score holds a lone surrogate in `{member}`, which \
                     the summary cannot hold\n"
                )
                .as_str()
            )
        );
        assert_eq!(
            fs::read(&kept).expect("the summary reads"),
            b"an earlier line\n",
            "{member}"
        );
    }
    fs::write(&fx.score, &credited).expect("the score is written");

    rescored(&fx, "p-catch", |record| {
        record.insert("result", Value::String("no verdict".into()));
        record.insert("reason", Value::String("a first line\nand a second".into()));
    });
    let (judged, summary) = judge(&fx, &["p-catch", "p-miss"], "0");
    assert_eq!(judged.code, 1, "{}", judged.stderr);
    assert_eq!(
        judged.stdout,
        "p-catch: no verdict (a first line\\nand a second)\n"
    );
    let summary = summary.expect("the judge wrote the summary");
    assert_eq!(summary.lines().count(), 4, "{summary}");
    assert!(
        summary.contains(r"- `p-catch`: no verdict (a first line\nand a second); proof exits "),
        "{summary}"
    );
}

#[test]
fn the_judge_reads_a_score_of_more_than_64_mib_whole() {
    let mut fx = Fixture::new();
    ran(&mut fx, &["p-catch", "p-miss"]);
    let mut padded = vec![b' '; 65 << 20];
    padded.extend(fs::read(&fx.score).expect("the score reads"));
    let mut bounds = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes the process's file size limits into the local `bounds`.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut bounds) };
    assert_eq!(read, 0, "{}", std::io::Error::last_os_error());
    let needed = u64::try_from(padded.len()).expect("the score's length fits u64");
    assert!(
        bounds.rlim_cur == libc::RLIM_INFINITY || bounds.rlim_cur >= needed,
        "the soft file size limit of {} bytes is below the {needed} bytes of the padded score",
        bounds.rlim_cur
    );
    fs::write(&fx.score, padded).expect("the score takes 65 MiB of spaces ahead of its text");
    let length = fs::metadata(&fx.score).expect("the score's status").len();
    assert!(length > 64 << 20, "{length}");
    let (judged, _) = judge(&fx, &["p-catch", "p-miss"], "0");
    assert_eq!(
        (judged.code, judged.stdout.as_str(), judged.stderr.as_str()),
        (0, "", "")
    );
}

#[test]
fn the_judge_holds_a_record_s_target_to_the_plant_s_record_in_the_store() {
    let mut fx = Fixture::new();
    write_plant(
        &fx.store,
        "p-unit",
        ("pass", &["a"], CAUSE, "base"),
        &[("target", "\"failover_unit\"")],
        None,
    );
    fx.commit("a plant whose proof builds in a test target");
    ran(&mut fx, &["p-unit"]);
    let (judged, _) = judge(&fx, &["p-unit"], "0");
    assert_eq!(judged.code, 0, "{}{}", judged.stdout, judged.stderr);

    let mut reasons = Vec::new();
    for side in ["head", "plant"] {
        let (path, _) = log_of(&fx, "p-unit", side);
        let kept = fs::read_to_string(record_at(&fx, &path)).expect("the record reads");
        let other = kept.replace(r#""target":"failover_unit""#, r#""target":"net_unit""#);
        assert_ne!(other, kept, "the record states its target");
        fs::write(record_at(&fx, &path), &other).expect("the record is written");
        renamed(&fx, "p-unit", side, &path, other.as_bytes());
        reasons.push(format!(
            "p-unit: the record {path} of the rerun on the {side} is of the test a::test in the \
             target net_unit, and the plant's record names the proof a::test in the target \
             failover_unit"
        ));
    }
    rescored(&fx, "p-unit", |record| {
        record.insert("target", Value::String("net_unit".into()));
    });
    let (judged, _) = judge(&fx, &["p-unit"], "0");
    assert_eq!(judged.code, 1, "{}", judged.stderr);
    assert_eq!(judged.stdout, format!("{}\n", reasons.join("; ")));
}
