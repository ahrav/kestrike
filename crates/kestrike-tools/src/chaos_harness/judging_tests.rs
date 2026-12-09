use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::PathBuf;
use std::time::Duration;

use super::*;
use crate::chaos_judges::core::evidence_support::object;
use crate::fixtures::tests::script;
use crate::json;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;

const EXPECTED: &str = r#"{"row": "ks-one", "scenario": "ks-upload", "mode": "live", "defect": "",
  "command": ["chaos-judge-invariant", "ks-one"], "evidence": {"run.json": "aa"},
  "system_build": "bb", "harness": {"chaos-run-scenario": "cc"},
  "judge": {"chaos-judge-invariant": "dd"}, "rows": {"ks-one": "ee", "ks-upload": "ff"},
  "run_id": "run-1", "started": "2026-12-08T10:00:00Z"}"#;

const RECEIPT: &str = r#"{"key": {"row": "ks-one", "scenario": "ks-upload", "mode": "live",
  "defect": "", "command": ["chaos-judge-invariant", "ks-one"], "evidence": {"run.json": "aa"},
  "system_build": "bb", "harness": {"chaos-run-scenario": "cc"},
  "judge": {"chaos-judge-invariant": "dd"}, "rows": {"ks-one": "ee", "ks-upload": "ff"},
  "outcome": "held", "detail": "every run held the rule text"},
 "run": {"run_id": "run-1", "started": "2026-12-08T10:00:00Z", "judged": "2026-12-08T10:00:00Z",
  "interpreter": "chaos-judge-invariant 0.1.0"}}"#;

fn expected() -> Object {
    object(EXPECTED)
}

fn changed(from: &str, to: &str) -> String {
    assert_eq!(
        RECEIPT.matches(from).count(),
        1,
        "{from} stands once in the receipt"
    );
    RECEIPT.replace(from, to)
}

fn coded(exit: u8) -> Code {
    [HELD, BROKEN, INVALID, INCOMPLETE][usize::from(exit)]
}

fn accepted(receipt: &str, rule: Option<&str>, code: u8) -> bool {
    let rule = rule.map(Text::from);
    receipt_accepted(receipt.as_bytes(), &expected(), rule.as_ref(), coded(code))
}

#[test]
fn a_receipt_is_accepted_when_it_names_the_judgement_the_outcome_and_a_time_from_the_start_on() {
    assert!(accepted(RECEIPT, None, 0));
    assert!(accepted(
        &changed(
            r#""judged": "2026-12-08T10:00:00Z""#,
            r#""judged": "2026-12-08T10:00:01Z""#
        ),
        None,
        0
    ));
    for (outcome, code) in [("invalid", 2), ("incomplete", 3)] {
        assert!(accepted(
            &changed(
                r#""outcome": "held""#,
                &format!(r#""outcome": "{outcome}""#)
            ),
            None,
            code
        ));
    }
    assert!(
        !accepted(RECEIPT, None, 2),
        "the outcome is the one of the judge's exit"
    );
}

#[test]
fn a_receipt_that_differs_in_one_bound_member_is_refused() {
    for (from, to) in [
        (r#""row": "ks-one""#, r#""row": "ks-two""#),
        (r#""scenario": "ks-upload""#, r#""scenario": "ks-other""#),
        (r#""mode": "live""#, r#""mode": "control""#),
        (r#""defect": """#, r#""defect": "k9""#),
        (
            r#"["chaos-judge-invariant", "ks-one"]"#,
            r#"["chaos-judge-validity", "ks-one"]"#,
        ),
        (r#"{"run.json": "aa"}"#, r#"{"run.json": "ab"}"#),
        (
            r#"{"run.json": "aa"}"#,
            r#"{"run.json": "aa", "more": null}"#,
        ),
        (r#""system_build": "bb""#, r#""system_build": "bc""#),
        (
            r#"{"chaos-run-scenario": "cc"}"#,
            r#"{"chaos-run-scenario": "cd"}"#,
        ),
        (
            r#"{"chaos-judge-invariant": "dd"}"#,
            r#"{"chaos-judge-invariant": "de"}"#,
        ),
        (
            r#"{"ks-one": "ee", "ks-upload": "ff"}"#,
            r#"{"ks-one": "ee"}"#,
        ),
        (r#""run_id": "run-1""#, r#""run_id": "run-2""#),
        (
            r#""started": "2026-12-08T10:00:00Z""#,
            r#""started": "2026-12-08T09:59:59Z""#,
        ),
        (
            r#""judged": "2026-12-08T10:00:00Z""#,
            r#""judged": "2026-12-08T09:59:59Z""#,
        ),
        (
            r#""judged": "2026-12-08T10:00:00Z""#,
            r#""judged": "2026-12-08 10:00:00Z""#,
        ),
        (
            r#""judged": "2026-12-08T10:00:00Z""#,
            r#""judged": "2026-12-08T10:00:00Z ""#,
        ),
        (
            r#""judged": "2026-12-08T10:00:00Z""#,
            r#""judged": 20261208"#,
        ),
        (
            r#""judged": "2026-12-08T10:00:00Z""#,
            r#""judged": "2026-12-09X10:00:00Z""#,
        ),
        (
            r#""judged": "2026-12-08T10:00:00Z""#,
            r#""judged": "2026-12-09T10:00:00X""#,
        ),
        (
            r#""judged": "2026-12-08T10:00:00Z""#,
            r#""judged": "2026-12:09T10:00:00Z""#,
        ),
        (
            r#""judged": "2026-12-08T10:00:00Z""#,
            r#""judged": "2026-12-09T10-00:00Z""#,
        ),
        (
            r#""judged": "2026-12-08T10:00:00Z""#,
            r#""judged": "2026-12-09T10:00:0Z""#,
        ),
        (
            r#""detail": "every run held the rule text""#,
            r#""detail": ["every run held"]"#,
        ),
        (r#""mode": "live","#, ""),
        (r#""key": {"#, r#""lock": {"#),
        (r#""run": {"#, r#""ran": {"#),
    ] {
        assert!(!accepted(&changed(from, to), None, 0), "{from} as {to}");
    }
    assert!(!accepted("[]", None, 0));
    assert!(!accepted("{", None, 0));
    assert!(!accepted(&format!("{RECEIPT} {RECEIPT}"), None, 0));
    let twice = changed(
        r#""outcome": "held""#,
        r#""outcome": "held", "outcome": "held""#,
    );
    assert!(!accepted(&twice, None, 0), "a member named twice");
    let later = changed(
        r#""judged": "2026-12-08T10:00:00Z""#,
        r#""judged": "2026-13-99T99:99:99Z""#,
    );
    assert!(
        accepted(&later, None, 0),
        "the time's form is its characters' classes, as the script's pattern takes it"
    );
}

#[test]
fn a_broken_receipt_is_one_of_a_row_with_a_rule_text_that_its_detail_holds() {
    let broken = changed(r#""outcome": "held""#, r#""outcome": "broken""#);
    assert!(accepted(&broken, Some("the rule text"), 1));
    assert!(!accepted(&broken, Some("another rule"), 1));
    assert!(
        !accepted(&broken, None, 1),
        "a row without a rule text has no broken receipt"
    );
    assert!(
        accepted(RECEIPT, Some("another rule"), 0),
        "the rule binds a broken receipt alone"
    );
    assert!(
        accepted(&broken, Some(""), 1),
        "an empty rule text stands in every detail, as in the script"
    );
}

#[test]
fn a_runs_result_is_incomplete_then_broken_by_an_invariant_then_the_largest_code() {
    let codes = |codes: &[Option<u8>]| -> Vec<Decided> {
        let names = ["ks-upload", "ks-one", "ks-two"];
        names
            .iter()
            .zip(codes)
            .map(|(name, code)| ((*name).to_owned(), code.map(coded)))
            .collect()
    };
    for (given, expected) in [
        (&[Some(0), Some(0), Some(0)][..], 0),
        (&[Some(0), Some(1), Some(3)], 1),
        (&[Some(1), Some(0), Some(0)], 1),
        (&[Some(1), Some(2), Some(0)], 2),
        (&[Some(0), Some(2), Some(3)], 3),
        (&[Some(0), None, Some(1)], 3),
        (&[None], 3),
        (&[Some(2)], 2),
        (&[], 3),
    ] {
        assert_eq!(result("ks-upload", &codes(given)), expected, "{given:?}");
    }
}

#[test]
fn the_evidence_map_names_each_regular_file_by_its_digest_and_each_link_by_null() {
    let scratch = Scratch::new("chaos-harness-evidence");
    fs::write(scratch.0.join("run.json"), b"{}\n").expect("the file");
    fs::write(scratch.0.join("history.jsonl"), b"").expect("the file");
    symlink("run.json", scratch.0.join("linked")).expect("the link");
    fs::create_dir(scratch.0.join("folder")).expect("the directory");
    let digests = evidence_digests(&scratch.0).expect("the evidence");
    let expected = format!(
        r#"{{"history.jsonl":"{}","linked":null,"run.json":"{}"}}"#,
        hexdigest(b""),
        hexdigest(b"{}\n")
    );
    assert_eq!(json::text(&Value::Object(digests)), expected);
    let absent = evidence_digests(&scratch.0.join("absent")).expect_err("no directory");
    assert!(
        absent
            .shown()
            .to_string()
            .starts_with("FileNotFoundError: ")
    );
}

const JUDGE: &str = r#"#!/bin/sh
echo "$PWD|$*" > "$STAND/args.$3"
[ -f "$STAND/act" ] && . "$STAND/act"
[ -f "$STAND/receipt.$3" ] && /usr/bin/cp "$STAND/receipt.$3" "$7"
echo "the verdict line of $3"; echo "a warning of $3" >&2
exit "$(/usr/bin/cat "$STAND/exit" 2>/dev/null || echo 0)"
"#;

struct Bench {
    scratch: Scratch,
    program: Vec<OsString>,
    environ: Environ,
}

impl Bench {
    fn new() -> Self {
        let scratch = Scratch::new("chaos-harness-judging");
        for directory in ["stand", "top", "evidence", "staging", "receipts", "scratch"] {
            fs::create_dir(scratch.0.join(directory)).expect("the directory is new");
        }
        script(&scratch.0.join("tool"), JUDGE);
        let program = vec![
            scratch.0.join("tool").into_os_string(),
            OsString::from("the-top"),
        ];
        let stand = scratch.0.join("stand").into_os_string();
        let environ = vec![(OsString::from("STAND"), stand)];
        fs::write(scratch.0.join("stand/receipt.ks-one"), RECEIPT).expect("the receipt");
        Self {
            scratch,
            program,
            environ,
        }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.scratch.0.join(name)
    }

    fn file(&self, name: &str) -> String {
        fs::read_to_string(self.at(name)).unwrap_or_else(|_| String::from("<absent>"))
    }

    fn judge(&self, wait: Duration) -> (Option<u8>, Vec<(u8, String)>) {
        let table = [Judge {
            tool: "chaos-judge-invariant",
            digest: "dd",
        }];
        let (top, evidence) = (self.at("top"), self.at("evidence"));
        let (staging, receipts, scratch) =
            (self.at("staging"), self.at("receipts"), self.at("scratch"));
        let judges = Judges {
            top: &top,
            program: &self.program,
            table: &table,
            sources: crate::chaos_harness::tests::built,
            environ: &self.environ,
            wait,
        };
        let places = Places {
            evidence: &evidence,
            staging: &staging,
            receipts: &receipts,
            scratch: &scratch,
        };
        let row = Judged {
            id: "ks-one".to_owned(),
            row: Object::new(),
            tool: "chaos-judge-invariant".to_owned(),
        };
        let (code, notes) = judges.judge(&row, &expected(), None, &places);
        let notes = notes
            .into_iter()
            .map(|(stream, text)| (stream, text.to_string()));
        (code.map(Code::exit), notes.collect())
    }
}

const RELAYED: [(u8, &str); 2] = [
    (2, "a warning of ks-one"),
    (1, "the verdict line of ks-one"),
];

fn relayed() -> Vec<(u8, String)> {
    RELAYED
        .iter()
        .map(|(stream, text)| (*stream, (*text).to_owned()))
        .collect()
}

#[test]
fn a_judge_starts_in_the_top_with_its_row_and_its_accepted_receipt_is_placed_as_a_new_file() {
    let bench = Bench::new();
    assert_eq!(bench.judge(JUDGE_WAIT), (Some(0), relayed()));
    let top = fs::canonicalize(bench.at("top")).expect("the top");
    let (evidence, staged) = (bench.at("evidence"), bench.at("staging/ks-one.json"));
    assert_eq!(
        bench.file("stand/args.ks-one"),
        format!(
            "{}|the-top chaos-judge-invariant ks-one --evidence {} --receipt {}\n",
            top.display(),
            evidence.display(),
            staged.display()
        )
    );
    assert_eq!(bench.file("receipts/ks-one.json"), RECEIPT);
    assert!(!staged.exists(), "the staged receipt is removed");
    let mode = fs::metadata(bench.at("scratch/judge-ks-one.out")).expect("the capture file");
    assert_eq!(mode.permissions().mode() & 0o177, 0);
    assert_eq!(
        bench.file("scratch/judge-ks-one.err"),
        "a warning of ks-one\n"
    );
}

#[test]
fn a_judge_decided_nothing_for_each_end_that_leaves_no_accepted_receipt() {
    let undecided = |prepare: &dyn Fn(&Bench)| {
        let bench = Bench::new();
        prepare(&bench);
        let (code, notes) = bench.judge(JUDGE_WAIT);
        assert_eq!(code, None);
        assert!(
            !bench.at("staging/ks-one.json").exists(),
            "the staged receipt is removed"
        );
        (bench, notes)
    };
    let set = |bench: &Bench, name: &str, text: &str| {
        fs::write(bench.at("stand").join(name), text).expect("the stand-in's control file");
    };
    for exit in ["4", "1", "2"] {
        let (bench, notes) = undecided(&|bench| set(bench, "exit", exit));
        assert_eq!(notes, relayed(), "exit {exit}");
        assert_eq!(
            bench.file("receipts/ks-one.json"),
            "<absent>",
            "exit {exit}"
        );
    }
    let (bench, notes) = undecided(&|bench| set(bench, "act", "kill -KILL $$"));
    assert_eq!(notes, [], "a judge a signal ended relays nothing");
    assert_eq!(bench.file("receipts/ks-one.json"), "<absent>");
    let (bench, notes) = undecided(&|bench| {
        fs::remove_file(bench.at("stand/receipt.ks-one")).expect("the receipt");
    });
    let staged = bench.at("staging/ks-one.json");
    let unkept = format!(
        "run_scenario: the receipt of ks-one was not kept: cannot read {}: it does not exist",
        staged.display()
    );
    assert_eq!(notes[2], (2, unkept));
    let (bench, notes) = undecided(&|bench| {
        fs::write(bench.at("receipts/ks-one.json"), b"earlier").expect("an earlier receipt");
    });
    assert_eq!(
        bench.file("receipts/ks-one.json"),
        "earlier",
        "an entry at the final name stays"
    );
    assert!(
        notes[2]
            .1
            .starts_with("run_scenario: the receipt of ks-one was not kept: "),
        "{notes:?}"
    );
    let (bench, notes) = undecided(&|bench| {
        fs::write(bench.at("scratch/judge-ks-one.out"), b"earlier\n").expect("a capture file");
    });
    assert_eq!(
        bench.file("stand/args.ks-one"),
        "<absent>",
        "the judge started"
    );
    assert_eq!(notes[0], (1, "earlier".to_owned()));
    assert!(
        notes[1]
            .1
            .starts_with("run_scenario: cannot run the judge of ks-one: "),
        "{notes:?}"
    );
}

#[test]
fn a_judge_past_its_wait_is_killed_and_decided_nothing() {
    let bench = Bench::new();
    fs::write(
        bench.at("stand/act"),
        r#"echo early; echo "$$" > "$STAND/pid"; exec /usr/bin/sleep 600"#,
    )
    .expect("the control file");
    let started = std::time::Instant::now();
    let (code, notes) = bench.judge(Duration::from_millis(1500));
    assert!(started.elapsed() < Duration::from_secs(60));
    assert_eq!(code, None);
    let late = "run_scenario: the judge of ks-one ran past JUDGE_WAIT_S, 1 s, and decided nothing";
    assert_eq!(notes, [(1, "early".to_owned()), (2, late.to_owned())]);
    assert_eq!(bench.file("receipts/ks-one.json"), "<absent>");
    assert!(
        crate::chaos_harness::tests::absent(&bench.file("stand/pid")),
        "the judge is killed and reaped"
    );
}

#[test]
fn a_judge_gets_the_given_variables_alone_and_a_receipt_past_its_bound_is_not_kept() {
    let bench = Bench::new();
    let most = usize::try_from(RECEIPT_BYTES).expect("the bound");
    fs::write(bench.at("stand/receipt.ks-one"), " ".repeat(most + 1)).expect("the receipt");
    let seen = r#"echo "${HOME-unset}|${STAND:+given}|$(/usr/bin/readlink /proc/$$/fd/0)" > "$STAND/seen""#;
    fs::write(bench.at("stand/act"), seen).expect("the control file");
    let (code, notes) = bench.judge(JUDGE_WAIT);
    assert_eq!(code, None);
    assert_eq!(bench.file("stand/seen"), "unset|given|/dev/null\n");
    let unkept = notes.last().expect("the harness's note");
    assert!(
        unkept
            .1
            .starts_with("run_scenario: the receipt of ks-one was not kept: ")
            && unkept.1.contains("16777216"),
        "{unkept:?}"
    );
    assert_eq!(bench.file("receipts/ks-one.json"), "<absent>");
}

#[test]
fn judge_all_binds_each_row_to_the_evidence_its_command_its_judge_and_the_rows_digests() {
    let bench = Bench::new();
    fs::write(bench.at("evidence/run.json"), b"{}\n").expect("the evidence");
    let row = |id: &str, tool: &str, row: &str| Judged {
        id: id.to_owned(),
        row: object(row),
        tool: tool.to_owned(),
    };
    let rows = [
        row(
            "ks-upload",
            "chaos-judge-validity",
            r#"{"id": "ks-upload", "control": {"expect": "a run broke"}}"#,
        ),
        row(
            "ks-one",
            "chaos-judge-invariant",
            r#"{"id": "ks-one", "control": {"expect": "the rule text"}}"#,
        ),
    ];
    let digest = |row: &Judged| crate::chaos_judges::core::row_digest(&row.row);
    let receipt = |row: &Judged, judge: &str, digest_of: &str, outcome: &str| {
        let scenario = format!(r#""ks-upload": "{}""#, digest(&rows[0]));
        let own = format!(r#""{}": "{digest_of}", "#, row.id);
        let own = if row.id == "ks-upload" { "" } else { &own };
        format!(
            r#"{{"key": {{"row": "{id}", "scenario": "ks-upload", "mode": "live", "defect": "",
 "command": ["{tool}", "{id}"], "evidence": {{"run.json": "{evidence}"}}, "system_build": "bb",
 "harness": {{"chaos-run-scenario": "cc"}}, "judge": {{"{tool}": "{judge}"}},
 "rows": {{{own}{scenario}}}, "outcome": "{outcome}",
 "detail": "a run broke the rule text"}},
 "run": {{"run_id": "run-1", "started": "2026-12-08T10:00:00Z", "judged": "2026-12-08T10:00:09Z"}}}}"#,
            id = row.id,
            tool = row.tool,
            evidence = hexdigest(b"{}\n"),
        )
    };
    let table = [
        Judge {
            tool: "chaos-judge-validity",
            digest: "vv",
        },
        Judge {
            tool: "chaos-judge-invariant",
            digest: "ii",
        },
    ];
    let mut binding = expected();
    for name in ["row", "command", "evidence", "judge", "rows"] {
        binding.remove(name);
    }
    let unread = std::cell::Cell::new(false);
    let judged = |receipts: [String; 2], exit: &str| {
        for name in [
            "receipts/ks-upload.json",
            "receipts/ks-one.json",
            "scratch/judge-ks-upload.out",
            "scratch/judge-ks-upload.err",
            "scratch/judge-ks-one.out",
            "scratch/judge-ks-one.err",
        ] {
            let _ = fs::remove_file(bench.at(name));
        }
        fs::write(bench.at("stand/receipt.ks-upload"), &receipts[0]).expect("the receipt");
        fs::write(bench.at("stand/receipt.ks-one"), &receipts[1]).expect("the receipt");
        fs::write(bench.at("stand/exit"), exit).expect("the exit");
        fs::remove_dir(bench.at("staging"))
            .expect("the staging directory is the harness's to make");
        let (top, evidence) = (bench.at("top"), bench.at("evidence"));
        let (staging, receipts, scratch) = (
            bench.at("staging"),
            bench.at("receipts"),
            bench.at("scratch"),
        );
        fn unreadable(_: &Path, judge: &Judge<'_>) -> Result<String, Text> {
            match judge.tool {
                "chaos-judge-invariant" => Err(Text::from("src/chaos_judges/x.rs: a link")),
                _ => Ok(judge.digest.to_owned()),
            }
        }
        let sources = match unread.get() {
            true => unreadable,
            false => crate::chaos_harness::tests::built,
        };
        let judges = Judges {
            top: &top,
            program: &bench.program,
            table: &table,
            sources,
            environ: &bench.environ,
            wait: JUDGE_WAIT,
        };
        let places = Places {
            evidence: &evidence,
            staging: &staging,
            receipts: &receipts,
            scratch: &scratch,
        };
        let (codes, said) = judges
            .judge_all(&rows, &binding, &places)
            .expect("the judges run");
        assert!(!staging.exists(), "the staging directory is removed");
        fs::create_dir(&staging).expect("the directory");
        if unread.get() {
            let line =
                "run_scenario: cannot read the judge of ks-one: src/chaos_judges/x.rs: a link";
            assert_eq!(said.len(), 3, "the judge that started is relayed");
            assert_eq!((said[2].0, said[2].1.to_string().as_str()), (2, line));
            assert_eq!(bench.file("scratch/judge-ks-one.out"), "<absent>");
        } else {
            assert_eq!(said.len(), 4, "each judge's two streams are relayed");
        }
        codes
    };
    let codes = |upload: Option<u8>, one: Option<u8>| {
        let (upload, one) = (upload.map(coded), one.map(coded));
        vec![("ks-upload".to_owned(), upload), ("ks-one".to_owned(), one)]
    };
    let good = |outcome: &str| {
        [
            receipt(&rows[0], "vv", &digest(&rows[0]), outcome),
            receipt(&rows[1], "ii", &digest(&rows[1]), outcome),
        ]
    };
    assert_eq!(judged(good("held"), "0"), codes(Some(0), Some(0)));
    let broken = judged(good("broken"), "1");
    assert_eq!(
        broken,
        codes(None, Some(1)),
        "a scenario row carries no rule text"
    );
    let kept = good("held")[0].clone();
    let refused = |case: &str| {
        assert_eq!(bench.file("receipts/ks-one.json"), "<absent>", "{case}");
        assert_eq!(bench.file("receipts/ks-upload.json"), kept, "{case}");
    };
    let stale = [
        good("held")[0].clone(),
        receipt(&rows[1], "ii", "another row", "held"),
    ];
    assert_eq!(judged(stale, "0"), codes(Some(0), None));
    refused("a receipt of another row's digest stays off the receipts");
    let other = [
        good("held")[0].clone(),
        receipt(&rows[1], "another digest", &digest(&rows[1]), "held"),
    ];
    assert_eq!(judged(other, "0"), codes(Some(0), None));
    refused("a receipt of another judge's digest stays off the receipts");
    unread.set(true);
    assert_eq!(judged(good("held"), "0"), codes(Some(0), None));
    refused("a judge whose sources cannot be read starts no judge and keeps no receipt");
}
