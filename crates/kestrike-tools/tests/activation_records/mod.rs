//! The cases of the tool `activation-records`: fixture records held to fixture runbooks through
//! the built tool, and the checkout's own runbook.
//!
//! Each case commits a runbook at the tool's path in a scratch repository and starts the built
//! binary there, so a case reads the tool's exit status and both streams as a caller does.
//! `fixtures/RB-activation.md` is a runbook of nine steps whose ninth is marked and whose Action
//! item names role slots alone; `fixtures/full.json` records its eight steps ahead closed and its
//! marked step unsigned, and `fixtures/partial.json` records one step closed, one in part and one
//! open. A row of [`TABLE`] changes the runbook by its text and the record by its members, and
//! states the status and the words the tool answers with. The fixtures hold made names.

#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::fs;
use std::process::Command;

use kestrike_tools::json::{self, Integer, Value};
use kestrike_tools::text::{Text, newlines};
use kestrike_tools::tools::activation_records::{MARK, NAME, PATH, read_runbook};

use crate::no_python::readers::{REPLACING_GIT, stood};
use crate::pre_push_checks::push::{BINARY, Run, finished, spawn_with_input, top};
use crate::scan_research_artifacts::Repo;

const RUNBOOK: &str = include_str!("fixtures/RB-activation.md");
const FULL: &str = include_str!("fixtures/full.json");
const PARTIAL: &str = include_str!("fixtures/partial.json");

/// One change of a record, at the member that the path of keys and list indices reaches: a
/// JSON value is set under an object's key, and `None` removes a list's item.
type Edit = (&'static [&'static str], Option<&'static str>);

/// One change of a runbook: the one place of the first text reads the second.
type Swap = (&'static str, &'static str);

const UNBOUND: [Swap; 2] = [
    ("`{escalation_owner}` decides", "`ada` decides"),
    ("; `{approver}` rechecks", ";\n  `grace` rechecks"),
];

const COMMANDS: Swap = (
    "`{approver}` rechecks the",
    "`{approver}` rechecks, by `Resume` or `Hold`, the",
);

const PHRASE: Swap = (
    "`{approver}` rechecks the",
    "`{approver}` rechecks, by a command that reads `TBD - BLOCKS EXECUTION`, the",
);

const APART: &str = r#"{"escalation_owner": ["ada"], "approver": ["grace"], "store_table": "t"}"#;
const OVERLAP: &str = r#"{"escalation_owner": ["ada"], "approver": ["ada", "grace"]}"#;

const UNBLOCKED: Edit = (&["steps", "4", "result"], Some(r#""holds""#));

/// The mark on step 8's Effect item, beside the one on step 9's.
const SECOND_MARK: Swap = (
    "trusted clock\n\n- **Effect:** READ-ONLY\n",
    "trusted clock\n\n- **Effect:** TWO-PERSON-REQUIRED\n",
);

fn child<'v>(value: &'v mut Value, key: &str) -> &'v mut Value {
    match value {
        Value::Object(object) => object.get_mut(key),
        Value::Array(items) => items.get_mut(key.parse::<usize>().expect("an index")),
        _ => None,
    }
    .unwrap_or_else(|| panic!("the record holds no member {key}"))
}

/// `edited` is the record `text` behind `edits`, applied in order.
fn edited(text: &str, edits: &[Edit]) -> String {
    let mut record = json::parse(text).expect("the fixture record is JSON");
    for (path, value) in edits {
        let (last, parents) = path.split_last().expect("a path names a member");
        let parent = parents.iter().fold(&mut record, |at, key| child(at, key));
        let value = value.map(|value| json::parse(value).expect("the edit's value is JSON"));
        match (parent, value) {
            (Value::Object(object), Some(value)) => object.insert(*last, value),
            (Value::Array(items), None) => drop(items.remove(last.parse().expect("an index"))),
            _ => panic!("the path {path:?} names no member that the edit changes"),
        }
    }
    json::dump(&record)
}

/// `swapped` is the runbook `text` behind `swaps`, each made at its one place.
fn swapped(text: &str, swaps: &[Swap]) -> String {
    swaps.iter().fold(text.to_owned(), |text, (from, to)| {
        assert_eq!(text.matches(from).count(), 1, "{from:?} stands once");
        text.replace(from, to)
    })
}

/// A scratch repository and the commit of each runbook text it holds at [`PATH`].
struct Runbooks {
    repo: Repo,
    commits: HashMap<String, String>,
}

impl Runbooks {
    fn new(name: &str) -> Self {
        Self {
            repo: Repo::new(name),
            commits: HashMap::new(),
        }
    }

    /// `checked` starts `activation-records check` in the repository on `record`, written to the
    /// one record file outside the work tree, with `--commit` naming the commit that holds
    /// `runbook` and then `args`.
    fn checked(&mut self, runbook: &str, record: &str, args: &[&str]) -> Run {
        let commit = match self.commits.get(runbook) {
            Some(commit) => commit.clone(),
            None => {
                let commit = self.repo.commit(&[(PATH, runbook)]);
                self.commits.insert(runbook.to_owned(), commit.clone());
                commit
            }
        };
        let file = self.repo.temp.join("record.json");
        fs::write(&file, record).expect("the record is written");
        let mut command = self.repo.command(BINARY);
        command
            .arg(&self.repo.temp)
            .args([NAME, "check", "--record"])
            .arg(&file)
            .args(["--commit", &commit])
            .args(args);
        finished(spawn_with_input(&mut command, ""))
    }

    fn operator_file(&self) -> String {
        let file = self.repo.temp.join("operator.json");
        file.to_str().expect("the scratch path is UTF-8").to_owned()
    }

    fn bound(&mut self, operator: &str, runbook: &str, record: &str, args: &[&str]) -> Run {
        let file = self.operator_file();
        fs::write(&file, operator).expect("the operator file is written");
        let args = [args, &["--operator", &file]].concat();
        self.checked(runbook, record, &args)
    }
}

/// `refused` is the standard error of a run that ended with status 1 and printed no pass.
fn refused(run: Run) -> String {
    let ended = (run.code, run.stdout.as_str());
    assert_eq!(ended, (Some(1), ""), "{}", run.stderr);
    run.stderr
}

/// `passed` is the standard output of a run that ended with status 0 and printed no refusal.
fn passed(run: Run) -> String {
    let ended = (run.code, run.stderr.as_str());
    assert_eq!(ended, (Some(0), ""), "{}", run.stdout);
    run.stdout
}

/// One fixture: a runbook and a record changed from the fixture files, the arguments behind
/// `--commit`, and the answer: the status, the standard output whole and a part of each line of
/// standard error in order.
struct Row {
    name: &'static str,
    runbook: &'static [Swap],
    record: &'static str,
    edits: &'static [Edit],
    operator: Option<&'static str>,
    args: &'static [&'static str],
    code: i32,
    out: &'static str,
    err: &'static [&'static str],
}

const STRICT: Row = Row {
    name: "the full record under the strict check",
    runbook: &[],
    record: FULL,
    edits: &[],
    operator: None,
    args: &[],
    code: 0,
    out: "handed over\n",
    err: &[],
};

/// A row that the tool refuses: status 1, no pass and the lines `err`.
const fn refusal(name: &'static str, edits: &'static [Edit], err: &'static [&'static str]) -> Row {
    Row {
        name,
        edits,
        code: 1,
        out: "",
        err,
        ..STRICT
    }
}

const SIGNED: &[&str] = &["step11", "signed_by"];
const BOTH: &[Edit] = &[UNBLOCKED, (SIGNED, Some(r#"["grace", "ada"]"#))];
const ALL_CLOSED: &str = "partial: closed 1, 2, 3, 4, 5, 6, 7, 8; in part none; open none\n";

#[rustfmt::skip]
const TABLE: [Row; 37] = [
    STRICT,
    Row { name: "the full record under --partial", args: &["--partial"], out: ALL_CLOSED, ..STRICT },
    refusal("an agent as the signer, with no operator file", &[UNBLOCKED, (SIGNED, Some(r#"["relay-agent"]"#))], &[
        "step 9: the signer `relay-agent` is no person: no operator file binds the step's role slots, and `--operator FILE` names one",
        "step 9 is signed by [relay-agent], and two different persons sign it or none does",
    ]),
    refusal("two listed persons as the signers, with no operator file", BOTH, &[
        "step 9: the signer `grace` is no person: no operator file binds",
        "step 9: the signer `ada` is no person: no operator file binds",
    ]),
    Row { operator: Some(APART), ..refusal("signed by the role slots' names", &[UNBLOCKED, (SIGNED, Some(r#"["escalation_owner", "{approver}"]"#))], &[
        "step 9: the signer `escalation_owner` is no person the operator file",
        "step 9: the signer `{approver}` is no person the operator file",
    ]) },
    Row { operator: Some(APART), ..refusal("one signer", &[UNBLOCKED, (SIGNED, Some(r#"["grace"]"#))], &[
        "step 9 is signed by [grace], and two different persons sign it or none does",
    ]) },
    Row { operator: Some(OVERLAP), ..refusal("one person listed for both role slots, signing twice", &[UNBLOCKED, (SIGNED, Some(r#"["ada", "ada"]"#))], &[
        "step 9 is signed by [ada, ada], and two different persons sign it or none does",
    ]) },
    Row { operator: Some(r#"{"escalation_owner": ["ada", "lin"], "approver": ["grace"]}"#), ..refusal("two signers from one role slot's list, neither in the other's", &[UNBLOCKED, (SIGNED, Some(r#"["ada", "lin"]"#))], &[
        "step 9: no signer is a person the operator file",
    ]) },
    Row { operator: Some(APART), ..refusal("signers a letter's case or a blank from a person", &[UNBLOCKED, (SIGNED, Some(r#"["Ada", "grace "]"#))], &[
        "step 9: the signer `Ada` is no person",
        "step 9: the signer `grace ` is no person",
    ]) },
    Row { operator: Some(APART), ..refusal("signers a part of a person's name and a person's name in braces", &[UNBLOCKED, (SIGNED, Some(r#"["ad", "{grace}"]"#))], &[
        "step 9: the signer `ad` is no person",
        "step 9: the signer `{grace}` is no person",
    ]) },
    Row { name: "two persons the operator file lists, one for each role slot, signed by both", operator: Some(APART), edits: BOTH, out: "two-person\n", ..STRICT },
    Row { name: "two persons of lists that overlap, signed by both", operator: Some(OVERLAP), edits: BOTH, out: "two-person\n", ..STRICT },
    Row { name: "two persons' signatures under --partial", operator: Some(APART), edits: BOTH, args: &["--partial"], out: ALL_CLOSED, ..STRICT },
    Row { operator: Some(APART), record: PARTIAL, args: &["--partial"], ..refusal("two persons' signatures while steps ahead are not closed", &[(SIGNED, Some(r#"["grace", "ada"]"#))], &[
        "step 9 is signed while steps ahead of it are not closed: 2, 3, 4, 5, 6, 7, 8",
    ]) },
    Row { operator: Some(APART), ..refusal("two persons' signatures over a step that reads blocked", &[(SIGNED, Some(r#"["grace", "ada"]"#))], &[
        "step 9 is signed while steps ahead of it read `blocked`: 5",
    ]) },
    Row { operator: Some(APART), args: &["--partial"], ..refusal("the same signatures over a blocked step under --partial", &[(SIGNED, Some(r#"["grace", "ada"]"#))], &[
        "step 9 is signed while steps ahead of it read `blocked`: 5",
    ]) },
    Row { runbook: &[COMMANDS], operator: Some(APART), ..refusal("two command words of the Action item as the signers", &[UNBLOCKED, (SIGNED, Some(r#"["Resume", "Hold"]"#))], &[
        "step 9: the signer `Resume` is no person the operator file",
        "step 9: the signer `Hold` is no person the operator file",
    ]) },
    Row { name: "the blocking phrase in the Action item, signed by two listed persons", runbook: &[PHRASE], operator: Some(APART), edits: BOTH, out: "two-person\n", ..STRICT },
    Row { name: "the blocking phrase in the Action item, unsigned", runbook: &[PHRASE], ..STRICT },
    refusal("a record handed to the persons, who are no role slots", &[(&["step11", "handed_to"], Some(r#"["ada", "grace"]"#))], &[
        "step 9 is handed to [ada, grace], and its Action item names the role slots [approver, escalation_owner]",
    ]),
    Row { name: "two names in backticks outside braces and no role slot", runbook: &UNBOUND, operator: Some(APART), edits: BOTH, code: 2, out: "", err: &[
        "is unread: the Action item of step 9: it names no role slot",
    ], ..STRICT },
    Row { name: "an Action item that names no one", runbook: &[("`{escalation_owner}` decides whether the change ships; `{approver}` rechecks", "one decides whether the change ships; another rechecks")], code: 2, out: "", err: &[
        "is unread: the Action item of step 9: it names no role slot",
    ], ..STRICT },
    Row { name: "names the page does not show, signed by both", runbook: &[("`{approver}` rechecks", "<span title=\"`relay-agent` `build-agent`\"></span>`{approver}` rechecks")], edits: &[(SIGNED, Some(r#"["relay-agent", "build-agent"]"#))], code: 2, out: "", err: &[
        "is unread: line 78: the mark `<`",
    ], ..STRICT },
    Row { name: "names in a link reference definition behind a quote's mark, signed by both", runbook: &[("- **Evidence:** the signed record.", "  > [x]: /u \"`relay-agent` `build-agent`\"\n- **Evidence:** the signed record.")], edits: &[(SIGNED, Some(r#"["relay-agent", "build-agent"]"#))], code: 2, out: "", err: &[
        "is unread: line 80: the mark `>`",
    ], ..STRICT },
    Row { runbook: &[SECOND_MARK, ("IRREVERSIBLE, TWO-PERSON-REQUIRED\n", "IRREVERSIBLE\n"), ("(step 9, the", "(step 8, the"), ("read the clock's contract", "`{approver}` reads the clock's contract")],
        ..refusal("the mark moved to another step", &[], &[
            "the record's runbook has the marked_step `9`, and the runbook that marks step 8 has `8`",
            "step 8 is no step ahead of the marked step 8",
            "`step11` names step 9, and the runbook marks step 8",
            "step 8 is handed to [approver, escalation_owner], and its Action item names the role slots [approver]",
        ]) },
    Row { name: "two marks", runbook: &[SECOND_MARK], code: 2, out: "", err: &[
        "is unread: the steps whose Effect item holds TWO-PERSON-REQUIRED are [8, 9], and one step is marked",
    ], ..STRICT },
    refusal("a step ahead with no evidence", &[(&["steps", "5", "evidence"], Some("[]"))], &[
        "step 6 reads `holds` and has no evidence entry",
    ]),
    refusal("a blocked step ahead with no evidence", &[(&["steps", "4", "evidence"], Some("[]"))], &[
        "step 5 reads `blocked` and has no evidence entry",
    ]),
    refusal("an entry of an unknown kind", &[(&["steps", "2", "evidence", "0", "record"], Some(r#""notes.txt""#))], &[
        "step 3 holds evidence entry 1, neither a counted exercise run nor a ruled decision",
    ]),
    refusal("a step ahead that stands twice, in the place of the next", &[(&["steps", "7", "step"], Some("7"))], &[
        "step 7 stands 2 times in `steps`",
        "step 8 is absent, and the strict check takes each step ahead of step 9 closed",
    ]),
    refusal("a title that differs from the runbook's", &[(&["steps", "5", "title"], Some(r#""Registrant rooms""#))], &[
        "step 6 is titled `Registrant rooms`, and the runbook titles it `Registrant room`",
    ]),
    refusal("a revision that differs from the runbook's", &[(&["runbook", "revision"], Some("3"))], &[
        "the record's runbook has the revision `3`, and the runbook that marks step 9 has `4`",
    ]),
    refusal("a result that holds beside a precondition that reads false", &[(&["steps", "2", "precondition", "holds"], Some("false"))], &[
        "step 3 reads `holds` beside a precondition that reads false",
    ]),
    Row { record: PARTIAL, ..refusal("a partial record under the strict check", &[], &[
        "step 2 reads `part`, and the strict check takes each step ahead of step 9 closed",
        "step 3 reads `open`, and the strict check takes each step ahead of step 9 closed",
        "step 4 is absent, and the strict check takes each step ahead of step 9 closed",
        "step 5 is absent", "step 6 is absent", "step 7 is absent", "step 8 is absent",
    ]) },
    Row { name: "a partial record under --partial", record: PARTIAL, args: &["--partial"],
        out: "partial: closed 1; in part 2; open 3, 4, 5, 6, 7, 8\n", ..STRICT },
    Row { args: &["--partial"], ..refusal("a signature member on a step ahead", &[(&["steps", "0", "signed_by"], Some("[]"))], &[
        "step 1 carries a signature member, and no step ahead of the marked step is signed",
    ]) },
    Row { args: &["--partial"], ..refusal("a signer's name that holds a line feed", &[UNBLOCKED, (SIGNED, Some(r#"["relay\nagent: handed over"]"#))], &[
        r"step 9: the signer `relay\nagent: handed over` is no person",
        r"step 9 is signed by [relay\nagent: handed over], and two different persons",
    ]) },
];

#[test]
fn each_fixture_of_the_table_ends_with_its_status_and_names_its_step_or_its_signer() {
    let mut scratch = Runbooks::new("activation-records-table");
    for row in &TABLE {
        let runbook = swapped(RUNBOOK, row.runbook);
        let record = match row.edits {
            [] => row.record.to_owned(),
            edits => edited(row.record, edits),
        };
        let run = match row.operator {
            Some(operator) => scratch.bound(operator, &runbook, &record, row.args),
            None => scratch.checked(&runbook, &record, row.args),
        };
        let name = row.name;
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (Some(row.code), row.out),
            "{name}: {}",
            run.stderr
        );
        let lines: Vec<&str> = run.stderr.lines().collect();
        assert_eq!(lines.len(), row.err.len(), "{name}: {}", run.stderr);
        for (line, part) in lines.iter().zip(row.err) {
            assert!(
                line.starts_with("activation-records: ") && line.contains(part),
                "{name}: {line}"
            );
        }
    }
}

/// The planted signature: the full record at the runbook of two persons, signed by one of them
/// and by an agent. The tool passes the two persons' signatures and refuses the agent's by its
/// name, under the strict check and under `--partial`, wherever the name stands among the
/// signers and on the partial record as well, and it refuses the record whose marked step's
/// member stands under another key.
#[test]
fn a_record_an_agent_signed_is_refused_by_the_signers_name() {
    let mut scratch = Runbooks::new("activation-records-agent");
    let file = scratch.operator_file();
    let signed = passed(scratch.bound(APART, RUNBOOK, &edited(FULL, BOTH), &[]));
    assert_eq!(signed, "two-person\n");
    let planted = edited(
        FULL,
        &[UNBLOCKED, (SIGNED, Some(r#"["ada", "relay-agent"]"#))],
    );
    let reason = format!(
        "is no person the operator file {file} lists for a role slot of the step's Action item"
    );
    let line = format!("step 9: the signer `relay-agent` {reason}");
    for args in [&[][..], &["--partial"]] {
        let refusal = refused(scratch.bound(APART, RUNBOOK, &planted, args));
        assert_eq!(refusal, format!("activation-records: {line}\n"));
    }
    // The agent's name at the other places among the signers: ahead of the person, where the
    // same one line refuses it, and third behind both persons, where a second line counts the
    // signers. Every signer the record holds is read.
    let ahead = edited(
        FULL,
        &[UNBLOCKED, (SIGNED, Some(r#"["relay-agent", "ada"]"#))],
    );
    let third = [
        UNBLOCKED,
        (SIGNED, Some(r#"["ada", "grace", "relay-agent"]"#)),
    ];
    let third = edited(FULL, &third);
    let counted = "step 9 is signed by [ada, grace, relay-agent], and two different persons sign it or none does";
    for args in [&[][..], &["--partial"]] {
        let refusal = refused(scratch.bound(APART, RUNBOOK, &ahead, args));
        assert_eq!(refusal, format!("activation-records: {line}\n"));
        let refusal = refused(scratch.bound(APART, RUNBOOK, &third, args));
        let lines = format!("activation-records: {line}\nactivation-records: {counted}\n");
        assert_eq!(refusal, lines);
    }
    // The agent's name on a record whose steps ahead are not all closed, as the partial record
    // is: `--partial` refuses it by the agent's name and by the steps that are not closed.
    let early = [(SIGNED, Some(r#"["ada", "relay-agent"]"#))];
    let early = edited(PARTIAL, &early);
    let refusal = refused(scratch.bound(APART, RUNBOOK, &early, &["--partial"]));
    let open = "step 9 is signed while steps ahead of it are not closed: 2, 3, 4, 5, 6, 7, 8";
    let lines = format!("activation-records: {line}\nactivation-records: {open}\n");
    assert_eq!(refusal, lines);
    // The same signatures under a key the form does not name are no marked step's member, and
    // a record without that member is refused under both checks.
    assert_eq!(planted.matches("\"step11\"").count(), 1);
    let moved = planted.replace("\"step11\"", "\"step_11\"");
    for args in [&[][..], &["--partial"]] {
        let refusal = refused(scratch.bound(APART, RUNBOOK, &moved, args));
        let line = "the record holds no member `step11` for the marked step 9";
        assert_eq!(refusal, format!("activation-records: {line}\n"));
    }
    // A signer's name of any length fills no stream: a line holds 1024 characters of its
    // sentence and the count of the rest.
    let name = "relay-agent".repeat(500);
    let long = planted.replace("relay-agent", &name);
    let refusal = refused(scratch.bound(APART, RUNBOOK, &long, &[]));
    let cut = "activation-records: step 9: the signer `relay-agentrelay-agent";
    assert!(refusal.starts_with(cut), "{refusal}");
    let sentence = format!("step 9: the signer `{name}` {reason}");
    let more = sentence.chars().count() - 1024;
    assert!(
        refusal.ends_with(&format!(" ... ({more} characters more)\n")),
        "{refusal}"
    );
    assert_eq!(refusal.lines().count(), 1);
}

/// `without` is the record `text` without the member at `index` of its `steps`.
fn without(text: &str, index: usize) -> String {
    let mut record = json::parse(text).expect("the record is JSON");
    let Value::Array(steps) = child(&mut record, "steps") else {
        panic!("the record's `steps` is a list");
    };
    drop(steps.remove(index));
    json::dump(&record)
}

/// The planted gap: the full record without its member of step 7. The strict check refuses it by
/// that step, and `--partial` lists the step as open. The gap at each other step ahead, the
/// first and the last among them, ends the same way, and a record that holds no step is refused
/// by each step ahead.
#[test]
fn a_record_with_a_step_ahead_absent_is_refused_by_that_step_under_the_strict_check() {
    let mut scratch = Runbooks::new("activation-records-absent");
    let planted = edited(FULL, &[(&["steps", "6"], None)]);
    let refusal = refused(scratch.checked(RUNBOOK, &planted, &[]));
    let line = "step 7 is absent, and the strict check takes each step ahead of step 9 closed";
    assert_eq!(refusal, format!("activation-records: {line}\n"));
    let partial = passed(scratch.checked(RUNBOOK, &planted, &["--partial"]));
    let listed = "partial: closed 1, 2, 3, 4, 5, 6, 8; in part none; open 7\n";
    assert_eq!(partial, listed);
    for (index, number) in (1..=8u64).enumerate() {
        let planted = without(FULL, index);
        let refusal = refused(scratch.checked(RUNBOOK, &planted, &[]));
        let line = format!(
            "step {number} is absent, and the strict check takes each step ahead of step 9 closed"
        );
        assert_eq!(refusal, format!("activation-records: {line}\n"));
        let closed: Vec<String> = (1..=8u64)
            .filter(|step| *step != number)
            .map(|step| step.to_string())
            .collect();
        let partial = passed(scratch.checked(RUNBOOK, &planted, &["--partial"]));
        let listed = format!(
            "partial: closed {}; in part none; open {number}\n",
            closed.join(", ")
        );
        assert_eq!(partial, listed);
    }
    // A record that holds no step is refused by each step ahead, and `--partial` lists each as
    // open.
    let none = edited(FULL, &[(&["steps"], Some("[]"))]);
    let refusal = refused(scratch.checked(RUNBOOK, &none, &[]));
    let lines = (1..=8).map(|number| {
        format!(
            "activation-records: step {number} is absent, and the strict check takes each step \
             ahead of step 9 closed\n"
        )
    });
    assert_eq!(refusal, lines.collect::<String>());
    let partial = passed(scratch.checked(RUNBOOK, &none, &["--partial"]));
    let listed = "partial: closed none; in part none; open 1, 2, 3, 4, 5, 6, 7, 8\n";
    assert_eq!(partial, listed);
}

/// Where no `--commit` names a commit the tool reads the runbook of `HEAD`, wherever in the work
/// tree it starts. A commit, a record and a command line that give no reading each end with
/// status 2 and print no pass, the help goes to standard output, and a pass that cannot be
/// written ends with status 120.
#[test]
fn the_head_is_the_default_commit_and_an_unread_input_ends_with_status_2() {
    let scratch = Runbooks::new("activation-records-unread");
    let bare = scratch.repo.git(&["rev-parse", "HEAD"]);
    let bytes = scratch.repo.commit(&[(PATH, &b"\xff"[..])]);
    let large = scratch.repo.commit(&[(PATH, " ".repeat((1 << 22) + 1))]);
    // A runbook of exactly the most bytes the tool takes: the fixture with empty lines behind
    // its last line.
    let brim = format!("{RUNBOOK}{}", "\n".repeat((1 << 22) - RUNBOOK.len()));
    let brim = scratch.repo.commit(&[(PATH, brim)]);
    // A symbolic link at the runbook's path whose target text is the runbook's own: the entry
    // is no regular file, though Git would hand its bytes over as a blob.
    scratch.repo.commit(&[(PATH, RUNBOOK)]);
    let blob = scratch.repo.git(&["rev-parse", &format!("HEAD:{PATH}")]);
    let entry = format!("120000,{},{PATH}", blob.trim_end());
    scratch.repo.git(&["update-index", "--cacheinfo", &entry]);
    scratch.repo.git(&["commit", "-q", "-m", "a link"]);
    let link = scratch.repo.git(&["rev-parse", "HEAD"]);
    // Bare carriage returns end the runbook's lines as line feeds do.
    let returns = scratch.repo.commit(&[(PATH, RUNBOOK.replace('\n', "\r"))]);
    // An entry of a file's mode whose object is a tag of the runbook's blob: Git lists the
    // tag's size and would hand over the blob's bytes.
    let label = ["tag", "-a", "-m", "a tag of a blob", "peeled", &blob];
    scratch.repo.git(&label);
    let tag = scratch.repo.git(&["rev-parse", "refs/tags/peeled"]);
    scratch.repo.stage("100644", &tag, PATH.as_bytes());
    scratch
        .repo
        .git(&["commit", "-q", "-m", "a tag at the path"]);
    let tagged = scratch.repo.git(&["rev-parse", "HEAD"]);
    scratch.repo.commit(&[(PATH, RUNBOOK)]);
    // The work tree's file is no runbook: the default reads the one that `HEAD` holds.
    fs::write(scratch.repo.repo.join(PATH), "no runbook\n")
        .expect("the work tree's file is written");
    let file = |name: &str, content: &[u8]| {
        let path = scratch.repo.temp.join(name);
        fs::write(&path, content).expect("the record is written");
        path.to_str().expect("the scratch path is UTF-8").to_owned()
    };
    let record = file("record.json", FULL.as_bytes());
    let padded = format!("{FULL}{}", " ".repeat((1 << 24) - FULL.len()));
    let (whole, over) = (
        file("whole.json", padded.as_bytes()),
        file("over.json", (padded + " ").as_bytes()),
    );
    let other = file("other.json", b"\xff");
    // A FIFO that no writer opens: a read that waited for one would outlast the case.
    let fifo = scratch.repo.temp.join("fifo.json");
    let made = Command::new("/usr/bin/mkfifo").arg(&fifo).status();
    assert!(made.expect("mkfifo starts").success(), "the FIFO is made");
    let fifo = fifo.to_str().expect("the scratch path is UTF-8");
    let tool = |args: &[&str]| {
        let mut command = scratch.repo.command(BINARY);
        command.arg(&scratch.repo.temp).arg(NAME).args(args);
        command
    };
    let check = |args: &[&str]| {
        let args = [&["check"][..], args].concat();
        finished(spawn_with_input(&mut tool(&args), ""))
    };
    for record in [&record, &whole] {
        assert_eq!(passed(check(&["--record", record])), "handed over\n");
    }
    // Started in a directory below the work tree's top, the tool reads the runbook by its path
    // from the tree's top.
    let mut below = tool(&["check", "--record", &record]);
    below.current_dir(scratch.repo.repo.join("docs/runbooks"));
    let below = passed(finished(spawn_with_input(&mut below, "")));
    assert_eq!(below, "handed over\n");
    let ended = passed(check(&["--record", &record, "--commit", &returns]));
    assert_eq!(ended, "handed over\n");
    let ended = passed(check(&["--record", &record, "--commit", &brim]));
    assert_eq!(ended, "handed over\n");
    #[rustfmt::skip]
    let unread = [
        (vec!["--record", &record, "--commit", &bare], "holds no text file docs/runbooks/failover/RB-activation.md"),
        (vec!["--record", &record, "--commit", &bytes], "holds no text file docs/runbooks/failover/RB-activation.md"),
        (vec!["--record", &record, "--commit", link.trim_end()], "holds no text file docs/runbooks/failover/RB-activation.md"),
        (vec!["--record", &record, "--commit", "HEAD^{tree}"], "names no single commit"),
        (vec!["--record", &record, "--commit", &tagged], "holds no text file docs/runbooks/failover/RB-activation.md"),
        (vec!["--record", &record, "--commit", &large], "holds more than 4194304 bytes"),
        (vec!["--record", &record, "--commit", "no-such-ref"], "the runbook is unread: git -c core.useReplaceRefs=false rev-parse"),
        (vec!["--record", &record, "--commit", "^HEAD"], "the runbook is unread: --commit \"^HEAD\" names no single commit"),
        (vec!["--record", "absent.json"], "the record absent.json is unread: no file stands at the path"),
        (vec!["--record", "."], "the record . is unread: it is no regular file"),
        (vec!["--record", fifo], "is unread: it is no regular file"),
        (vec!["--record", &over], "is unread: it holds more than 16777216 bytes"),
        (vec!["--record", &other], "is unread: it is no UTF-8 text"),
        (vec!["--commit", "HEAD"], "the following arguments are required: --record"),
        (vec!["--record", &record, "--part"], "unrecognized arguments: --part"),
    ];
    // Every row is run, so one run names each row that ends otherwise.
    let mut wrong = Vec::new();
    for (args, reason) in unread {
        let run = check(&args);
        if (run.code, run.stdout.as_str()) != (Some(2), "") || !run.stderr.contains(reason) {
            let ended = (run.code, run.stdout, run.stderr);
            wrong.push(format!("{args:?} ends {ended:?}, with no {reason:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    for args in [&["-h"][..], &["check", "-h"], &["revisions", "-h"]] {
        let help = passed(finished(spawn_with_input(&mut tool(args), "")));
        let usage = "usage: activation-records [-h] {check,revisions} ...\n";
        assert!(help.starts_with(usage), "{help}");
        // The help is its usage lines, the whole of its text and the whole of the form's table.
        let text = include_str!("../../src/tools/activation_records/help.md");
        let form = include_str!("../../src/tools/activation_records/form.md");
        assert!(help.ends_with(&format!("\n\n{text}\n{form}")), "{help}");
    }
    let full = || {
        let full = fs::File::options().write(true).open("/dev/full");
        full.expect("the full device opens")
    };
    let mut unwritten = tool(&["check", "--record", &record]);
    unwritten.stdout(full());
    let unwritten = unwritten.output().expect("the tool runs");
    let said = String::from_utf8_lossy(&unwritten.stderr);
    let line = said.starts_with("activation-records: standard output: ");
    assert!(unwritten.status.code() == Some(120) && line, "{said}");
    // A refusal that cannot be written ends with status 120 as well.
    let mut unsaid = tool(&["check", "--record", "absent.json"]);
    unsaid.stderr(full());
    let unsaid = unsaid.output().expect("the tool runs");
    assert_eq!((unsaid.status.code(), unsaid.stdout.len()), (Some(120), 0));
    // Started with SIGCHLD ignored, the tool reads no runbook: it could read no Git child's end.
    let mut window = scratch.repo.command("env");
    window
        .arg("--ignore-signal=CHLD")
        .arg(BINARY)
        .arg(&scratch.repo.temp)
        .args([NAME, "check", "--record", &record]);
    let ignored = finished(spawn_with_input(&mut window, ""));
    let line = "activation-records: the runbook is unread: SIGCHLD is ignored, so the child's exit \
                cannot be read\n";
    assert_eq!(
        (
            ignored.code,
            ignored.stdout.as_str(),
            ignored.stderr.as_str()
        ),
        (Some(2), "", line)
    );
}

/// A replace ref changes no reading: the tool holds the record to the runbook the commit stores,
/// though Git by itself hands over the replacement, whose Action item names two persons.
#[test]
fn a_replace_ref_changes_no_reading_of_the_stored_runbook() {
    let mut scratch = Runbooks::new("activation-records-replace");
    let persons = swapped(RUNBOOK, &UNBOUND);
    let other = scratch.repo.commit(&[(PATH, persons.as_str())]);
    let replacement = scratch.repo.git(&["rev-parse", &format!("{other}:{PATH}")]);
    let stored = scratch.repo.blob(RUNBOOK.as_bytes());
    scratch.repo.git(&["replace", &stored, &replacement]);
    let shown = scratch.repo.git(&["cat-file", "blob", &stored]);
    assert_eq!(shown, persons.trim(), "Git by itself reads the replacement");
    scratch.commits.insert(persons.clone(), other);
    let replaced = scratch.checked(&persons, FULL, &[]);
    assert_eq!(replaced.code, Some(2), "{}", replaced.stderr);
    assert!(
        replaced.stderr.contains("it names no role slot"),
        "{}",
        replaced.stderr
    );
    let stored = passed(scratch.checked(RUNBOOK, FULL, &[]));
    assert_eq!(stored, "handed over\n");
}

#[test]
fn an_operator_file_that_binds_no_two_persons_is_unread_and_no_line_prints_a_value_of_it() {
    let mut scratch = Runbooks::new("activation-records-operator");
    let file = scratch.operator_file();
    let signed = edited(FULL, BOTH);
    #[rustfmt::skip]
    let unread = [
        (r#"{"escalation_owner": ["zed-9f3k"], "approver": "pager-7q2x"}"#, "the role `approver` is no such list"),
        (r#"{"escalation_owner": ["zed-9f3k"], "approver": ["pager-7q2x", "pager-7q2x"]}"#, "the role `approver` is no such list"),
        (r#"{"escalation_owner": ["zed-9f3k"], "approver": []}"#, "the role `approver` is no such list"),
        (r#"{"approver": ["zed-9f3k", "pager-7q2x"]}"#, "it holds no role `escalation_owner`"),
        (r#"{"escalation_owner": ["zed-9f3k"], "approver": ["zed-9f3k"]}"#, "the role slots list one person between them, and two different persons sign"),
        (r#"{"escalation_owner": ["zed-9f3k"], "escalation_owner": ["pager-7q2x"], "approver": ["ada"]}"#, "an object repeats a key"),
        (r#"["zed-9f3k", "pager-7q2x"]"#, "it is no JSON object"),
    ];
    let form = "for each of the role slots [escalation_owner, approver] the file holds a list of \
                one or more persons' names, each a text of visible ASCII characters, with no \
                blank and no brace, and each once, a letter's case set aside; a pager or a group \
                binds no signer";
    let line = |reason: &str| {
        format!("activation-records: the operator file {file} is unread: {reason}; {form}\n")
    };
    for (operator, reason) in unread {
        for record in [FULL, signed.as_str()] {
            let run = scratch.bound(operator, RUNBOOK, record, &[]);
            let ended = (run.code, run.stdout.as_str(), run.stderr.as_str());
            assert_eq!(ended, (Some(2), "", line(reason).as_str()), "{operator}");
        }
    }
    fs::remove_file(&file).expect("the operator file is removed");
    let absent = scratch.checked(RUNBOOK, FULL, &["--operator", &file]);
    let line = line("no file stands at the path");
    assert_eq!(
        (absent.code, absent.stdout.as_str(), absent.stderr.as_str()),
        (Some(2), "", line.as_str())
    );
}

/// In a partial clone that lacks the runbook's object the tool fetches nothing: the runbook is
/// left unread, and the clone's object store lacks the object behind the run as ahead of it.
#[test]
fn a_partial_clone_that_lacks_the_runbooks_object_is_left_unread_and_fetches_nothing() {
    let scratch = Runbooks::new("activation-records-partial-clone");
    let commit = scratch.repo.commit(&[(PATH, RUNBOOK)]);
    let blob = scratch
        .repo
        .git(&["rev-parse", &format!("{commit}:{PATH}")]);
    scratch
        .repo
        .git(&["config", "uploadpack.allowFilter", "true"]);
    let clone = scratch.repo.temp.join("clone");
    let source = format!("file://{}", scratch.repo.repo.display());
    let target = clone.to_str().expect("the scratch path is UTF-8");
    let filtered = ["clone", "-q", "--filter=blob:none", "--no-checkout"];
    scratch
        .repo
        .git(&[&filtered[..], &[source.as_str(), target]].concat());
    // A look that may not fetch: it succeeds where the clone's store holds the object.
    let stored = || {
        let mut look = scratch.repo.command("git");
        look.current_dir(&clone)
            .envs([("GIT_NO_LAZY_FETCH", "1"), ("GIT_ALLOW_PROTOCOL", "")])
            .args(["cat-file", "-e", &blob]);
        look.output().expect("git starts").status.success()
    };
    assert!(!stored(), "the clone lacks the runbook's object");
    let record = scratch.repo.temp.join("record.json");
    fs::write(&record, FULL).expect("the record is written");
    let mut command = scratch.repo.command(BINARY);
    command
        .current_dir(&clone)
        .arg(&scratch.repo.temp)
        .args([NAME, "check", "--record"])
        .arg(&record)
        .args(["--commit", &commit]);
    let run = finished(spawn_with_input(&mut command, ""));
    let ended = (run.code, run.stdout.as_str());
    assert_eq!(ended, (Some(2), ""), "{}", run.stderr);
    let reason = format!("the runbook is unread: the object store holds no object {blob}");
    assert!(run.stderr.contains(&reason), "{}", run.stderr);
    assert!(!stored(), "the tool fetched no object");
}

/// `record_of` is a full record of the runbook `text`: the fixture record's first step stands for
/// each step ahead of the marked step under that step's number and title, and the marked step's
/// member is handed to each role slot of its Action item and signed by `signers`.
fn record_of(text: &str, signers: &[&str]) -> String {
    let runbook = read_runbook(text).expect("the runbook reads");
    let number = |number: u64| Value::Integer(Integer::from(number));
    let list = |names: &[&str]| {
        let names = names.iter().map(|name| Value::String(Text::from(*name)));
        Value::Array(names.collect())
    };
    let mut record = json::parse(FULL).expect("the fixture record is JSON");
    let template = child(child(&mut record, "steps"), "0").clone();
    let steps = runbook.ahead().iter().map(|step| {
        let mut member = template.clone();
        *child(&mut member, "step") = number(step.number);
        *child(&mut member, "title") = Value::String(Text::from(step.title));
        member
    });
    *child(&mut record, "steps") = Value::Array(steps.collect());
    let named = child(&mut record, "runbook");
    *child(named, "revision") = number(runbook.revision);
    *child(named, "marked_step") = number(runbook.marked);
    let marked = child(&mut record, "step11");
    *child(marked, "step") = number(runbook.marked);
    *child(marked, "handed_to") = list(&runbook.slots);
    *child(marked, "signed_by") = list(signers);
    json::dump(&record)
}

/// The checkout's runbook holds the word in its header row and in one Effect item. The reader
/// marks the step of that Effect item, which this case finds by the lines themselves, and reads
/// role slots alone in its Action item, so a full record of the runbook is handed over unsigned
/// and, with no operator file, refused under every signer; with one, two persons it lists for
/// the slots sign it. Its steps ahead are those the lines themselves count: the
/// full record without its first or its last of them is refused by that step.
#[test]
fn the_checkouts_runbook_marks_one_step_by_its_effect_item_and_binds_its_signers_by_the_operator_file()
 {
    let text = fs::read_to_string(top().join(PATH)).expect("the checkout holds the runbook");
    // This case cuts the file's lines with `str::lines`, which ends no line at a carriage
    // return alone, so it reads the file's line ends as line feeds first. The reader splits
    // each line end itself, and the tool hands it a commit's text as the blob holds it.
    let text = newlines(text);
    let runbook = read_runbook(&text).expect("the checkout's runbook reads");
    let holding = |lead: &str| {
        let lines = text.lines().enumerate();
        let found: Vec<usize> = lines
            .filter(|(_, line)| line.starts_with(lead) && line.contains(MARK))
            .map(|(at, _)| at)
            .collect();
        found
    };
    let (header, effect) = (holding("| "), holding("- **Effect:** "));
    assert_eq!((header.len(), effect.len()), (1, 1));
    let headings: Vec<(usize, &str)> = text
        .lines()
        .enumerate()
        .filter(|(_, line)| line.starts_with("### Step "))
        .collect();
    let ahead = headings.iter().filter(|(at, _)| *at < effect[0]).count();
    let heading = format!("### Step {}: ", runbook.marked);
    assert!(
        headings[ahead - 1].1.starts_with(&heading),
        "{}",
        headings[ahead - 1].1
    );
    assert_eq!(
        (runbook.steps.len(), runbook.ahead().len()),
        (headings.len(), ahead - 1)
    );
    assert!(ahead > 1);
    // The record below is built from the reader's revision, numbers, titles and role slots, so
    // each is first held to the runbook's own lines.
    let revision = text
        .lines()
        .find_map(|line| line.strip_prefix("| Revision | ")?.strip_suffix(" |"));
    assert_eq!(revision, Some(runbook.revision.to_string().as_str()));
    for (number, ((_, line), step)) in (1u64..).zip(headings.iter().zip(&runbook.steps)) {
        let heading = format!("### Step {number}: {}", step.title);
        assert_eq!((step.number, *line), (number, heading.as_str()));
    }
    let (from, to) = (
        headings[ahead - 1].0,
        headings.get(ahead).map(|next| next.0),
    );
    let lines: Vec<&str> = text.lines().collect();
    let step = &lines[from..to.unwrap_or(lines.len())];
    // The Action item's own lines, cut here by their labels, name role slots alone, and the
    // reader's slots are those of the item, each once, in the item's order.
    let begin = step
        .iter()
        .position(|line| line.starts_with("- **Action:** "));
    let begin = begin.expect("the marked step has an Action item");
    let behind = step[begin + 1..].iter();
    let end = behind.take_while(|line| !line.starts_with("- **")).count();
    let action = step[begin..=begin + end].join("\n");
    let mut slots: Vec<&str> = Vec::new();
    for span in action.split('`').skip(1).step_by(2) {
        let braced = span
            .strip_prefix('{')
            .and_then(|span| span.strip_suffix('}'));
        let slot = braced.unwrap_or_else(|| panic!("`{span}` is a role slot in braces"));
        if !slots.contains(&slot) {
            slots.push(slot);
        }
    }
    assert_eq!(runbook.slots, slots);

    let mut scratch = Runbooks::new("activation-records-checkout");
    let full = record_of(&text, &[]);
    let unsigned = scratch.checked(&text, &full, &[]);
    assert_eq!(
        (unsigned.code, unsigned.stdout.as_str()),
        (Some(0), "handed over\n"),
        "{}",
        unsigned.stderr
    );
    let signers = ["relay-agent", runbook.slots[0]];
    for args in [&[][..], &["--partial"]] {
        let refusal = refused(scratch.checked(&text, &record_of(&text, &signers), args));
        for signer in signers {
            let line = format!("the signer `{signer}` is no person: no operator file binds");
            assert!(refusal.contains(&line), "{refusal}");
        }
    }
    let [requester, approver] = runbook.slots[..] else {
        panic!("the marked step names two role slots: {:?}", runbook.slots);
    };
    let operator = format!(r#"{{"{requester}": ["mara"], "{approver}": ["tomas", "mara"]}}"#);
    let pair = record_of(&text, &["tomas", "mara"]);
    let signed = passed(scratch.bound(&operator, &text, &pair, &[]));
    assert_eq!(signed, "two-person\n");
    let file = scratch.operator_file();
    let one_role = record_of(&text, &["mara", "relay-agent"]);
    let refusal = refused(scratch.bound(&operator, &text, &one_role, &[]));
    let line = format!(
        "activation-records: step {}: the signer `relay-agent` is no person the operator file \
         {file} lists for a role slot of the step's Action item\n",
        runbook.marked
    );
    assert_eq!(refusal, line);
    // The steps ahead are the runbook's own, counted above from its lines: the full record
    // without its first step, and the one without its last step ahead of the marked step, is
    // refused by that step under the strict check.
    for number in [1, ahead - 1] {
        let refusal = refused(scratch.checked(&text, &without(&full, number - 1), &[]));
        let line = format!(
            "step {number} is absent, and the strict check takes each step ahead of step {ahead} closed"
        );
        assert_eq!(refusal, format!("activation-records: {line}\n"));
    }
}

/// A revision with a path behind a colon names an entry of a tree, and a submodule's entry
/// names a commit, which can hold a runbook of its own. The tool refuses every revision that
/// holds a colon, with a path behind it or with none, ahead of the first Git child it can
/// start: a trace of Git's events, which each Git child of the tool appends to, stays unwritten
/// behind such a revision, and is written behind a revision that the tool resolves and in a
/// copy of the tree below the repository's top, where the first Git child refuses the start.
#[test]
fn a_revision_with_a_colon_is_refused() {
    let scratch = Runbooks::new("activation-records-colon");
    let inner = scratch.repo.commit(&[(PATH, RUNBOOK)]);
    scratch.repo.stage("160000", &inner, b"module");
    let outer = scratch.repo.commit(&[(PATH, "no runbook\n")]);
    let named = scratch.repo.git(&["rev-parse", &format!("{outer}:module")]);
    assert_eq!(
        named, inner,
        "Git reads the submodule's entry as its commit"
    );
    let file = scratch.repo.temp.join("record.json");
    fs::write(&file, FULL).expect("the record is written");
    let copy = scratch.repo.repo.join("copy");
    fs::create_dir(&copy).expect("the copy is made");
    let trace = scratch.repo.temp.join("git-events");
    let check = |top: &std::path::Path, rev: &str| {
        let mut command = scratch.repo.command(BINARY);
        command
            .arg(top)
            .args([NAME, "check", "--record"])
            .arg(&file);
        command.args(["--commit", rev]);
        command.env("GIT_TRACE2_EVENT", &trace);
        if top == copy {
            command.current_dir(top);
        }
        let run = finished(spawn_with_input(&mut command, ""));
        (run.code, run.stdout, run.stderr)
    };
    let colon = |rev: &str| {
        let rule = "--commit takes a revision that holds no colon";
        let line =
            format!("activation-records: the runbook is unread: {rule}, and {rev:?} holds one\n");
        (Some(2), String::new(), line)
    };
    let top = scratch.repo.temp.as_path();
    let (module, file_at) = (format!("{outer}:module"), format!("{outer}:{PATH}"));
    let (module, file_at) = (module.as_str(), file_at.as_str());
    let revs = [
        module,
        file_at,
        "HEAD:docs",
        "HEAD:",
        ":0:module",
        "no-such-ref:x",
        ":/runbook",
        "HEAD@{2026-12-26 10:00:00}",
    ];
    // Whether a Git child of the last run wrote its events, with the trace cleared for the next.
    let started = || {
        let written = fs::read(&trace).is_ok_and(|events| !events.is_empty());
        if written {
            fs::remove_file(&trace).expect("the trace is cleared");
        }
        written
    };
    for rev in revs {
        assert_eq!(check(top, rev), colon(rev), "{rev}");
        assert!(!started(), "{rev} starts no Git child");
    }
    assert_eq!(
        check(top, &inner),
        (Some(0), "handed over\n".to_owned(), String::new())
    );
    assert!(started(), "a revision without a colon is Git's to resolve");
    // Started in the copy, the tool's first Git child finds the repository above the copy and
    // the start is refused; a revision with a colon is refused ahead of that child.
    let (code, _, refusal) = check(&copy, "HEAD");
    let above = "is not the top level of its repository";
    assert!(code == Some(2) && refusal.contains(above), "{refusal}");
    assert!(
        started(),
        "the first Git child refuses the start in the copy"
    );
    assert_eq!(check(&copy, "HEAD:module"), colon("HEAD:module"));
    assert!(!started(), "the colon is refused ahead of that child");
}

/// A stated limit of the record's form: a member the form does not name is not read. A signed
/// member under `step_11` beside the unsigned member `step11` changes no pass under either
/// check, and no reader of the record reads it: the record's other reader takes the marked
/// step's member under `step11` alone.
#[test]
fn a_signed_member_under_another_key_is_unread_beside_an_unsigned_step11() {
    let mut scratch = Runbooks::new("activation-records-other-key");
    let signed = r#"{"step": 9, "record": "r", "decides": "d", "handed_to": ["approver"],
        "signed_by": ["relay-agent", "build-agent"]}"#;
    let beside = edited(FULL, &[(&["step_11"], Some(signed))]);
    assert_eq!(beside.matches("relay-agent").count(), 1);
    for (args, pass) in [(&[][..], "handed over\n"), (&["--partial"][..], ALL_CLOSED)] {
        assert_eq!(passed(scratch.checked(RUNBOOK, &beside, args)), pass);
        assert_eq!(passed(scratch.bound(APART, RUNBOOK, &beside, args)), pass);
    }
}

/// The checkout's runbook and the fixture stand in the reader's one strict form as their files
/// hold them, with their own line ends: the reader takes each. What the reader reads from the
/// checkout's runbook is held to that runbook's own lines by the case of its marked step.
#[test]
fn the_checkouts_runbook_and_the_fixture_pass_unchanged() {
    read_runbook(RUNBOOK).expect("the fixture stands in the form");
    let text = fs::read_to_string(top().join(PATH)).expect("the checkout holds the runbook");
    read_runbook(&text).expect("the checkout's runbook stands in the form");
}

/// `revised` is the fixture runbook with `revision` as the content of its row `Revision`.
fn revised(revision: &str) -> String {
    let row = format!("| Revision | {revision} |");
    RUNBOOK.replace("| Revision | 4 |", &row)
}

/// `revisions` is the built tool's word `revisions` started with `args` in the work tree of `repo`.
fn revisions(repo: &Repo, args: &[&str]) -> Run {
    let mut command = repo.command(BINARY);
    command.arg(&repo.temp).args([NAME, "revisions"]).args(args);
    finished(spawn_with_input(&mut command, ""))
}

/// The word `revisions` holds a join against the commit it lands on. Two branches from one
/// commit at 42 each change another line of one runbook and raise it to 43, and Git joins them
/// with no conflict: against the first branch's tip the join is refused by the file and both
/// numbers, and it is admitted once its row reads 44. Against the fork point, which reads 42,
/// the same join passes, so a check that compared with it would admit the collision. The
/// second text holds a heading of level 2, which the strict form of the word `check` refuses and
/// all runbooks but one hold. A runbook with the base's bytes asks no rise, and a head that does
/// not reach the base has no answer.
#[test]
fn a_join_is_refused_until_a_changed_runbook_reads_a_revision_above_the_commit_it_lands_on() {
    let repo = Repo::new("activation-records-revisions");
    let compared = |args: &[&str]| revisions(&repo, args);
    let pass = |changed: usize, base: &str| {
        format!("changed runbooks: {changed}; each reads a `Revision` above that of {base}\n")
    };
    let plain = revised("42");
    let headed = swapped(&plain, &[("### Step 1: ", "## Notes\n\n### Step 1: ")]);
    for text in [plain, headed] {
        let raise = ("| Revision | 42 |", "| Revision | 43 |");
        let fork = repo.commit(&[(PATH, text.as_str())]);
        let title = ("a fixture runbook of nine steps", "a fixture of nine steps");
        let first = repo.commit(&[(PATH, swapped(&text, &[raise, title]))]);
        repo.git(&["checkout", "-q", "-B", "other", &fork]);
        let last = ("the signed record.", "the record, signed.");
        repo.commit(&[(PATH, swapped(&text, &[raise, last]))]);
        repo.git(&["checkout", "-q", "main"]);
        repo.git(&["merge", "-q", "-m", "a join", "other"]);
        let refusal = format!(
            "activation-records: {PATH}: at the head `Revision` reads 43, and at the base {first} \
             `Revision` reads 43; a changed runbook reads a number above its base's\n"
        );
        assert_eq!(refused(compared(&["--base", &first])), refusal);
        assert_eq!(passed(compared(&["--base", &fork])), pass(1, &fork));

        let joined = fs::read_to_string(repo.repo.join(PATH)).expect("the join's runbook reads");
        let above = ("| Revision | 43 |", "| Revision | 44 |");
        repo.write(PATH.as_bytes(), swapped(&joined, &[above]).as_bytes());
        repo.git(&["commit", "-q", "-a", "--amend", "--no-edit"]);
        assert_eq!(passed(compared(&["--base", &first])), pass(1, &first));

        let raised = repo.git(&["rev-parse", "HEAD"]);
        repo.commit(&[("notes.md", text.as_str())]);
        assert_eq!(passed(compared(&["--base", &raised])), pass(0, &raised));
        let apart = compared(&["--base", &raised, "--commit", &first]);
        let line = format!(
            "activation-records: the revisions are unread: the commit {first} does not reach the \
             base {raised}, so it is no result of a join onto it\n"
        );
        let ended = (apart.code, apart.stdout.as_str(), apart.stderr);
        assert_eq!(ended, (Some(2), "", line));
    }
}

/// Two rows are compared as numbers, so a head at 9 is refused over a base at 10, as is a head
/// whose row is no number. A head is admitted over a base whose row is no number, and a runbook
/// that the base lacks is not compared. The last head holds a second row `Revision` of one cell,
/// which the page shows with an empty content, so its 43 is no single number.
#[test]
fn a_lower_revision_or_none_is_refused_over_a_number_and_no_other_base_asks_one() {
    let repo = Repo::new("activation-records-revision-rows");
    #[rustfmt::skip]
    let rows = [
        (None, "1", 0, "changed runbooks: 0; "),
        (Some("10"), "9", 1, "at the head `Revision` reads 9, and at the base "),
        (Some("4a"), "1", 0, "changed runbooks: 1; "),
        (Some("10"), "4a", 1, "at the head the header row `Revision` reads `4a`, no number, and at the base "),
        (Some("42"), "43 |\n| Revision", 1, "at the head the header table holds two rows `Revision`, and at the base "),
    ];
    for (before, after, code, words) in rows {
        let base = match before {
            Some(revision) => repo.commit(&[(PATH, revised(revision))]),
            None => repo.base.clone(),
        };
        repo.commit(&[(PATH, revised(after))]);
        let run = revisions(&repo, &["--base", &base]);
        let said = run.stdout + &run.stderr;
        assert!(
            run.code == Some(code) && said.contains(words),
            "{before:?} {after}: {said}"
        );
    }
}

/// A second empty line under the title leaves the header table where the page shows it, and the
/// word `check` reads such a text. A change of that line alone is a changed runbook with the
/// base's number, so it is refused in both directions.
#[test]
fn a_header_table_behind_two_empty_lines_is_read_on_either_side() {
    let repo = Repo::new("activation-records-spaced-table");
    let plain = revised("43");
    let spaced = swapped(
        &plain,
        &[("\n\n| Row | Content |", "\n\n\n| Row | Content |")],
    );
    read_runbook(&spaced).expect("the text stands in the strict form");
    let mut base = repo.commit(&[(PATH, &spaced)]);
    for text in [&plain, &spaced] {
        let head = repo.commit(&[(PATH, text)]);
        let refusal = format!(
            "activation-records: {PATH}: at the head `Revision` reads 43, and at the base {base} \
             `Revision` reads 43; a changed runbook reads a number above its base's\n"
        );
        assert_eq!(refused(revisions(&repo, &["--base", &base])), refusal);
        base = head;
    }
}

/// The page ends a table where another block starts, with no empty line between them. A head that
/// lost its row and holds a numbered example of one behind such a block reads no number.
#[test]
fn a_row_behind_the_block_that_ends_the_header_table_is_no_revision() {
    let repo = Repo::new("activation-records-table-end");
    let base = repo.commit(&[(PATH, revised("42"))]);
    let last = "| Evidence | The record of steps 1 to 9. |\n";
    for block in [
        "## An example\n",
        "```\n",
        "> An example\n",
        "---\n",
        "- An example\n",
    ] {
        let example = format!("{last}{block}| Revision | 43 |\n");
        let lost = revised("42").replace("| Revision | 42 |\n", "");
        repo.commit(&[(PATH, lost.replace(last, &example))]);
        let refusal = format!(
            "activation-records: {PATH}: at the head the header table holds no row `Revision`, \
             and at the base {base} `Revision` reads 42; a changed runbook reads a number above \
             its base's\n"
        );
        let said = refused(revisions(&repo, &["--base", &base]));
        assert_eq!(said, refusal, "{block:?}");
    }
}

/// Four blanks ahead of the header's line make it code on the page, and four ahead of the delimiter
/// row leave the header's line a paragraph, so neither text holds a header table. A reader that
/// trims the blanks takes the 43 below them for the revision: it admits such a head over 42 and
/// refuses a head at 42 over such a base. Three blanks leave the table a table.
#[test]
fn a_header_or_delimiter_line_behind_four_blanks_opens_no_header_table() {
    let repo = Repo::new("activation-records-indented-table");
    let opened = |header: &str, delimiter: &str| {
        let plain = "\n| Row | Content |\n| --- | --- |\n| Owner";
        let lines = format!("\n{header}| Row | Content |\n{delimiter}| --- | --- |\n| Owner");
        revised("43").replace(plain, &lines)
    };
    let pass =
        |base: &str| format!("changed runbooks: 1; each reads a `Revision` above that of {base}\n");
    let mut base = repo.commit(&[(PATH, revised("42"))]);
    for (header, delimiter) in [("    ", "    "), ("    ", ""), ("", "    "), ("\t", "")] {
        let coded = repo.commit(&[(PATH, opened(header, delimiter))]);
        let refusal = format!(
            "activation-records: {PATH}: at the head the header table holds no row `Revision`, \
             and at the base {base} `Revision` reads 42; a changed runbook reads a number above \
             its base's\n"
        );
        let said = refused(revisions(&repo, &["--base", &base]));
        assert_eq!(said, refusal, "{header:?} {delimiter:?}");
        base = repo.commit(&[(PATH, revised("42"))]);
        let said = passed(revisions(&repo, &["--base", &coded]));
        assert_eq!(said, pass(&coded), "{header:?} {delimiter:?}");
    }
    repo.commit(&[(PATH, opened("   ", "   "))]);
    let said = passed(revisions(&repo, &["--base", &base]));
    assert_eq!(said, pass(&base));
}

/// A tag's name is of ASCII letters, so a line that opens with `<script>` ends the table, and one
/// with a long s (U+017F) in the place of that `s` is a row of it. A reader that folds the long s
/// into an `s`, or the Kelvin sign (U+212A) into a `k`, ends the table there: a base with such a line
/// above its row reads as one with no number, and a raised head as one that lost its row.
#[test]
fn a_row_that_opens_with_a_name_of_no_ascii_tag_ends_no_header_table() {
    let repo = Repo::new("activation-records-folded-tag");
    let led = |line: &str, revision: &str| {
        let row = format!("| Revision | {revision} |\n");
        revised(revision).replace(&row, &format!("{line}\n{row}"))
    };
    let mut base = repo.commit(&[(PATH, revised("41"))]);
    for line in [
        "<\u{17f}cript> | note",
        "<lin\u{212a}> | note",
        "<\u{212a}>",
    ] {
        let marked = repo.commit(&[(PATH, led(line, "42"))]);
        let pass = format!("changed runbooks: 1; each reads a `Revision` above that of {base}\n");
        assert_eq!(passed(revisions(&repo, &["--base", &base])), pass, "{line}");
        repo.commit(&[(PATH, revised("42"))]);
        let refusal = format!(
            "activation-records: {PATH}: at the head `Revision` reads 42, and at the base {marked} \
             `Revision` reads 42; a changed runbook reads a number above its base's\n"
        );
        let said = refused(revisions(&repo, &["--base", &marked]));
        assert_eq!(said, refusal, "{line}");
        base = repo.commit(&[(PATH, revised("41"))]);
    }
    for line in ["<script> | note", "<LINK> | note", "<K>"] {
        repo.commit(&[(PATH, led(line, "43"))]);
        let said = refused(revisions(&repo, &["--base", &base]));
        let lost = "at the head the header table holds no row `Revision`, and at the base ";
        assert!(said.contains(lost), "{line}: {said}");
    }
}

/// A mark of a figure above the header table is a line that the page does not show, and
/// `readiness check` reads the table below it. The word reads the row there as well: over a base
/// that reads 42 below the mark, a changed head that keeps 42 is refused by both numbers, and one
/// at 43 passes. A reader that takes the mark's line for the table's first one reads no row at
/// either commit. A comment that is no mark stays a line of the text, so a head with one above its
/// table has lost its row.
#[test]
fn a_mark_of_a_figure_above_the_header_table_hides_no_revision() {
    let repo = Repo::new("activation-records-marked-table");
    let under = |comment: &str, revision: &str| {
        let table = "\n| Row | Content |\n| --- | --- |\n| Owner";
        revised(revision).replace(table, &format!("\n{comment}{table}"))
    };
    let mark = "<!-- figures: bound -->";
    let base = repo.commit(&[(PATH, under(mark, "42"))]);
    let kept = under(mark, "42").replace("the signed record.", "the record, signed.");
    repo.commit(&[(PATH, kept)]);
    let refusal = format!(
        "activation-records: {PATH}: at the head `Revision` reads 42, and at the base {base} \
         `Revision` reads 42; a changed runbook reads a number above its base's\n"
    );
    assert_eq!(refused(revisions(&repo, &["--base", &base])), refusal);
    repo.commit(&[(PATH, under(mark, "43"))]);
    let pass = format!("changed runbooks: 1; each reads a `Revision` above that of {base}\n");
    assert_eq!(passed(revisions(&repo, &["--base", &base])), pass);
    repo.commit(&[(PATH, under("<!-- figure: bound -->", "44"))]);
    let said = refused(revisions(&repo, &["--base", &base]));
    let lost = "at the head the header table holds no row `Revision`, and at the base ";
    assert!(said.contains(lost), "{said}");
}

/// The name of a runbook that turns from a file into a directory, or back, stands in the trees of
/// both commits. A comparison of files alone sees one file lost and another made, and says that
/// no runbook changed.
#[test]
fn a_runbook_that_turns_into_a_directory_or_back_gives_no_comparison() {
    let repo = Repo::new("activation-records-directory");
    let file = repo.commit(&[(PATH, revised("42"))]);
    repo.git(&["rm", "-q", PATH]);
    let inner = format!("{PATH}/notes.md");
    let directory = repo.commit(&[(inner.as_str(), "notes\n")]);
    repo.git(&["rm", "-q", "-r", PATH]);
    let back = repo.commit(&[(PATH, revised("43"))]);
    let line = format!(
        "activation-records: the revisions are unread: the commit {directory} holds no text file \
         {PATH}\n"
    );
    for (base, head) in [(&file, &directory), (&directory, &back)] {
        let run = revisions(&repo, &["--base", base, "--commit", head]);
        let ended = (run.code, run.stdout.as_str(), run.stderr.as_str());
        assert_eq!(ended, (Some(2), "", line.as_str()), "{base} to {head}");
    }
    let pass = format!("changed runbooks: 1; each reads a `Revision` above that of {file}\n");
    assert_eq!(passed(revisions(&repo, &["--base", &file])), pass);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), back);
}

/// The tree holds a name as bytes, and the word compares a runbook whatever its bytes are. Each of the
/// three names gets a line of its own, in which an escape stands for a byte that is no UTF-8 and for a
/// line feed: one mark in the place of every such byte would give the last two the same line.
#[test]
fn a_runbook_s_name_is_compared_and_written_by_its_bytes() {
    let repo = Repo::new("activation-records-names");
    let folder = b"docs/runbooks/failover/";
    let names = [&b"RB-a\nb.md"[..], b"RB-\xfe.md", b"RB-\xff.md"];
    let names = names.map(|name| [&folder[..], name].concat());
    let held = |revision: &str| {
        let text = revised(revision);
        repo.commit(&names.each_ref().map(|name| (name, &text)))
    };
    let base = held("42");
    held("41");
    let lines = [r"RB-a\nb.md", r"RB-\xfe.md", r"RB-\xff.md"].map(|name| {
        format!(
            "activation-records: docs/runbooks/failover/{name}: at the head `Revision` reads 41, and \
             at the base {base} `Revision` reads 42; a changed runbook reads a number above its \
             base's\n"
        )
    });
    let said = refused(revisions(&repo, &["--base", &base]));
    assert_eq!(said, lines.concat());
}

/// The word holds a changed runbook to the size bound of the word `check`, ahead of its read.
/// Git's own trace shows that the tool asks the type of the runbook over the bound and never its
/// bytes, whichever of the two commits holds it: the sentence alone stands also behind a read.
#[test]
fn a_changed_runbook_over_the_size_bound_is_unread_and_one_at_the_bound_is_compared() {
    let repo = Repo::new("activation-records-revision-size");
    let sized = |revision: &str, bytes: usize| {
        let text = revised(revision);
        let filled = "\n".repeat(bytes - text.len());
        text + &filled
    };
    let base = repo.commit(&[(PATH, revised("42"))]);
    let brim = repo.commit(&[(PATH, sized("43", 4_194_304))]);
    let pass = format!("changed runbooks: 1; each reads a `Revision` above that of {base}\n");
    assert_eq!(passed(revisions(&repo, &["--base", &base])), pass);
    let over = repo.commit(&[(PATH, sized("44", 4_194_305))]);
    let small = repo.commit(&[(PATH, revised("45"))]);
    let object = repo.git(&["rev-parse", &format!("{over}:{PATH}")]);
    let line = format!(
        "activation-records: the revisions are unread: {PATH} at the commit {over} holds more than \
         4194304 bytes\n"
    );
    for (base, head) in [(&brim, &over), (&over, &small)] {
        let trace = repo.temp.join(format!("events-{head}"));
        let mut command = repo.command(BINARY);
        let args = [NAME, "revisions", "--base", base, "--commit", head];
        command.arg(&repo.temp).args(args);
        command.env("GIT_TRACE2_EVENT", &trace);
        let run = finished(spawn_with_input(&mut command, ""));
        let ended = (run.code, run.stdout.as_str(), run.stderr.as_str());
        assert_eq!(ended, (Some(2), "", line.as_str()), "{base} to {head}");
        let events = fs::read_to_string(&trace).expect("Git writes its events");
        let asked = |what: &str| events.contains(&format!(r#""cat-file","{what}","{object}""#));
        assert_eq!(
            (asked("-t"), asked("blob")),
            (true, false),
            "{base} to {head}"
        );
    }
}

/// A launcher of Git that drops `GIT_NO_REPLACE_OBJECTS` leaves the repository's setting to
/// decide, and each read gives the stored object all the same. The head's stored runbook reads the
/// base's number and its replacement a higher one, and the commit apart from the base is replaced
/// by one that reaches it.
#[test]
fn a_git_that_follows_replace_refs_under_the_repository_s_setting_compares_the_stored_objects() {
    let repo = Repo::new("activation-records-replaced-revisions");
    let base = repo.commit(&[(PATH, revised("42"))]);
    let title = ("a fixture runbook of nine steps", "a fixture of nine steps");
    let head = repo.commit(&[(PATH, swapped(&revised("42"), &[title]))]);
    let stored = repo.git(&["rev-parse", &format!("{head}:{PATH}")]);
    let raised = repo.blob(revised("43").as_bytes());
    repo.git(&["checkout", "-q", "-B", "other", &repo.base]);
    let apart = repo.commit(&[(PATH, revised("44"))]);
    for (from, to) in [(&stored, &raised), (&apart, &head)] {
        repo.git(&["update-ref", &format!("refs/replace/{from}"), to]);
    }
    repo.git(&["config", "core.useReplaceRefs", "true"]);
    assert_eq!(repo.git(&["merge-base", &base, &apart]), base);
    let compared = |head: &str| {
        let mut command = repo.command(BINARY);
        let args = [NAME, "revisions", "--base", &base, "--commit", head];
        command.arg(&repo.temp).args(args);
        stood(&mut command, &repo, REPLACING_GIT);
        finished(spawn_with_input(&mut command, ""))
    };
    let run = compared(&apart);
    let line = format!(
        "activation-records: the revisions are unread: the commit {apart} does not reach the base \
         {base}, so it is no result of a join onto it\n"
    );
    let ended = (run.code, run.stdout.as_str(), run.stderr.as_str());
    assert_eq!(ended, (Some(2), "", line.as_str()));
    let refusal = format!(
        "activation-records: {PATH}: at the head `Revision` reads 42, and at the base {base} \
         `Revision` reads 42; a changed runbook reads a number above its base's\n"
    );
    assert_eq!(refused(compared(&head)), refusal);
}

/// The word reads the header table and judges no other byte: one that is no UTF-8 far below the
/// table neither turns the base into one with no number nor refuses a head that raised its row.
#[test]
fn a_byte_that_is_no_utf8_below_the_header_table_hides_no_revision() {
    let repo = Repo::new("activation-records-marred");
    let whole = |revision: &str| revised(revision).into_bytes();
    let marred = |revision: &str| [whole(revision), b"\xff\n".to_vec()].concat();
    let first = repo.commit(&[(PATH, marred("42"))]);
    let second = repo.commit(&[(PATH, whole("42"))]);
    let refusal = format!(
        "activation-records: {PATH}: at the head `Revision` reads 42, and at the base {first} \
         `Revision` reads 42; a changed runbook reads a number above its base's\n"
    );
    assert_eq!(refused(revisions(&repo, &["--base", &first])), refusal);
    repo.commit(&[(PATH, marred("43"))]);
    for base in [&first, &second] {
        let pass = format!("changed runbooks: 1; each reads a `Revision` above that of {base}\n");
        assert_eq!(passed(revisions(&repo, &["--base", base])), pass);
    }
}
