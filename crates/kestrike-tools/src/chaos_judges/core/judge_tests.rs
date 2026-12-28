#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use super::super::evidence_support::{Run, object, scenario, told};
use super::super::{BROKEN, Code, Evidence, HELD, INCOMPLETE, INVALID, Verdict, row_digest, stamp};
use super::{Family, Section, Start, Unhashed, rows_of};
use crate::json::{Object, Text, Value};

/// `judge` is [`super::judge_within`] with the build's digest as the digest of the judged tree and
/// a usage block wrapped at 78 columns.
fn judge(
    start: &Start<'_>,
    args: &[OsString],
    family: &mut dyn Family,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let compiled = crate::judges::digest("chaos_judges").expect("the build's digest");
    let hashed = || Ok(compiled.to_owned());
    super::judge_within(start, args, family, out, err, &hashed, 78)
}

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
                "scenarios": [{{"id": null}}, {scenario}, {{"id": "s-two", "invariants": 7}}]}}"#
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
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = judge(&self.start(), args, family, &mut out, &mut err);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the judge writes UTF-8");
        (exit, text(out), text(err))
    }

    fn start(&self) -> Start<'_> {
        Start {
            top: &self.top,
            tool: "the-judge",
        }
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
    assert_eq!(found.1.len(), 3);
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
            r#"{"invariants": {"id": "i-one"}, "scenarios": []}"#,
            "TypeError: string indices must be integers",
        ),
        (
            r#"{"invariants": [], "scenarios": "s"}"#,
            "TypeError: string indices must be integers",
        ),
        (
            r#"{"fences": null, "invariants": [], "scenarios": []}"#,
            "TypeError: 'NoneType' object is not iterable",
        ),
        (
            r#"{"fences": 5, "invariants": [], "scenarios": []}"#,
            "TypeError: 'int' object is not iterable",
        ),
        (
            r#"{"invariants": [[1]], "scenarios": []}"#,
            "TypeError: list indices must be integers or slices, not str",
        ),
        (
            r#"{"invariants": [1.5], "scenarios": []}"#,
            "TypeError: 'float' object is not subscriptable",
        ),
        (
            r#"{"invariants": [{"id": "i-one"}], "scenarios": [{"id": {"a": 1}}]}"#,
            "TypeError: unhashable type: 'dict'",
        ),
        (
            r#"{"invariants": [7, {}], "scenarios": []}"#,
            "TypeError: 'int' object is not subscriptable",
        ),
        (
            r#"{"invariants": [{}, 7], "scenarios": []}"#,
            "KeyError: 'id'",
        ),
        (r#"{"fences": [{}], "invariants": [7]}"#, "KeyError: 'id'"),
        (
            r#"{"invariants": [{"id": [7]}], "scenarios": []}"#,
            "TypeError: unhashable type: 'list'",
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
    let sentence = "chaos/ledger.json gives the id 'a' to more than one row";
    assert_eq!(told(&refused), (INVALID, sentence.to_owned()));
    let numbers = Tree::new(
        r#"{"fences": [{"id": [1]}, {"id": true}], "invariants": [{"id": 1.0}, {"id": "b"}],
            "scenarios": [{"id": null}]}"#,
    );
    let refused =
        rows_of(&numbers.top, Section::Invariants, &Text::from("b")).expect_err("a shared id");
    let sentence = "chaos/ledger.json gives the id '1.0' to more than one row";
    assert_eq!(told(&refused), (INVALID, sentence.to_owned()));
    let single = Tree::new(
        r#"{"fences": [{"id": [1]}], "invariants": [{"id": 1.0}, {"id": "b"}],
            "scenarios": [{"id": null}]}"#,
    );
    assert!(rows_of(&single.top, Section::Invariants, &Text::from("b")).is_ok());
    for (ledger, section) in [
        (
            r#"{"invariants": {}, "scenarios": []}"#,
            Section::Invariants,
        ),
        (r#"{"invariants": [], "scenarios": ""}"#, Section::Scenarios),
    ] {
        let empty = Tree::new(ledger);
        let absent = rows_of(&empty.top, section, &Text::from("i-one")).expect_err("no row");
        let place = format!(
            "no row 'i-one' under {} in chaos/ledger.json",
            section.name()
        );
        assert_eq!(told(&absent), (INVALID, place), "{ledger}");
    }
    let fenceless =
        Tree::new(r#"{"fences": {}, "invariants": [{"id": "b"}, {"id": NaN}], "scenarios": ""}"#);
    assert!(rows_of(&fenceless.top, Section::Invariants, &Text::from("b")).is_ok());
    let nans = Tree::new(
        r#"{"fences": [{"id": NaN}, {"id": NaN}], "invariants": [{"id": "b"}, {"id": "nan"}],
            "scenarios": []}"#,
    );
    let refused = rows_of(&nans.top, Section::Invariants, &Text::from("b")).expect_err("two NaN");
    let sentence = "chaos/ledger.json gives the id 'nan' to more than one row";
    assert_eq!(told(&refused), (INVALID, sentence.to_owned()));
    let missing = Tree::new("{}");
    fs::remove_file(missing.top.join("chaos/ledger.json")).expect("the ledger leaves");
    let refused =
        rows_of(&missing.top, Section::Invariants, &Text::from("b")).expect_err("no ledger");
    let class = format!("{head}FileNotFoundError: ");
    assert!(told(&refused).1.starts_with(&class), "{refused:?}");
    fs::create_dir(missing.top.join("chaos/ledger.json")).expect("a directory");
    let refused =
        rows_of(&missing.top, Section::Invariants, &Text::from("b")).expect_err("a directory");
    let words = format!("{head}IsADirectoryError: [Errno 21] Is a directory: 3");
    assert_eq!(told(&refused), (INVALID, words));
}

#[test]
fn a_start_that_is_no_judgement_exits_2_with_its_lines_and_decides_nothing() {
    let tree = Tree::sound();
    let mut family = Fixed::new(Section::Invariants, HELD, "d");
    let usage = "start the judge as the-judge <row-id> --evidence DIR [--receipt FILE]\n";
    let block = "usage: the-judge --evidence EVIDENCE [--receipt RECEIPT] row\n";
    let starts: [(&[&str], &str); 6] = [
        (&[], "the following arguments are required: row, --evidence"),
        (
            &["i-one"],
            "the following arguments are required: --evidence",
        ),
        (
            &["--evidence", "x"],
            "the following arguments are required: row",
        ),
        (
            &["i-one", "--evidence"],
            "argument --evidence: expected one argument",
        ),
        (
            &["i-one", "i-two", "--evidence", "x"],
            "unrecognized arguments: i-two",
        ),
        (
            &["i-one", "--evid", "x"],
            "the following arguments are required: --evidence",
        ),
    ];
    for (words, error) in starts {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        let lines = format!("{block}the-judge: error: {error}\n{usage}");
        assert_eq!(
            tree.started(&mut family, &args),
            (2, String::new(), lines),
            "{words:?}"
        );
    }
    let help: Vec<OsString> = ["i-one", "--evidence", "x", "--help"]
        .map(Into::into)
        .into();
    assert_eq!(
        tree.started(&mut family, &help),
        (
            2,
            String::new(),
            format!("{block}the-judge: error: unrecognized arguments: --help\n{usage}")
        )
    );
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
    let nowhere = tree.run.beside("nowhere");
    let receipt = tree.receipt("nowhere.json");
    let unnamed: Vec<OsString> = vec![
        "i-one".into(),
        "--evidence".into(),
        nowhere.clone().into(),
        "--receipt".into(),
        receipt.clone().into(),
    ];
    let (exit, out, err) = tree.started(&mut family, &unnamed);
    let shown = Text::from_os(nowhere.as_os_str()).repr();
    let line = format!(
        "i-one: refused the evidence path: FileNotFoundError: [Errno 2] No such file or directory: \
         {shown}\n"
    );
    assert_eq!((exit, out.as_str(), err), (2, "", line));
    assert_eq!(family.decided, 0);
    assert!(!receipt.exists(), "a refused evidence path gets no receipt");
    fs::create_dir(&nowhere).expect("the evidence directory stands");
    let (exit, out, err) = tree.started(&mut family, &unnamed);
    let line =
        "i-one: incomplete: the run wrote no run.json, so it stopped before campaign started\n";
    assert_eq!((exit, out.as_str(), err.as_str()), (3, line, ""));
    assert!(
        receipt.exists(),
        "a directory with no record keeps its receipt"
    );
    let file = tree.run.beside("a-file");
    fs::write(&file, b"").expect("a file stands at the evidence path");
    let filed = tree.receipt("a-file.json");
    let named: Vec<OsString> = vec![
        "i-one".into(),
        "--evidence".into(),
        file.into(),
        "--receipt".into(),
        filed.clone().into(),
    ];
    let (exit, out, err) = tree.started(&mut family, &named);
    let line = "i-one: invalid: the evidence directory is no directory of its own, or is a link: \
                NotADirectoryError\n";
    assert_eq!((exit, out.as_str(), err.as_str()), (2, line, ""));
    assert!(
        filed.exists(),
        "a path that names a file keeps its verdict's receipt"
    );
    let exit = judge(
        &tree.start(),
        &args,
        &mut family,
        &mut Vec::new(),
        &mut Closed,
    );
    assert_eq!((exit, family.decided), (2, 0));
}

/// A standard stream the process started without: each write fails with `EBADF`.
struct Absent;

impl Write for Absent {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(libc::EBADF))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Under Python 3.9.25, `chaos/judges/core/validity.py` started without arguments gave each exit
/// and output pattern in `states`. The expected text substitutes `the-judge` for the script name
/// and invocation. The stream cases cover standard output and standard error open, closed at the
/// start, and a pipe whose reading end is closed.
#[test]
fn a_refused_command_line_writes_its_usage_through_the_streams_as_the_script_s_reader_does() {
    #[derive(Clone, Copy, Debug)]
    enum Stream {
        Open,
        Closed,
        Broken,
    }
    use Stream::{Broken, Closed as Shut, Open};
    let tree = Tree::sound();
    let block = "usage: the-judge --evidence EVIDENCE [--receipt RECEIPT] row\n";
    let whole = format!(
        "{block}the-judge: error: the following arguments are required: row, --evidence\nstart \
         the judge as the-judge <row-id> --evidence DIR [--receipt FILE]\n"
    );
    let states: [(Stream, Stream, u8, &str, &str); 8] = [
        (Open, Open, 2, "", &whole),
        (Open, Shut, 2, block, ""),
        (Shut, Open, 2, "", &whole),
        (Shut, Shut, 2, "", ""),
        (Open, Broken, 120, "", ""),
        (Broken, Open, 2, "", &whole),
        (Broken, Shut, 120, "", ""),
        (Shut, Broken, 120, "", ""),
    ];
    for (out, err, exit, printed, warned) in states {
        let mut family = Fixed::new(Section::Invariants, HELD, "d");
        let (mut taken, mut said) = (Vec::new(), Vec::new());
        let (mut absent, mut broken) = (Absent, Closed);
        let (mut other_absent, mut other_broken) = (Absent, Closed);
        let out_stream: &mut dyn Write = match out {
            Open => &mut taken,
            Shut => &mut absent,
            Broken => &mut broken,
        };
        let err_stream: &mut dyn Write = match err {
            Open => &mut said,
            Shut => &mut other_absent,
            Broken => &mut other_broken,
        };
        let gave = judge(&tree.start(), &[], &mut family, out_stream, err_stream);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
        assert_eq!(
            (gave, text(taken).as_str(), text(said).as_str()),
            (exit, printed, warned),
            "{out:?} {err:?}"
        );
        assert_eq!(family.decided, 0);
    }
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
    tree.run.write("extra.json", b"{}");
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
    let record = fs::read(tree.run.directory().join("run.json")).expect("the record");
    let digests = format!(
        r#"{{"extra.json": "{}", "run.json": "{}"}}"#,
        crate::python::hexdigest(b"{}"),
        crate::python::hexdigest(&record)
    );
    assert_eq!(member("evidence"), Value::Object(object(&digests)));
    let rows = format!(
        r#"{{"i-one": "{}", "s-one": "{}"}}"#,
        row_digest(&object(r#"{"id": "i-one", "kind": "k"}"#)),
        row_digest(&scenario())
    );
    assert_eq!(member("rows"), Value::Object(object(&rows)));
    let run = receipt.get("run").expect("a run");
    let of_run = |name: &str| super::super::values::member(run, name).clone();
    assert_eq!(of_run("run_id"), Value::String(Text::from("r-one")));
    let started = Value::String(Text::from("2026-11-20T22:58:00Z"));
    assert_eq!(of_run("started"), started);
    assert!(stamp(&of_run("judged")), "{run:?}");
    let tool = format!("the-judge {}", env!("CARGO_PKG_VERSION"));
    assert_eq!(of_run("interpreter"), Value::String(Text::from(tool)));
    assert_eq!(family.decided, 1);
    let unreceipted = tree.judge(&mut family, "i-one", None);
    assert_eq!(unreceipted, (1, line.to_owned(), String::new()));
    let mut args: Vec<OsString> = vec![
        "i-one".into(),
        "--evidence".into(),
        tree.run.directory().into(),
    ];
    args.extend(["--receipt".into(), OsString::new()]);
    let unnamed = tree.started(&mut family, &args);
    assert_eq!(unnamed, (1, line.to_owned(), String::new()));
    let files = fs::read_dir(tree.top.join("chaos/receipts/r-one")).expect("the receipts");
    assert_eq!(files.count(), 1);
}

#[test]
fn a_family_s_scope_ends_every_detail_and_its_key_joins_a_receipt_that_is_not_invalid() {
    let tree = Tree::sound();
    let mut family = Fixed::new(Section::Scenarios, INCOMPLETE, "short");
    family.scope = Some("The scope.");
    family.key = object(r#"{"figure": [1]}"#);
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
    let text = |text: &str| Value::String(Text::from(text));
    assert_eq!(member("detail"), text("short; The scope."));
    assert_eq!(member("outcome"), text("incomplete"));
    assert_eq!(member("row"), text("s-one"));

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

    let stopped = Tree::sound();
    fs::remove_file(stopped.run.directory().join("run.json")).expect("the record leaves");
    stopped
        .run
        .write_record(&stopped.run.record_with(r#"{"complete": false}"#));
    let decided = family.decided;
    let (exit, _, _) = stopped.judge(&mut family, "s-one", Some("stopped.json"));
    assert_eq!((exit, family.decided), (3, decided));
    let receipt = read_receipt(&stopped, "stopped.json");
    let key = receipt.get("key").expect("a key");
    assert_eq!(super::super::values::member(key, "figure"), &Value::Null);

    let unopened = Tree::sound();
    fs::remove_file(unopened.run.directory().join("run.json")).expect("the record leaves");
    let (exit, out, _) = unopened.judge(&mut family, "s-one", Some("unopened.json"));
    let line = "s-one: incomplete: the run wrote no run.json, so it stopped before campaign started; \
                The scope.\n";
    assert_eq!((exit, out.as_str(), family.decided), (3, line, decided));
    let receipt = read_receipt(&unopened, "unopened.json");
    let key = receipt.get("key").expect("a key");
    assert_eq!(super::super::values::member(key, "figure"), &Value::Null);
}

#[test]
fn a_family_key_that_names_a_member_the_receipt_writes_is_a_judge_fault() {
    let tree = Tree::sound();
    let text = |text: &str| Value::String(Text::from(text));
    let codes = [HELD, BROKEN, INCOMPLETE];
    for (at, own) in super::super::receipt::KEY.into_iter().enumerate() {
        let mut family = Fixed::new(Section::Scenarios, codes[at % codes.len()], "d");
        family.scope = Some("The scope.");
        family.key = object(&format!(r#"{{"figure": [1], "{own}": "replaced"}}"#));
        let name = format!("{own}.json");
        let detail = format!(
            "judge fault: the family's key names '{own}', a member the receipt writes itself; The \
             scope."
        );
        let line = format!("s-one: invalid: {detail}\n");
        let judged = tree.judge(&mut family, "s-one", Some(&name));
        assert_eq!(judged, (2, line.clone(), String::new()), "{own}");
        let receipt = read_receipt(&tree, &name);
        let key = receipt.get("key").expect("a key");
        let member = |name: &str| super::super::values::member(key, name).clone();
        assert_eq!(member("figure"), Value::Null, "{own}");
        assert_eq!(member("outcome"), text("invalid"), "{own}");
        assert_eq!(member("detail"), text(&detail), "{own}");
        assert_ne!(member(own), text("replaced"), "{own}");
        let members = super::super::values::object(key).map(Object::len);
        assert_eq!(members, Some(super::super::receipt::KEY.len()), "{own}");
        let unreceipted = tree.judge(&mut family, "s-one", None);
        assert_eq!(unreceipted, (2, line, String::new()), "{own}");
        assert_eq!(family.decided, 2, "{own}");
    }
    let mut family = Fixed::new(Section::Scenarios, HELD, "d");
    family.key = object(r#"{"figure": [1], "rows": 1, "judge": 2}"#);
    let (exit, out, _) = tree.judge(&mut family, "s-one", Some("two.json"));
    let line = "s-one: invalid: judge fault: the family's key names 'rows', a member the receipt writes \
                itself\n";
    assert_eq!((exit, out.as_str()), (2, line));
    let receipt = read_receipt(&tree, "two.json");
    let key = receipt.get("key").expect("a key");
    assert_eq!(super::super::values::member(key, "figure"), &Value::Null);
    let members = super::super::values::object(key).map(Object::len);
    assert_eq!(members, Some(super::super::receipt::KEY.len()));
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
            "i-one: invalid: judge fault: TypeError: unhashable type: 'list'\n",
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
    fs::remove_file(tree.run.directory().join("run.json")).expect("the record leaves");
    tree.run
        .write_record(&tree.run.record_with(r#"{"scenario": "s-nine"}"#));
    let (exit, out, _) = tree.judge(&mut family, "i-one", None);
    assert_eq!((exit, out.as_str(), family.decided), (2, line, 0));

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
    /// A family that replaces an evidence file by a directory while it decides, and gives a key.
    struct Replacing(PathBuf, Object);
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
        fn key(&self) -> Object {
            self.1.clone()
        }
        fn scope(&self) -> Option<&'static str> {
            Some("The scope.")
        }
    }
    late.run.write("extra.json", b"{}");
    let mut family = Replacing(late.run.directory().join("extra.json"), Object::new());
    let (exit, out, _) = late.judge(&mut family, "i-one", Some("i-one.json"));
    let unread = |descriptor: usize| {
        format!(
            "an evidence file could not be read for the receipt's digest: [Errno 21] Is a \
             directory: {descriptor}; The scope."
        )
    };
    let detail = unread(5);
    let detail = detail.as_str();
    assert_eq!((exit, out), (3, format!("i-one: incomplete: {detail}\n")));
    let receipt = read_receipt(&late, "i-one.json");
    let key = receipt.get("key").expect("a key");
    let member = |name: &str| super::super::values::member(key, name).clone();
    assert_eq!(member("detail"), Value::String(Text::from(detail)));
    assert_eq!(member("outcome"), Value::String(Text::from("incomplete")));
    let record = fs::read(late.run.directory().join("run.json")).expect("the record");
    let digests = format!(r#"{{"run.json": "{}"}}"#, crate::python::hexdigest(&record));
    assert_eq!(member("evidence"), Value::Object(object(&digests)));
    for receipt in [Some("i-one.json"), None] {
        let refused = Tree::sound();
        refused.run.write("extra.json", b"{}");
        let extra = refused.run.directory().join("extra.json");
        let key = object(r#"{"figure": [1], "detail": "replaced"}"#);
        let (exit, out, _) = refused.judge(&mut Replacing(extra, key), "i-one", receipt);
        let detail = unread(4 + usize::from(receipt.is_some()));
        let detail = detail.as_str();
        assert_eq!((exit, out), (3, format!("i-one: incomplete: {detail}\n")));
        if let Some(name) = receipt {
            let written = read_receipt(&refused, name);
            let key = written.get("key").expect("a key");
            let member = |name: &str| super::super::values::member(key, name).clone();
            assert_eq!(member("detail"), Value::String(Text::from(detail)));
            assert_eq!(member("outcome"), Value::String(Text::from("incomplete")));
            assert_eq!(member("evidence"), Value::Object(object(&digests)));
            assert_eq!(member("figure"), Value::Null);
        }
    }
}

#[test]
fn a_receipt_goes_into_the_directory_that_was_opened_for_it() {
    let tree = Tree::sound();
    /// A family that moves the receipt directory away and leaves a link to another directory under
    /// its name while it decides.
    struct Moving(PathBuf);
    impl Family for Moving {
        fn section(&self) -> Section {
            Section::Invariants
        }
        fn decide(
            &mut self,
            _: &Object,
            _: &Object,
            _: &mut Evidence,
        ) -> Result<(Code, Text), Verdict> {
            fs::rename(self.0.join("r-one"), self.0.join("moved")).expect("the directory moves");
            fs::create_dir(self.0.join("other")).expect("another directory");
            std::os::unix::fs::symlink("other", self.0.join("r-one")).expect("a link");
            Ok((HELD, Text::from("held")))
        }
    }
    let receipts = tree.top.join("chaos/receipts");
    let mut family = Moving(receipts.clone());
    let (exit, _, err) = tree.judge(&mut family, "i-one", Some("i-one.json"));
    assert_eq!((exit, err.as_str()), (0, ""));
    assert!(receipts.join("moved/i-one.json").is_file());
    let other = fs::read_dir(receipts.join("other")).expect("the other directory");
    assert_eq!(other.count(), 0);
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

/// A writer that takes every write and refuses the flush.
struct Unflushed;

impl Write for Unflushed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::ErrorKind::BrokenPipe.into())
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

    let start = tree.start();
    let args: Vec<OsString> = vec![
        "i-one".into(),
        "--evidence".into(),
        tree.run.directory().into(),
        "--receipt".into(),
        tree.receipt("unprinted.json").into(),
    ];
    let line = "i-one: cannot report the verdict: BrokenPipeError\n";
    let mut err = Vec::new();
    let exit = judge(&start, &args, &mut family, &mut Closed, &mut err);
    assert_eq!(
        (exit, String::from_utf8(err).expect("UTF-8").as_str()),
        (2, line)
    );
    assert!(!tree.receipt("unprinted.json").exists());
    let mut err = Vec::new();
    let exit = judge(&start, &args, &mut family, &mut Unflushed, &mut err);
    assert_eq!(
        (exit, String::from_utf8(err).expect("UTF-8").as_str()),
        (2, line)
    );
    assert!(!tree.receipt("unprinted.json").exists());
    assert_eq!(
        judge(&start, &args[..3], &mut family, &mut Unflushed, &mut Closed),
        2
    );
    let mut out = Vec::new();
    assert_eq!(judge(&start, &args, &mut family, &mut out, &mut Closed), 0);
    assert!(tree.receipt("unprinted.json").is_file());
}

/// Python 3.9.25 (`python3 -I -B`) runs `chaos/judges/core/validity.py` to produce the expected
/// diagnostics. The string `"5"` misses the numeric `id` 5; the numeric, boolean, and null
/// `scenario` values each match a ledger `id`.
#[test]
fn a_scenario_that_equals_a_row_id_of_another_type_finds_the_row_and_no_receipt_sorts_it() {
    let ledger = r#"{"invariants": [{"id": "i-one"}],
                    "scenarios": [{"id": 5}, {"id": true}, {"id": null}]}"#;
    for named in ["5", "5.0", "1", "true", "null"] {
        let tree = Tree::new(ledger);
        let changed = format!(r#"{{"scenario": {named}}}"#);
        tree.run.write_record(&tree.run.record_with(&changed));
        let mut family = Fixed::new(Section::Invariants, HELD, "d");
        let (exit, out, err) = tree.judge(&mut family, "i-one", None);
        let line = "i-one: invalid: run.json lacks its scenario\n";
        assert_eq!((exit, out.as_str(), err.as_str()), (2, line, ""), "{named}");
        let (exit, out, err) = tree.judge(&mut family, "i-one", Some("new.json"));
        let line = "i-one: cannot report the verdict: TypeError\n";
        assert_eq!((exit, out.as_str(), err.as_str()), (2, "", line), "{named}");
        assert!(!tree.receipt("new.json").exists(), "{named}");
        assert_eq!(family.decided, 0);
    }
    let tree = Tree::new(ledger);
    tree.run
        .write_record(&tree.run.record_with(r#"{"scenario": "5"}"#));
    let mut family = Fixed::new(Section::Invariants, HELD, "d");
    let (exit, out, err) = tree.judge(&mut family, "i-one", Some("new.json"));
    let line = "i-one: invalid: run.json names scenario '5', which the ledger lacks\n";
    assert_eq!((exit, out.as_str(), err.as_str()), (2, line, ""));
    assert!(tree.receipt("new.json").is_file());
}

/// `chaos/judges/core/validity.py` produces the expected usage blocks under each program name, with
/// `COLUMNS` unset and with `COLUMNS=60`.
#[test]
fn the_usage_block_wraps_as_the_script_s_parser_wraps_it() {
    let recorded = [
        (
            "chaos-judge-ordering-validity",
            78,
            "usage: chaos-judge-ordering-validity --evidence EVIDENCE [--receipt RECEIPT]\n\
             \x20                                    row\n",
        ),
        (
            "chaos-judge-ordering-validity",
            58,
            "usage: chaos-judge-ordering-validity --evidence EVIDENCE\n\
             \x20                                    [--receipt RECEIPT]\n\
             \x20                                    row\n",
        ),
        (
            "chaos-judge-reach-validity",
            78,
            "usage: chaos-judge-reach-validity --evidence EVIDENCE [--receipt RECEIPT] row\n",
        ),
        (
            "chaos-judge-reach-validity",
            58,
            "usage: chaos-judge-reach-validity --evidence EVIDENCE\n\
             \x20                                 [--receipt RECEIPT]\n\
             \x20                                 row\n",
        ),
        (
            "a-judge-whose-name-runs-past-three-quarters-of-the-width",
            78,
            "usage: a-judge-whose-name-runs-past-three-quarters-of-the-width\n\
             \x20      --evidence EVIDENCE [--receipt RECEIPT] row\n",
        ),
        (
            "a-judge-whose-name-runs-past-three-quarters-of-the-width",
            58,
            "usage: a-judge-whose-name-runs-past-three-quarters-of-the-width\n\
             \x20      --evidence EVIDENCE [--receipt RECEIPT] row\n",
        ),
    ];
    for (tool, width, block) in recorded {
        assert_eq!(super::usage(tool, width), block, "{tool} at {width}");
    }
}

/// Python 3.9.25 (`python3 -I -B`) runs `chaos/judges/core/validity.py` to produce the expected
/// lines: its parser reads an attached value of two dashes as an empty list and keeps the line
/// feeds of an unrecognized argument.
#[test]
fn an_attached_value_of_two_dashes_and_an_argument_that_ends_in_line_feeds_read_as_the_script_reads()
 {
    let tree = Tree::sound();
    let mut family = Fixed::new(Section::Invariants, HELD, "d");
    let args: Vec<OsString> = vec!["i-one".into(), "--evidence=--".into()];
    let fault = "i-one: invalid: judge fault: TypeError: expected str, bytes or os.PathLike object, \
                 not list\n";
    assert_eq!(
        tree.started(&mut family, &args),
        (2, fault.to_owned(), String::new())
    );
    let evidence: OsString = tree.run.directory().into();
    let args = vec![
        "i-one".into(),
        "--evidence".into(),
        evidence.clone(),
        "--receipt=--".into(),
    ];
    assert_eq!(
        tree.started(&mut family, &args),
        (0, "i-one: held: d\n".to_owned(), String::new())
    );
    let args = vec![
        "i-one".into(),
        "--evidence".into(),
        evidence,
        "x\n\n".into(),
    ];
    let lines = "usage: the-judge --evidence EVIDENCE [--receipt RECEIPT] row\n\
                 the-judge: error: unrecognized arguments: x\n\n\n\
                 start the judge as the-judge <row-id> --evidence DIR [--receipt FILE]\n";
    assert_eq!(
        tree.started(&mut family, &args),
        (2, String::new(), lines.to_owned())
    );
}

/// One harness writes `restored` for every scenario, so the scenario rows of the checkout's ledger
/// hold one restoration text.
#[test]
fn the_contract_s_scenario_rows_state_one_restoration() {
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let first = Text::from("ks-upload-no-fault");
    let (_, scenarios) = rows_of(&top, Section::Scenarios, &first).expect("the ledger reads");
    assert!(scenarios.len() >= 2, "{} scenario rows", scenarios.len());
    let texts: std::collections::BTreeSet<String> = scenarios
        .iter()
        .map(|row| crate::json::line(row.get("restoration").expect("a restoration")))
        .collect();
    assert_eq!(texts.len(), 1, "{texts:?}");
}

/// A plant, the receipt the judge is started with, and the exit, the standard output and the
/// standard error the script gave.
type Plant<'a> = (
    &'a dyn Fn(&Tree) -> bool,
    Option<&'a str>,
    u8,
    String,
    String,
);

/// Python 3.9.25 (`python3 -I -B`) runs `chaos/judges/core/validity.py` on the same plants to
/// produce the expected classes and words. When the process can open mode-0 paths, the test runs
/// the judge but skips result checks for the plants of that mode.
#[test]
fn evidence_and_a_receipt_path_the_system_refuses_give_the_script_s_class_and_words() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    let closed = |path: &std::path::Path| {
        fs::set_permissions(path, fs::Permissions::from_mode(0o0)).expect("mode 0");
        fs::File::open(path).is_err()
    };
    let judged = |plant: &dyn Fn(&Tree) -> bool, receipt: Option<&str>| {
        let tree = Tree::sound();
        let planted = plant(&tree);
        let mut family = Fixed::new(Section::Invariants, HELD, "d");
        let (exit, out, err) = tree.judge(&mut family, "i-one", receipt);
        let open = fs::Permissions::from_mode(0o755);
        fs::set_permissions(tree.run.directory(), open).expect("the directory opens again");
        planted.then_some((exit, out, err))
    };
    let unread = "i-one: incomplete: an evidence file could not be read for the receipt's digest: ";
    let no_directory =
        "i-one: invalid: the evidence directory is no directory of its own, or is a link: ";
    let refused = "i-one: refused the receipt path: ";
    let plants: [Plant<'_>; 8] = [
        (
            &|tree| {
                tree.run.write("extra.bin", b"x");
                closed(&tree.run.directory().join("extra.bin"))
            },
            None,
            3,
            format!("{unread}[Errno 13] Permission denied: 'extra.bin'\n"),
            String::new(),
        ),
        (
            &|tree| {
                tree.run.write("extra-\u{e0080}.bin", b"x");
                closed(&tree.run.directory().join("extra-\u{e0080}.bin"))
            },
            None,
            3,
            format!("{unread}[Errno 13] Permission denied: 'extra-\\U000e0080.bin'\n"),
            String::new(),
        ),
        (
            &|tree| closed(&tree.run.directory().join("run.json")),
            None,
            2,
            "i-one: invalid: run.json is unreadable: PermissionError: [Errno 13] Permission denied: \
             'run.json'\n"
                .to_owned(),
            String::new(),
        ),
        (
            &|tree| {
                fs::create_dir(tree.run.directory().join("sub-\u{e0080}")).expect("a directory");
                true
            },
            None,
            2,
            "i-one: invalid: the evidence directory holds 'sub-\\U000e0080', which is no regular \
             file\n"
                .to_owned(),
            String::new(),
        ),
        (
            &|tree| closed(&tree.run.directory()),
            None,
            2,
            format!("{no_directory}PermissionError\n"),
            String::new(),
        ),
        (
            &|tree| {
                let moved = tree.run.beside("elsewhere");
                fs::rename(tree.run.directory(), &moved).expect("the directory moves");
                symlink(&moved, tree.run.directory()).expect("a link in its place");
                true
            },
            None,
            2,
            format!("{no_directory}NotADirectoryError\n"),
            String::new(),
        ),
        (
            &|tree| fs::write(tree.receipt("taken"), b"").is_ok(),
            Some("taken/new.json"),
            2,
            String::new(),
            format!("{refused}NotADirectoryError: [Errno 20] Not a directory: 'taken'\n"),
        ),
        (
            &|_| true,
            Some("absent/deeper/new.json"),
            2,
            String::new(),
            format!("{refused}FileNotFoundError: [Errno 2] No such file or directory: 'absent'\n"),
        ),
    ];
    for (at, (plant, receipt, exit, out, err)) in plants.into_iter().enumerate() {
        if let Some(gave) = judged(plant, receipt) {
            assert_eq!(gave, (exit, out, err), "plant {at}");
        }
    }
}

#[test]
fn the_judges_digest_of_the_judged_tree_is_checked_at_the_start_and_behind_the_decision() {
    use std::cell::Cell;
    let compiled = crate::judges::digest("chaos_judges").expect("the build's digest");
    let judged = |digests: &[Result<&str, &'static str>], receipt: &str| {
        let tree = Tree::sound();
        let mut family = Fixed::new(Section::Invariants, HELD, "d");
        let calls = Cell::new(0);
        let hashed = || {
            let at = calls.replace(calls.get() + 1);
            digests[at].map(str::to_owned).map_err(|class| Unhashed {
                class,
                words: Text::from("[Errno 13] Permission denied: 'judge.rs'"),
            })
        };
        let args: Vec<OsString> = vec![
            "i-one".into(),
            "--evidence".into(),
            tree.run.directory().into(),
            "--receipt".into(),
            tree.receipt(receipt).into(),
        ];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let start = tree.start();
        let exit = super::judge_hashed(&start, &args, &mut family, &mut out, &mut err, &hashed);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
        let filed = fs::read_to_string(tree.receipt(receipt)).ok();
        (exit, text(out), text(err), filed, calls.get())
    };

    let (exit, out, err, filed, calls) = judged(&[Err("PermissionError")], "a.json");
    let line = "i-one: cannot read the judge: PermissionError: [Errno 13] Permission denied: \
                'judge.rs'\n";
    assert_eq!((exit, out.as_str(), err.as_str()), (2, "", line));
    assert_eq!((filed, calls), (None, 1));

    let (exit, out, err, filed, calls) = judged(&[Ok(compiled), Ok(compiled)], "b.json");
    assert_eq!(
        (exit, out.as_str(), err.as_str()),
        (0, "i-one: held: d\n", "")
    );
    assert!(filed.expect("a receipt").contains(compiled));
    assert_eq!(calls, 2);

    let other = "0".repeat(64);
    let (exit, out, err, filed, calls) = judged(&[Ok(&other)], "c.json");
    let line = "i-one: cannot read the judge: ValueError: the judge was not built from the sources \
                its tree holds\n";
    assert_eq!((exit, out.as_str(), err.as_str()), (2, "", line));
    assert_eq!((filed, calls), (None, 1));

    let (exit, out, err, filed, _) = judged(&[Ok(compiled), Ok(&other)], "d.json");
    let line = "i-one: invalid: a judge file changed while the judge ran\n";
    assert_eq!((exit, out.as_str(), err.as_str()), (2, line, ""));
    let filed = filed.expect("a receipt");
    assert!(filed.contains("a judge file changed while the judge ran"));
    assert!(filed.contains(compiled));

    let (exit, out, err, filed, _) = judged(&[Ok(compiled), Err("PermissionError")], "e.json");
    let line = "i-one: cannot report the verdict: PermissionError\n";
    assert_eq!((exit, out.as_str(), err.as_str()), (2, "", line));
    assert_eq!(filed, None);

    // Under Python 3.9.25, `chaos/judges/core/validity.py` whose `sources` raised `MemoryError`
    // at the start ended with its interpreter's traceback, whose last line is `MemoryError`,
    // exit 1, no verdict line and no receipt. When `sources` raised `MemoryError`
    // after the decision, the script wrote `<row>: cannot report the verdict: MemoryError` on
    // standard error, no verdict line and no receipt, and exited 2.
    let (exit, out, err, filed, calls) = judged(&[Err("MemoryError")], "f.json");
    let traceback = "Traceback (most recent call last):\nMemoryError\n";
    assert_eq!((exit, out.as_str(), err.as_str()), (1, "", traceback));
    assert_eq!((filed, calls), (None, 1));
    let (exit, out, err, filed, _) = judged(&[Ok(compiled), Err("MemoryError")], "g.json");
    let line = "i-one: cannot report the verdict: MemoryError\n";
    assert_eq!((exit, out.as_str(), err.as_str()), (2, "", line));
    assert_eq!(filed, None);
}

/// Under Python 3.9.25 with an address space limit that refused the 2^22 + 1 bytes `sources`
/// requests to read a judge file at startup, `chaos/judges/core/validity.py` ended with its
/// interpreter's traceback, whose last line is `MemoryError`, and exit 1, with no verdict line
/// and no receipt. The tool's hasher asks the same count for each source file of the checkout.
#[test]
fn a_refused_reservation_of_the_source_hasher_ends_the_start_as_the_script_s_traceback_ends() {
    let tree = Tree::sound();
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let start = Start {
        top: &top,
        tool: "the-judge",
    };
    let args: Vec<OsString> = vec![
        "i-one".into(),
        "--evidence".into(),
        tree.run.directory().into(),
        "--receipt".into(),
        tree.receipt("refused.json").into(),
    ];
    let judged = |limit: usize| {
        let mut family = Fixed::new(Section::Invariants, HELD, "d");
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = crate::heap::limited(limit, || {
            super::judge(&start, &args, &mut family, &mut out, &mut err)
        });
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
        (exit, text(out), text(err), family.decided)
    };
    let traceback = "Traceback (most recent call last):\nMemoryError\n";
    let refused = (1, String::new(), traceback.to_owned(), 0);
    assert_eq!(judged(1 << 22), refused);
    assert!(!tree.receipt("refused.json").exists());
    let (exit, out, err, _) = judged((1 << 22) + 1);
    assert_ne!((exit, err.as_str()), (1, traceback), "{out}");
    let plain = crate::heap::limited(1 << 22, || crate::judges::tree_digest("chaos_judges", &top));
    let compiled = crate::judges::digest("chaos_judges").expect("the build's digest");
    assert_eq!(plain.ok().as_deref(), Some(compiled));
}

/// A family that writes each call of its `decide` and its `scope` to a shared log.
struct Logged<'a> {
    inner: Fixed,
    log: &'a std::cell::RefCell<Vec<String>>,
}

impl Family for Logged<'_> {
    fn section(&self) -> Section {
        self.inner.section()
    }

    fn decide(
        &mut self,
        row: &Object,
        scenario: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        self.log.borrow_mut().push("decide".to_owned());
        self.inner.decide(row, scenario, evidence)
    }

    fn key(&self) -> Object {
        self.inner.key()
    }

    fn scope(&self) -> Option<&'static str> {
        self.log.borrow_mut().push("scope".to_owned());
        Some("the scope")
    }
}

/// Under Python 3.9.25, `chaos/judges/core/validity.py` ends a `MemoryError` raised while it
/// hashes its sources or in the digest pass with a traceback and exit 1, one raised from the
/// ledger's read to the decision with the verdict line `judge fault: MemoryError: ` and exit 2,
/// and one raised while it writes the receipt or the verdict with
/// `<row>: cannot report the verdict: MemoryError` and exit 2, the created receipt removed. An
/// armed judgement passes its handler those results stage by stage; with a receipt asked, the
/// decision's stage is the script's result for a receipt it cannot write. A judgement through
/// `judge_within` passes no stage and calls `scope` after `decide` returns.
#[test]
fn an_armed_judgement_passes_each_stage_in_order_and_an_unarmed_one_passes_none() {
    const ROLE: &str = "KESTRIKE_JUDGE_STAGE_ORDER";
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().expect("test executable")),
            module_path!(),
            "an_armed_judgement_passes_each_stage_in_order_and_an_unarmed_one_passes_none",
            ROLE,
        );
        return;
    }
    let tree = Tree::sound();
    let start = Start {
        top: &tree.top,
        tool: "the-judge",
    };
    let compiled = crate::judges::digest("chaos_judges").expect("the build's digest");
    let hashed = || Ok(compiled.to_owned());
    let log = std::cell::RefCell::new(Vec::new());
    let run = |receipt: Option<&str>, armed: bool| {
        log.borrow_mut().clear();
        let mut args: Vec<OsString> = vec![
            "i-one".into(),
            "--evidence".into(),
            tree.run.directory().into(),
        ];
        if let Some(name) = receipt {
            args.extend(["--receipt".into(), tree.receipt(name).into()]);
        }
        let mut family = Logged {
            inner: Fixed::new(Section::Invariants, HELD, "d"),
            log: &log,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let record = |stage: super::Stage<'_>| {
            log.borrow_mut().push(match stage {
                super::Stage::Fault {
                    descriptor,
                    line,
                    exit,
                    ..
                } => format!("fault {descriptor} {exit} {line:?}"),
                super::Stage::Receipt {
                    descriptor,
                    line,
                    exit,
                    name,
                    ..
                } => format!(
                    "receipt {descriptor} {exit} {line:?} {}",
                    name.to_string_lossy()
                ),
                super::Stage::Created => "created".to_owned(),
                super::Stage::Settled => "settled".to_owned(),
            });
        };
        let arming: Option<&dyn Fn(super::Stage<'_>)> = if armed { Some(&record) } else { None };
        let (out, err): (&mut dyn Write, &mut dyn Write) = (&mut out, &mut err);
        let exit = super::judged(&start, &args, &mut family, out, err, &hashed, 78, arming);
        let logged = log.borrow().clone();
        let first = |word: &str| logged.iter().position(|entry| entry == word);
        let scope_first = first("scope") < first("decide");
        let stages: Vec<String> = logged
            .into_iter()
            .filter(|entry| entry != "scope")
            .collect();
        (exit, scope_first, stages)
    };
    let uncaught = "fault 2 1 \"Traceback (most recent call last):\\nMemoryError\\n\"".to_owned();
    let cannot = "2 2 \"i-one: cannot report the verdict: MemoryError\\n\"";
    let faulted = "fault 1 2 \"i-one: invalid: judge fault: MemoryError: ; the scope\\n\"";
    let decide = "decide".to_owned();
    let plain = vec![
        uncaught.clone(),
        faulted.to_owned(),
        decide.clone(),
        uncaught.clone(),
        format!("fault {cannot}"),
        "settled".to_owned(),
    ];
    assert_eq!(run(None, true), (0, true, plain));
    let filed = vec![
        uncaught.clone(),
        format!("fault {cannot}"),
        decide.clone(),
        uncaught,
        format!("fault {cannot}"),
        format!("receipt {cannot} armed.json"),
        "created".to_owned(),
        "settled".to_owned(),
    ];
    assert_eq!(run(Some("armed.json"), true), (0, false, filed));
    assert!(tree.receipt("armed.json").is_file());
    for receipt in [None, Some("unarmed.json")] {
        assert_eq!(run(receipt, false), (0, false, vec![decide.clone()]));
    }
}

/// Under Python 3.9.25, `chaos/judges/core/validity.py` beside a source file it cannot open
/// writes `<row>: cannot read the judge: PermissionError: [Errno 13] Permission denied:
/// 'extra.py'` on standard error, writes no verdict line and exits 2. The tool reads its sources
/// below `crates/kestrike-tools` of the judged tree, so a tree without them gives the same line
/// with the read error's class and message. The script reads its sources ahead of the receipt
/// path and the ledger, so the source-read error takes precedence over receipt-path and ledger
/// errors.
#[test]
fn a_tree_without_the_judge_s_sources_is_refused_before_the_ledger_is_read() {
    let tree = Tree::sound();
    fs::remove_file(tree.top.join("chaos/ledger.json")).expect("the ledger leaves");
    let mut family = Fixed::new(Section::Invariants, HELD, "d");
    let args: Vec<OsString> = vec![
        "i-one".into(),
        "--evidence".into(),
        tree.run.directory().into(),
        "--receipt".into(),
        tree.top.join("chaos/outside.json").into(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = super::judge(&tree.start(), &args, &mut family, &mut out, &mut err);
    let absent = Text::from_os(tree.top.join("crates").as_os_str()).repr();
    let line = format!(
        "i-one: cannot read the judge: FileNotFoundError: [Errno 2] No such file or directory: \
         {absent}\n"
    );
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
    assert_eq!((exit, text(out), text(err)), (2, String::new(), line));
    assert_eq!(family.decided, 0);
    assert!(!tree.top.join("chaos/outside.json").exists());

    fs::create_dir_all(tree.top.join("crates/kestrike-tools/src")).expect("the package");
    std::os::unix::fs::symlink("/", tree.top.join("crates/kestrike-tools/src/chaos_judges"))
        .expect("a link");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = super::judge(&tree.start(), &args, &mut family, &mut out, &mut err);
    let err = text(err);
    let head = "i-one: cannot read the judge: ValueError: ";
    assert!(
        err.starts_with(head) && err.ends_with("is a link or another entry\n"),
        "{err}"
    );
    assert_eq!((exit, text(out), family.decided), (2, String::new(), 0));
}

/// Under Python 3.9.25, `chaos/judges/core/validity.py` started without arguments wrote each
/// usage block of `SHAPES` for the value of `COLUMNS` and the columns of the terminal on its
/// standard output that the rows name; `set: None` means `COLUMNS` is unset, and
/// `terminal: None` means standard output is a pipe.
#[test]
fn the_usage_wraps_at_the_columns_the_script_s_reader_takes() {
    const SHAPES: [&str; 5] = [
        "usage: validity.py --evidence EVIDENCE [--receipt RECEIPT] row\n",
        "usage: validity.py --evidence EVIDENCE\n                   [--receipt RECEIPT]\n                   row\n",
        "usage: validity.py\n                   --evidence\n                   EVIDENCE\n                   [--receipt RECEIPT]\n                   row\n",
        "usage: validity.py\n       --evidence\n       EVIDENCE\n       [--receipt RECEIPT]\n       row\n",
        "usage: validity.py --evidence EVIDENCE [--receipt RECEIPT]\n                   row\n",
    ];
    let rows: [(Option<&str>, Option<u16>, usize); 56] = [
        (None, None, 0),
        (Some(""), None, 0),
        (Some("0"), None, 0),
        (Some("-5"), None, 0),
        (Some("40"), None, 1),
        (Some(" 40 "), None, 1),
        (Some("4_0"), None, 1),
        (Some("+40"), None, 1),
        (Some("040"), None, 1),
        (Some("\u{664}\u{660}"), None, 1),
        (Some("40.0"), None, 0),
        (Some("abc"), None, 0),
        (Some("0x28"), None, 0),
        (Some("1e2"), None, 0),
        (Some("30"), None, 2),
        (Some("20"), None, 3),
        (Some("12"), None, 3),
        (Some("3"), None, 3),
        (Some("1"), None, 3),
        (Some("62"), None, 4),
        (Some("63"), None, 4),
        (Some("64"), None, 0),
        (Some("99999999999999999999999"), None, 0),
        (Some("\t25\n"), None, 3),
        (Some("2_5"), None, 3),
        (Some("_25"), None, 0),
        (Some("25_"), None, 0),
        (Some("\u{ff14}\u{ff10}"), None, 1),
        (None, Some(40), 1),
        (Some(""), Some(40), 1),
        (Some("0"), Some(40), 1),
        (Some("-5"), Some(40), 1),
        (Some("abc"), Some(40), 1),
        (Some("30"), Some(40), 2),
        (Some(" 40 "), Some(40), 1),
        (None, Some(0), 3),
        (Some(""), Some(0), 3),
        (Some("0"), Some(0), 3),
        (Some("-5"), Some(0), 3),
        (Some("abc"), Some(0), 3),
        (Some("30"), Some(0), 2),
        (Some(" 40 "), Some(0), 1),
        (None, Some(120), 0),
        (Some(""), Some(120), 0),
        (Some("0"), Some(120), 0),
        (Some("-5"), Some(120), 0),
        (Some("abc"), Some(120), 0),
        (Some("30"), Some(120), 2),
        (Some(" 40 "), Some(120), 1),
        (None, Some(25), 3),
        (Some(""), Some(25), 3),
        (Some("0"), Some(25), 3),
        (Some("-5"), Some(25), 3),
        (Some("abc"), Some(25), 3),
        (Some("30"), Some(25), 2),
        (Some(" 40 "), Some(25), 1),
    ];
    for (set, terminal, shape) in rows {
        let width = super::columns(set.map(std::ffi::OsStr::new), terminal);
        let block = super::usage("validity.py", width);
        assert_eq!(block, SHAPES[shape], "{set:?} on {terminal:?}");
    }
}

#[test]
fn a_second_fallible_refusal_finishes_the_digest_pass_and_files_the_fault() {
    use crate::tools::chaos_validate_contract::{Refusing, fallible};
    use std::alloc::{GlobalAlloc, Layout};
    use std::cell::Cell;

    // The allocator's reserve belongs to the process. Run this allocation on its own.
    let thread = std::thread::current();
    let name = thread.name().expect("the name of the case");
    if !std::env::args().any(|arg| arg == "--exact") || !std::env::args().any(|arg| arg == name) {
        let child = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args(["--exact", name])
            .output()
            .expect("the isolated case starts");
        assert!(child.status.success(), "{child:?}");
        assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
        return;
    }

    struct Counted(Cell<usize>);
    // SAFETY: each operation forwards its arguments to the registered allocator. The count
    // saturates and allocates nothing.
    unsafe impl GlobalAlloc for Counted {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            self.0.set(self.0.get().saturating_add(1));
            unsafe { std::alloc::alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { std::alloc::dealloc(ptr, layout) }
        }
    }
    impl Family for Refusing<Counted> {
        fn section(&self) -> Section {
            Section::Invariants
        }
        fn decide(
            &mut self,
            _: &Object,
            _: &Object,
            _: &mut Evidence,
        ) -> Result<(Code, Text), Verdict> {
            // SAFETY: the layout is nonempty. The registered test allocator returns null for
            // each nonempty request under a limit of zero bytes.
            let block = crate::heap::limited(0, || {
                fallible(|| unsafe { self.alloc(Layout::new::<u64>()) })
            });
            assert!(block.is_null());
            Err(super::fault("MemoryError: "))
        }
    }
    let arming = |stage: super::Stage<'_>| {
        if let super::Stage::Fault {
            descriptor,
            line,
            exit,
            ..
        } = stage
        {
            crate::tools::chaos_validate_contract::arm_on(
                descriptor,
                Box::leak(line.into_boxed_str()),
                exit,
            );
        }
    };
    let mut family = Refusing(Counted(Cell::new(0)));
    let tree = Tree::sound();
    tree.run.write("unread.bin", b"evidence");
    let receipt = tree.receipt("fault.json");
    let args = [
        "i-one".into(),
        "--evidence".into(),
        tree.run.directory().into(),
        "--receipt".into(),
        receipt.clone().into(),
    ];
    let calls = Cell::new(0);
    let hashed = || {
        calls.set(calls.get() + 1);
        Ok(crate::judges::digest("chaos_judges")
            .expect("the build digest")
            .to_owned())
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = super::judged(
        &tree.start(),
        &args,
        &mut family,
        &mut out,
        &mut err,
        &hashed,
        78,
        Some(&arming),
    );
    crate::tools::chaos_validate_contract::disarm();
    assert_eq!((family.0.0.get(), calls.get(), exit), (2, 2, 2));
    assert_eq!(out, b"i-one: invalid: judge fault: MemoryError: \n");
    assert!(err.is_empty());
    let record = object(&fs::read_to_string(receipt).expect("the fault receipt"));
    let Some(Value::Object(key)) = record.get("key") else {
        panic!("receipt key")
    };
    assert_eq!(key.get("outcome"), Some(&Value::String("invalid".into())));
    assert_eq!(
        key.get("detail"),
        Some(&Value::String("judge fault: MemoryError: ".into()))
    );
    let Some(Value::Object(digests)) = key.get("evidence") else {
        panic!("evidence map")
    };
    let digest = crate::python::hexdigest(b"evidence");
    assert_eq!(
        digests.get("unread.bin"),
        Some(&Value::String(Text::from(digest.as_str())))
    );
}

struct Status {
    planted: Option<usize>,
    seen: (usize, [usize; 2]),
}

impl Family for Status {
    fn section(&self) -> Section {
        Section::Invariants
    }

    fn decide(
        &mut self,
        _: &Object,
        _: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        let reason = Text::new();
        let read = || {
            evidence
                .json("sweep-status.json", INVALID, &reason)
                .map(drop)
        };
        let (read, seen) = match self.planted {
            Some(size) => crate::heap::with_retries_refusing(size, read),
            None => crate::heap::with_real_retries(read),
        }
        .expect("the thread stands in no scope");
        self.seen = seen;
        read.map(|()| (HELD, Text::from("read")))
    }
}

#[test]
fn a_refused_place_for_an_open_container_keeps_the_verdict_of_an_armed_judge_with_a_receipt() {
    const ROLE: &str = "KESTRIKE_JUDGE_NESTING_RESERVE";
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().expect("test executable")),
            module_path!(),
            "a_refused_place_for_an_open_container_keeps_the_verdict_of_an_armed_judge_with_a_receipt",
            ROLE,
        );
        return;
    }
    crate::heap::limit_address_space(libc::RLIM_INFINITY);
    let arming = |stage: super::Stage<'_>| {
        if let super::Stage::Fault {
            descriptor,
            line,
            exit,
            ..
        } = stage
        {
            crate::tools::chaos_validate_contract::arm_on(
                descriptor,
                Box::leak(line.into_boxed_str()),
                exit,
            );
        }
    };
    let judged = |status: &str, planted: Option<usize>| {
        let tree = Tree::sound();
        tree.run.write("sweep-status.json", status.as_bytes());
        let receipt = tree.receipt("verdict.json");
        let args = [
            "i-one".into(),
            "--evidence".into(),
            tree.run.directory().into(),
            "--receipt".into(),
            receipt.clone().into(),
        ];
        let hashed = || {
            Ok(crate::judges::digest("chaos_judges")
                .expect("the build digest")
                .to_owned())
        };
        let mut family = Status {
            planted,
            seen: (0, [0; 2]),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = super::judged(
            &tree.start(),
            &args,
            &mut family,
            &mut out,
            &mut err,
            &hashed,
            78,
            Some(&arming),
        );
        crate::tools::chaos_validate_contract::disarm();
        let record = object(&fs::read_to_string(receipt).expect("the receipt"));
        let Some(Value::Object(key)) = record.get("key") else {
            panic!("receipt key")
        };
        let filed = [key.get("outcome").cloned(), key.get("detail").cloned()];
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the judge writes UTF-8");
        (exit, text(out), text(err), filed, family.seen)
    };
    let filed =
        |detail: &str| ["invalid", detail].map(|member| Some(Value::String(Text::from(member))));
    let deep = "[[[[[?]]]]]";
    let words = "sweep-status.json is unreadable: JSONDecodeError: Expecting value: line 1 \
                 column 6 (char 5)";
    let verdict = |seen| {
        let line = format!("i-one: invalid: {words}\n");
        (2, line, String::new(), filed(words), seen)
    };
    assert_eq!(judged(deep, None), verdict((0, [0; 2])), "no refusal");
    assert_eq!(
        judged(deep, Some(288)),
        verdict((1, [288, 0])),
        "the 288 bytes of four entries for the fourth open array refused once"
    );
    let named = format!(r#"{{"{}":?}}"#, "a".repeat(100));
    let fault = "judge fault: MemoryError: ";
    assert_eq!(
        judged(&named, Some(400)),
        (
            2,
            format!("i-one: invalid: {fault}\n"),
            String::new(),
            filed(fault),
            (2, [400, 400])
        ),
        "the 400 bytes of a name's code points refused twice"
    );
}

struct Planted {
    plants: [Option<crate::heap::Plant>; 2],
    seen: (usize, [usize; 2]),
}

impl Family for Planted {
    fn section(&self) -> Section {
        Section::Invariants
    }

    fn decide(
        &mut self,
        _: &Object,
        _: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        let reason = Text::new();
        let read = || {
            evidence
                .json("sweep-status.json", INVALID, &reason)
                .map(drop)
        };
        let (read, seen) = crate::heap::with_retries_planting(self.plants, read)
            .expect("the thread stands in no scope");
        self.seen = seen;
        read.map(|()| (HELD, Text::from("read")))
    }
}

type StatusJudged = (u8, String, String, [Option<Value>; 2], (usize, [usize; 2]));

fn status_judged(status: &str, plant: Option<crate::heap::Plant>) -> StatusJudged {
    let arming = |stage: super::Stage<'_>| {
        if let super::Stage::Fault {
            descriptor,
            line,
            exit,
            ..
        } = stage
        {
            crate::tools::chaos_validate_contract::arm_on(
                descriptor,
                Box::leak(line.into_boxed_str()),
                exit,
            );
        }
    };
    let tree = Tree::sound();
    tree.run.write("sweep-status.json", status.as_bytes());
    let receipt = tree.receipt("verdict.json");
    let args = [
        "i-one".into(),
        "--evidence".into(),
        tree.run.directory().into(),
        "--receipt".into(),
        receipt.clone().into(),
    ];
    let hashed = || {
        Ok(crate::judges::digest("chaos_judges")
            .expect("the build digest")
            .to_owned())
    };
    let mut family = Planted {
        plants: [plant, None],
        seen: (0, [0; 2]),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = super::judged(
        &tree.start(),
        &args,
        &mut family,
        &mut out,
        &mut err,
        &hashed,
        78,
        Some(&arming),
    );
    crate::tools::chaos_validate_contract::disarm();
    let record = object(&fs::read_to_string(receipt).expect("the receipt"));
    let Some(Value::Object(key)) = record.get("key") else {
        panic!("receipt key")
    };
    let filed = [key.get("outcome").cloned(), key.get("detail").cloned()];
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the judge writes UTF-8");
    (exit, text(out), text(err), filed, family.seen)
}

fn status_filed(detail: &str, seen: (usize, [usize; 2])) -> StatusJudged {
    let filed = ["invalid", detail].map(|member| Some(Value::String(Text::from(member))));
    let line = format!("i-one: invalid: {detail}\n");
    (2, line, String::new(), filed, seen)
}

const STATUS_FAULT: &str = "judge fault: MemoryError: ";

#[test]
fn a_name_refused_once_and_granted_behind_the_release_files_the_judge_fault() {
    const ROLE: &str = "KESTRIKE_JUDGE_GRANTED_RETRY";
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().expect("test executable")),
            module_path!(),
            "a_name_refused_once_and_granted_behind_the_release_files_the_judge_fault",
            ROLE,
        );
        return;
    }
    crate::heap::limit_address_space(libc::RLIM_INFINITY);
    let once = Some(crate::heap::Plant { size: 400, left: 1 });
    let named = format!(r#"{{"{}":?}}"#, "a".repeat(100));
    assert_eq!(
        status_judged(&named, once),
        status_filed(STATUS_FAULT, (1, [400, 0])),
        "the 400 bytes of a name's code points refused once and granted behind the reserve's \
         release, ahead of the syntax error the scan then reads"
    );
}

#[test]
fn a_refused_place_under_an_address_space_limit_files_the_judge_fault_for_a_deep_text() {
    const ROLE: &str = "KESTRIKE_JUDGE_LIMIT_RESERVE";
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().expect("test executable")),
            module_path!(),
            "a_refused_place_under_an_address_space_limit_files_the_judge_fault_for_a_deep_text",
            ROLE,
        );
        return;
    }
    let every = Some(crate::heap::Plant {
        size: 288,
        left: usize::MAX,
    });
    let deep = format!("{}?{}", "[".repeat(900), "]".repeat(900));
    let words = "sweep-status.json is unreadable: JSONDecodeError: Expecting value: line 1 \
                 column 901 (char 900)";
    crate::heap::limit_address_space(libc::RLIM_INFINITY);
    assert_eq!(
        status_judged(&deep, every),
        status_filed(words, (1, [288, 0])),
        "with no limit the judge files the second reading's verdict"
    );
    crate::heap::limit_address_space(1 << 40);
    assert_eq!(
        status_judged(&deep, every),
        status_filed(STATUS_FAULT, (1, [288, 0])),
        "under a limit of 2^40 bytes the place is refused once and the judge files the fault"
    );
    assert_eq!(
        status_judged(&deep, None),
        status_filed(words, (0, [0; 2])),
        "under the limit with no refusal the judge files the reading's verdict"
    );
}

/// Under Python 3.9.25 with an address space limit below the 2^28 + 1 bytes that `read_regular`
/// asks for, `chaos/judges/core/validity.py` printed `judge fault: MemoryError: ` behind the row,
/// wrote the receipt and exited 2. With a limit that refused the read of an evidence file for the
/// receipt's digest alone, it ended with its interpreter's traceback, whose last line is
/// `MemoryError`, exit 1, no verdict line and no receipt.
#[test]
fn a_refused_reservation_for_a_read_ends_the_judge_as_the_script_ends() {
    let fault = (
        2,
        "i-one: invalid: judge fault: MemoryError: \n".to_owned(),
        String::new(),
    );
    for (limit, receipt) in [(1 << 16, "ledger.json"), (1 << 25, "record.json")] {
        let tree = Tree::sound();
        let mut family = Fixed::new(Section::Invariants, HELD, "d");
        let judged =
            crate::heap::limited(limit, || tree.judge(&mut family, "i-one", Some(receipt)));
        assert_eq!(judged, fault, "{limit}");
        assert!(tree.receipt(receipt).is_file(), "{limit}");
        assert_eq!(family.decided, 0, "{limit}");
    }

    let mut lines = Vec::new();
    let large = super::ReadError::Large(Text::from("extra.bin"), 1);
    assert_eq!(super::traced(None, &mut lines), None);
    assert_eq!(super::traced(Some(&large), &mut lines), None);
    let memory = super::ReadError::Memory;
    assert_eq!(super::traced(Some(&memory), &mut lines), Some(1));
    assert_eq!(lines, b"Traceback (most recent call last):\nMemoryError\n");

    /// A standard error whose every write fails with the error number it holds.
    struct Failing(i32);
    impl std::io::Write for Failing {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::from_raw_os_error(self.0))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    // Under Python 3.9.25 the script's traceback from the digest pass ended with exit 120 on a
    // standard error that was `/dev/full` or a pipe with no reader, and with exit 1 on a
    // standard error closed at the start.
    for (number, exit) in [(libc::ENOSPC, 120), (libc::EPIPE, 120), (libc::EBADF, 1)] {
        let traced = super::traced(Some(&memory), &mut Failing(number));
        assert_eq!(traced, Some(exit), "{number}");
    }
}

/// `nested` returns an empty array for `levels` 0 or 1; each additional level wraps it in a
/// singleton array.
fn nested(levels: usize) -> Value {
    let mut value = Value::Array(Vec::new());
    for _ in 1..levels {
        value = Value::Array(vec![value]);
    }
    value
}

/// Under Python 3.9.25, each of the six frozen judges printed a member of `run.json` nested 989
/// arrays deep in its verdict, wrote a receipt with a `harness` member nested as deep, and hashed
/// a scenario row with a member nested as deep: the deepest values its reads take.
#[test]
fn the_deepest_values_the_reads_take_are_printed_filed_and_hashed_as_the_scripts_do() {
    let tree = Tree::sound();
    let mut record = tree.run.record();
    fs::remove_file(tree.run.directory().join("run.json")).expect("the record leaves");
    record.insert("signal", nested(989));
    tree.run.write_record(&record);
    let mut family = Fixed::new(Section::Invariants, HELD, "d");
    let (exit, out, err) = tree.judge(&mut family, "i-one", Some("stopped.json"));
    let line = format!(
        "i-one: incomplete: the run was stopped: deadline fired False, signal {}{}\n",
        "[".repeat(989),
        "]".repeat(989)
    );
    assert_eq!((exit, out, err), (3, line, String::new()));
    assert!(tree.receipt("stopped.json").is_file());

    let tree = Tree::sound();
    let mut record = tree.run.record();
    fs::remove_file(tree.run.directory().join("run.json")).expect("the record leaves");
    let mut harness = Object::new();
    harness.insert("a", nested(988));
    record.insert("harness", Value::Object(harness));
    tree.run.write_record(&record);
    let (exit, out, err) = tree.judge(&mut family, "i-one", Some("deep.json"));
    assert_eq!(
        (exit, out.as_str(), err.as_str()),
        (0, "i-one: held: d\n", "")
    );
    let filed = fs::read_to_string(tree.receipt("deep.json")).expect("a receipt");
    assert_eq!(
        filed.matches('[').count(),
        988 + 1,
        "the harness and the command"
    );

    let mut row = scenario();
    row.insert("zz", nested(989));
    let ledger = format!(
        r#"{{"invariants": [{{"id": "i-one"}}], "scenarios": [{}]}}"#,
        crate::json::line(&Value::Object(row.clone()))
    );
    let tree = Tree::new(&ledger);
    let mut record = tree.run.record();
    let digest = row_digest(&row);
    record.insert("scenario_row", Value::String(Text::from(digest.as_str())));
    tree.run.write_record(&record);
    let (exit, out, err) = tree.judge(&mut family, "i-one", Some("row.json"));
    assert_eq!(
        (exit, out.as_str(), err.as_str()),
        (0, "i-one: held: d\n", "")
    );
    let filed = fs::read_to_string(tree.receipt("row.json")).expect("a receipt");
    assert!(filed.contains(&digest));
}

/// A family that reads the findings at the depths it names.
struct Reading(super::Frames);

impl Family for Reading {
    fn section(&self) -> Section {
        Section::Invariants
    }

    fn frames(&self) -> super::Frames {
        self.0
    }

    fn decide(
        &mut self,
        _: &Object,
        _: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        evidence.findings().map(|_| (HELD, Text::from("read")))
    }
}

/// Under Python 3.9.25, `chaos/judges/core/invariant.py`, whose `recorded` runs at depth 5, read a
/// findings document with 987 nested arrays under `zz`, and `chaos/judges/core/validity.py`, whose
/// `recorded` runs at depth 6, gave the sentence of `deep` for it.
#[test]
fn the_judge_reads_at_the_depths_its_family_names() {
    let findings = format!(
        r#"{{"findings": [], "zz": {}{}}}"#,
        "[".repeat(987),
        "]".repeat(987)
    );
    let deep = "i-one: invalid: findings.json is unreadable: ValueError: the document nests deeper \
                than the parser reads\n";
    for (recorded, exit, line) in [(5, 0, "i-one: held: read\n"), (6, 2, deep)] {
        let tree = Tree::sound();
        tree.run.write("findings.json", findings.as_bytes());
        let mut family = Reading(super::Frames::under(recorded));
        let (gave, out, err) = tree.judge(&mut family, "i-one", None);
        assert_eq!((gave, out.as_str(), err.as_str()), (exit, line, ""));
    }
}

/// A family that writes `bytes` to `path` in its decision, between the judge's two digests.
struct Rewriting {
    inner: Fixed,
    path: PathBuf,
    bytes: Vec<u8>,
}

impl Family for Rewriting {
    fn section(&self) -> Section {
        self.inner.section()
    }

    fn decide(
        &mut self,
        row: &Object,
        scenario: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        fs::write(&self.path, &self.bytes).expect("the file is rewritten");
        self.inner.decide(row, scenario, evidence)
    }

    fn key(&self) -> Object {
        self.inner.key()
    }

    fn scope(&self) -> Option<&'static str> {
        self.inner.scope()
    }
}

/// The judge hashes the `kestrike-tools` dependency closure from `Cargo.lock` and the `STABLE`
/// pin line from `agent-checks.yml` at startup and after `Family::decide`.
#[test]
fn the_judge_s_two_checks_hold_the_tree_to_the_closure_and_the_pin_line() {
    let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let tree = Tree::sound();
    for path in crate::judges::files("chaos_judges").expect("the build lists the judges") {
        let to = tree.top.join(crate::judges::below_top(path));
        fs::create_dir_all(to.parent().expect("a hashed file stands in a directory"))
            .expect("the file's directory");
        fs::copy(package.join(path), &to).expect("a hashed file of the judges");
    }
    let lock = tree.top.join("Cargo.lock");
    let workflow = tree.top.join(".github/workflows/agent-checks.yml");
    let built = fs::read_to_string(&lock).expect("the lock file");
    let pinned = fs::read_to_string(&workflow).expect("the workflow");
    let member = "name = \"campaign-monitor\"\nversion = \"0.1.0\"\ndependencies = [\n";
    assert!(built.contains(member), "the lock file holds another member");
    let outside = built.replacen(member, &format!("{member} \"sha2 0.11.3\",\n"), 1);
    let tools = "name = \"kestrike-tools\"\nversion = \"0.1.0\"\ndependencies = [\n";
    assert!(
        built.contains(tools),
        "the lock file holds the tools package"
    );
    let inside = built.replacen(tools, &format!("{tools} \"sha2 0.10.9\",\n"), 1);
    let tabled = format!("{built}\n[metadata]\n");
    let jobs = format!("{pinned}\n# a job follows\n");
    let repinned = pinned.replacen("STABLE: \"", "STABLE: \"0", 1);
    let judged = |receipt: &str, rewrite: Option<(&PathBuf, &str)>| {
        let mut family = Rewriting {
            inner: Fixed::new(Section::Invariants, HELD, "d"),
            path: tree.top.join("chaos/rewritten"),
            bytes: Vec::new(),
        };
        if let Some((path, text)) = rewrite {
            family.path.clone_from(path);
            family.bytes = text.as_bytes().to_vec();
        }
        let args: Vec<OsString> = vec![
            "i-one".into(),
            "--evidence".into(),
            tree.run.directory().into(),
            "--receipt".into(),
            tree.receipt(receipt).into(),
        ];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = super::judge(&tree.start(), &args, &mut family, &mut out, &mut err);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
        (exit, text(out), text(err), family.inner.decided)
    };
    let held = (0, "i-one: held: d\n".to_owned(), String::new(), 1);
    let unbuilt = "i-one: cannot read the judge: ValueError: the judge was not built from the \
                   sources its tree holds\n";
    let changed = "i-one: invalid: a judge file changed while the judge ran\n";

    assert_eq!(judged("built.json", None), held, "the build's own tree");
    fs::write(&lock, &outside).expect("the lock file changes outside the closure");
    assert_eq!(judged("outside.json", None), held);
    fs::write(&workflow, &jobs).expect("the workflow changes off its pin line");
    assert_eq!(judged("jobs.json", None), held);
    assert_eq!(judged("during.json", Some((&lock, &built))), held);
    assert_eq!(judged("job-during.json", Some((&workflow, &pinned))), held);

    let (exit, out, err, decided) = judged("inside-during.json", Some((&lock, &inside)));
    assert_eq!(
        (exit, out.as_str(), err.as_str(), decided),
        (2, changed, "", 1)
    );
    let (exit, out, err, decided) = judged("inside.json", None);
    assert_eq!(
        (exit, out.as_str(), err.as_str(), decided),
        (2, "", unbuilt, 0)
    );
    fs::write(&lock, &tabled).expect("the lock file gains a metadata table");
    let (exit, out, err, decided) = judged("tabled.json", None);
    let refused = format!(
        "i-one: cannot read the judge: ValueError: {}: the lock file holds a `[metadata]` table\n",
        lock.display()
    );
    assert_eq!(
        (exit, out.as_str(), err.as_str(), decided),
        (2, "", refused.as_str(), 0)
    );
    fs::write(&lock, &built).expect("the lock file stands again");
    let (exit, out, err, decided) = judged("tabled-during.json", Some((&lock, &tabled)));
    let unreported = "i-one: cannot report the verdict: ValueError\n";
    assert_eq!(
        (exit, out.as_str(), err.as_str(), decided),
        (2, "", unreported, 1)
    );
    fs::write(&lock, &built).expect("the lock file stands again");
    let (exit, out, err, decided) = judged("repinned-during.json", Some((&workflow, &repinned)));
    assert_eq!(
        (exit, out.as_str(), err.as_str(), decided),
        (2, changed, "", 1)
    );
    let (exit, out, err, decided) = judged("repinned.json", None);
    assert_eq!(
        (exit, out.as_str(), err.as_str(), decided),
        (2, "", unbuilt, 0)
    );
}
