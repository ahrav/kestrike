use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use super::super::evidence_support::{Run, object, scenario, told};
use super::super::{BROKEN, Code, Evidence, HELD, INCOMPLETE, INVALID, Verdict};
use super::{Family, Section, Start, judge, rows_of};
use crate::json::{Object, Text, Value};

/// A tree with a ledger and a receipt directory for the run `r-one`, beside the run's evidence.
struct Tree {
    run: Run,
    top: PathBuf,
}

impl Tree {
    fn new(ledger: &str) -> Self {
        let run = Run::new("r-one");
        let top = run.beside("top");
        fs::create_dir_all(top.join("chaos/receipts/r-one")).expect("the receipts directory");
        fs::write(top.join("chaos/ledger.json"), ledger).expect("the ledger");
        Self { run, top }
    }

    fn sound() -> Self {
        let scenario = crate::json::line(&Value::Object(scenario()));
        let ledger = format!(
            r#"{{"fences": [{{"id": "f-one"}}], "invariants": [{{"id": "i-one", "kind": "k"}}, {{"id": "i-two"}}],
                "scenarios": [{scenario}, {{"id": "s-two", "invariants": 7}}]}}"#
        );
        let tree = Self::new(&ledger);
        tree.run.write_record(&tree.run.record());
        tree
    }

    fn receipt(&self, name: &str) -> PathBuf {
        self.top.join("chaos/receipts/r-one").join(name)
    }

    /// `judge` starts the judge on `row` with a receipt at `receipt` where one is named, and gives its
    /// exit, its standard output and its standard error.
    fn judge(
        &self,
        family: &mut dyn Family,
        row: &str,
        receipt: Option<&str>,
    ) -> (u8, String, String) {
        let mut args: Vec<OsString> =
            vec![row.into(), "--evidence".into(), self.run.directory().into()];
        if let Some(name) = receipt {
            args.extend(["--receipt".into(), self.receipt(name).into()]);
        }
        self.started(family, &args)
    }

    fn started(&self, family: &mut dyn Family, args: &[OsString]) -> (u8, String, String) {
        let start = Start {
            top: &self.top,
            tool: "the-judge",
            digest: "d1",
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = judge(&start, args, family, &mut out, &mut err);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the judge writes UTF-8");
        (exit, text(out), text(err))
    }
}

/// A family that gives one verdict and counts its decisions.
struct Fixed {
    section: Section,
    verdict: Result<(Code, Text), Verdict>,
    key: Object,
    scope: Option<&'static str>,
    decided: usize,
}

impl Fixed {
    fn new(section: Section, code: Code, detail: &str) -> Self {
        let verdict = Ok((code, Text::from(detail)));
        Self {
            section,
            verdict,
            key: Object::new(),
            scope: None,
            decided: 0,
        }
    }
}

impl Family for Fixed {
    fn section(&self) -> Section {
        self.section
    }

    fn decide(
        &mut self,
        row: &Object,
        scenario: &Object,
        _: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        assert!(row.get("id").is_some() && scenario.get("load").is_some());
        self.decided += 1;
        self.verdict.clone()
    }

    fn key(&self) -> Object {
        self.key.clone()
    }

    fn scope(&self) -> Option<&'static str> {
        self.scope
    }
}

#[test]
fn the_ledger_gives_the_judged_row_and_the_scenario_rows() {
    let tree = Tree::sound();
    let found = rows_of(&tree.top, Section::Invariants, &Text::from("i-one")).expect("the row");
    assert_eq!(found.0, object(r#"{"id": "i-one", "kind": "k"}"#));
    assert_eq!(found.1.len(), 2);
    let absent =
        rows_of(&tree.top, Section::Scenarios, &Text::from("i-one")).expect_err("another section");
    assert_eq!(
        told(&absent),
        (
            INVALID,
            "no row 'i-one' under scenarios in chaos/ledger.json".to_owned()
        )
    );
}

#[test]
fn a_ledger_of_another_form_is_unreadable_with_its_class() {
    let head = "chaos/ledger.json is unreadable: ";
    let ledgers = [
        ("[]", "TypeError: the ledger is no JSON object"),
        (r#"{"scenarios": []}"#, "KeyError: 'invariants'"),
        (r#"{"invariants": []}"#, "KeyError: 'scenarios'"),
        (r#"{"invariants": [{}], "scenarios": []}"#, "KeyError: 'id'"),
        (
            r#"{"fences": [{"name": "f"}], "invariants": [], "scenarios": []}"#,
            "KeyError: 'id'",
        ),
        (
            r#"{"invariants": {}, "scenarios": []}"#,
            "TypeError: a section is no list of rows",
        ),
        (
            r#"{"invariants": [7], "scenarios": []}"#,
            "TypeError: a row is no object",
        ),
        (
            r#"{"invariants": [{"id": [7]}], "scenarios": []}"#,
            "TypeError: a row's id is a list or an object",
        ),
        (
            r#"{"invariants": [], "scenarios": [], "scenarios": []}"#,
            "ValueError: the member 'scenarios' stands twice in one object",
        ),
    ];
    for (ledger, words) in ledgers {
        let tree = Tree::new(ledger);
        let refused =
            rows_of(&tree.top, Section::Invariants, &Text::from("i-one")).expect_err("refused");
        assert_eq!(
            told(&refused),
            (INVALID, format!("{head}{words}")),
            "{ledger}"
        );
    }
    let shared = Tree::new(
        r#"{"fences": [{"id": "b"}, {"id": "a"}], "invariants": [{"id": "b"}], "scenarios": [{"id": "a"}]}"#,
    );
    let refused =
        rows_of(&shared.top, Section::Invariants, &Text::from("b")).expect_err("a shared id");
    assert_eq!(
        told(&refused).1,
        "chaos/ledger.json gives the id 'a' to more than one row"
    );
    let numbers = Tree::new(
        r#"{"fences": [{"id": [1]}, {"id": true}], "invariants": [{"id": 1.0}, {"id": "b"}],
            "scenarios": [{"id": null}]}"#,
    );
    let refused =
        rows_of(&numbers.top, Section::Invariants, &Text::from("b")).expect_err("a shared id");
    let sentence = "chaos/ledger.json gives the id '1.0' to more than one row";
    assert_eq!(told(&refused).1, sentence);
    let single = Tree::new(
        r#"{"fences": [{"id": [1]}], "invariants": [{"id": 1.0}, {"id": "b"}],
            "scenarios": [{"id": null}]}"#,
    );
    assert!(rows_of(&single.top, Section::Invariants, &Text::from("b")).is_ok());
    let missing = Tree::new("{}");
    fs::remove_file(missing.top.join("chaos/ledger.json")).expect("the ledger leaves");
    let refused =
        rows_of(&missing.top, Section::Invariants, &Text::from("b")).expect_err("no ledger");
    assert!(told(&refused).1.starts_with(&format!("{head}OSError: ")));
}

#[test]
fn a_start_that_is_no_judgement_exits_2_with_one_line_and_decides_nothing() {
    let tree = Tree::sound();
    let mut family = Fixed::new(Section::Invariants, HELD, "d");
    let usage = "start the judge as the-judge <row-id> --evidence DIR [--receipt FILE]\n";
    let starts: [&[&str]; 6] = [
        &[],
        &["i-one"],
        &["--evidence", "x"],
        &["i-one", "--evidence", "x", "--help"],
        &["i-one", "i-two", "--evidence", "x"],
        &["i-one", "--evid", "x"],
    ];
    for words in starts {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        assert_eq!(
            tree.started(&mut family, &args),
            (2, String::new(), usage.to_owned()),
            "{words:?}"
        );
    }
    let outside = tree.top.join("chaos/runs.json");
    let args: Vec<OsString> = vec![
        "i-one".into(),
        "--evidence".into(),
        tree.run.directory().into(),
        "--receipt".into(),
        outside.clone().into(),
    ];
    let (exit, out, err) = tree.started(&mut family, &args);
    let shown = Text::from_os(outside.as_os_str()).repr();
    let line = format!(
        "i-one: refused the receipt path: ValueError: the receipt {shown} lies outside a directory under \
         chaos/receipts/\n"
    );
    assert_eq!((exit, out.as_str(), err), (2, "", line));
    assert_eq!(family.decided, 0);
}

fn read_receipt(tree: &Tree, name: &str) -> Object {
    let text = fs::read_to_string(tree.receipt(name)).expect("the receipt is on file");
    assert!(
        text.starts_with("{\n  \"key\": {\n    \"command\": [\n      \"the-judge\","),
        "{text}"
    );
    assert!(text.ends_with("}\n"), "{text}");
    object(&text)
}

#[test]
fn a_decided_row_exits_with_its_code_prints_its_line_and_writes_its_receipt() {
    let tree = Tree::sound();
    let mut family = Fixed::new(
        Section::Invariants,
        BROKEN,
        "the detail \u{e9}\u{2028}\u{1f600}",
    );
    let (exit, out, err) = tree.judge(&mut family, "i-one", Some("i-one.json"));
    let line = "i-one: broken: the detail \\xe9\\u2028\\U0001f600\n";
    assert_eq!((exit, out.as_str(), err.as_str()), (1, line, ""));
    let receipt = read_receipt(&tree, "i-one.json");
    let key = receipt.get("key").expect("a key");
    let member = |name: &str| super::super::values::member(key, name).clone();
    assert_eq!(
        member("detail"),
        Value::String(Text::from("the detail \u{e9}\u{2028}\u{1f600}"))
    );
    assert_eq!(member("outcome"), Value::String(Text::from("broken")));
    assert_eq!(
        member("evidence"),
        Value::Object(tree.run.open().expect("opens").digests().expect("reads"))
    );
    let rows = member("rows");
    assert_eq!(
        super::super::values::object(&rows).map(Object::len),
        Some(2)
    );
    assert_eq!(family.decided, 1);
    let unreceipted = tree.judge(&mut family, "i-one", None);
    assert_eq!(unreceipted, (1, line.to_owned(), String::new()));
}

#[test]
fn a_family_s_scope_ends_every_detail_and_its_key_joins_a_receipt_that_is_not_invalid() {
    let tree = Tree::sound();
    let mut family = Fixed::new(Section::Scenarios, INCOMPLETE, "short");
    family.scope = Some("The scope.");
    family.key = object(r#"{"figure": [1], "detail": "replaced"}"#);
    let (exit, out, _) = tree.judge(&mut family, "s-one", Some("s-one.json"));
    assert_eq!(
        (exit, out.as_str()),
        (3, "s-one: incomplete: short; The scope.\n")
    );
    let key = read_receipt(&tree, "s-one.json");
    let key = key.get("key").expect("a key");
    let member = |name: &str| super::super::values::member(key, name).clone();
    assert_eq!(
        member("figure"),
        super::super::evidence_support::value("[1]")
    );
    assert_eq!(member("detail"), Value::String(Text::from("replaced")));

    family.verdict = Err(Verdict::new(INVALID, "no verdict"));
    let (exit, out, _) = tree.judge(&mut family, "s-one", Some("invalid.json"));
    assert_eq!(
        (exit, out.as_str()),
        (2, "s-one: invalid: no verdict; The scope.\n")
    );
    let receipt = read_receipt(&tree, "invalid.json");
    let key = receipt.get("key").expect("a key");
    assert_eq!(super::super::values::member(key, "figure"), &Value::Null);
    let detail = Value::String(Text::from("no verdict; The scope."));
    assert_eq!(super::super::values::member(key, "detail"), &detail);

    let (exit, out, _) = tree.judge(&mut family, "s-nine", None);
    let line =
        "s-nine: invalid: no row 's-nine' under scenarios in chaos/ledger.json; The scope.\n";
    assert_eq!((exit, out.as_str()), (2, line));
}

#[test]
fn the_judged_row_applies_to_the_scenario_the_run_names() {
    let tree = Tree::sound();
    let mut family = Fixed::new(Section::Invariants, HELD, "d");
    let (exit, out, _) = tree.judge(&mut family, "i-two", None);
    assert_eq!(
        (exit, out.as_str()),
        (
            2,
            "i-two: invalid: i-two does not apply to scenario s-one\n"
        )
    );
    let mut family = Fixed::new(Section::Scenarios, HELD, "d");
    let (exit, out, _) = tree.judge(&mut family, "s-two", None);
    assert_eq!(
        (exit, out.as_str()),
        (2, "s-two: invalid: the evidence is a run of 's-one'\n")
    );
    assert_eq!(family.decided, 0);

    for (named, line) in [
        (
            r#""s-nine""#,
            "i-one: invalid: run.json names scenario 's-nine', which the ledger lacks\n",
        ),
        (
            "7",
            "i-one: invalid: run.json names scenario 7, which the ledger lacks\n",
        ),
        (
            "[]",
            "i-one: invalid: judge fault: the run record's scenario is a list or an object\n",
        ),
    ] {
        let other = Tree::sound();
        fs::remove_file(other.run.directory().join("run.json")).expect("the record leaves");
        other.run.write_record(
            &other
                .run
                .record_with(&format!(r#"{{"scenario": {named}}}"#)),
        );
        let mut family = Fixed::new(Section::Invariants, HELD, "d");
        let (exit, out, _) = other.judge(&mut family, "i-one", None);
        assert_eq!((exit, out.as_str()), (2, line), "{named}");
    }
}

#[test]
fn the_stored_problem_and_the_record_s_check_come_ahead_of_the_decision() {
    let tree = Tree::sound();
    fs::create_dir(tree.run.directory().join("sub")).expect("a directory");
    let mut family = Fixed::new(Section::Invariants, HELD, "d");
    let (exit, out, _) = tree.judge(&mut family, "i-one", Some("i-one.json"));
    let line = "i-one: invalid: the evidence directory holds 'sub', which is no regular file\n";
    assert_eq!((exit, out.as_str()), (2, line));
    let receipt = read_receipt(&tree, "i-one.json");
    let rows = super::super::values::member(receipt.get("key").expect("a key"), "rows");
    assert_eq!(super::super::values::object(rows).map(Object::len), Some(2));

    let stopped = Tree::sound();
    fs::remove_file(stopped.run.directory().join("run.json")).expect("the record leaves");
    stopped
        .run
        .write_record(&stopped.run.record_with(r#"{"complete": false}"#));
    let (exit, out, _) = stopped.judge(&mut family, "i-one", None);
    assert_eq!(exit, 3);
    assert!(
        out.starts_with("i-one: incomplete: run.json does not mark the run complete"),
        "{out}"
    );
    assert_eq!(family.decided, 0);
}

#[test]
fn an_evidence_file_that_cannot_be_read_for_its_digest_makes_the_verdict_incomplete() {
    let late = Tree::sound();
    /// A family that replaces an evidence file by a directory while it decides.
    struct Replacing(PathBuf);
    impl Family for Replacing {
        fn section(&self) -> Section {
            Section::Invariants
        }
        fn decide(
            &mut self,
            _: &Object,
            _: &Object,
            _: &mut Evidence,
        ) -> Result<(Code, Text), Verdict> {
            fs::remove_file(&self.0).expect("the file leaves");
            fs::create_dir(&self.0).expect("a directory takes its name");
            Ok((HELD, Text::from("held")))
        }
    }
    late.run.write("extra.json", b"{}");
    let mut family = Replacing(late.run.directory().join("extra.json"));
    let (exit, out, _) = late.judge(&mut family, "i-one", Some("i-one.json"));
    let line = "i-one: incomplete: an evidence file could not be read for the receipt's digest: extra.json \
                is no regular file\n";
    assert_eq!((exit, out.as_str()), (3, line));
    let receipt = read_receipt(&late, "i-one.json");
    let read = super::super::values::member(receipt.get("key").expect("a key"), "evidence");
    assert_eq!(super::super::values::object(read).map(Object::len), Some(1));
}

/// A writer that refuses every write.
struct Closed;

impl Write for Closed {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_verdict_that_cannot_be_reported_exits_2_and_leaves_no_receipt_of_its_own() {
    let tree = Tree::sound();
    let mut family = Fixed::new(Section::Invariants, HELD, "d");
    fs::write(tree.receipt("taken.json"), "kept").expect("an entry at the receipt's path");
    let (exit, out, err) = tree.judge(&mut family, "i-one", Some("taken.json"));
    let line = "i-one: cannot report the verdict: FileExistsError\n";
    assert_eq!((exit, out.as_str(), err.as_str()), (2, "", line));
    assert_eq!(
        fs::read_to_string(tree.receipt("taken.json")).expect("the entry stays"),
        "kept"
    );

    let start = Start {
        top: &tree.top,
        tool: "the-judge",
        digest: "d1",
    };
    let args: Vec<OsString> = vec![
        "i-one".into(),
        "--evidence".into(),
        tree.run.directory().into(),
        "--receipt".into(),
        tree.receipt("unprinted.json").into(),
    ];
    let mut err = Vec::new();
    let exit = judge(&start, &args, &mut family, &mut Closed, &mut err);
    let line = "i-one: cannot report the verdict: BrokenPipeError\n";
    assert_eq!(
        (exit, String::from_utf8(err).expect("UTF-8").as_str()),
        (2, line)
    );
    assert!(!tree.receipt("unprinted.json").exists());
    let mut out = Vec::new();
    assert_eq!(judge(&start, &args, &mut family, &mut out, &mut Closed), 0);
    assert!(tree.receipt("unprinted.json").is_file());
}
