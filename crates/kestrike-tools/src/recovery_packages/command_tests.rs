//! Each case runs `command` over a row of `command_recorded.json` in a scratch directory of its own and
//! holds the exit, both streams, the written receipt and the directory's entries to the row. In the row,
//! `{dir}` stands for the scratch directory, `{campaign_sha256}` for the SHA-256 of the campaign file and
//! `{judge_sha256}` for the judge's digest: the script's own in the recording, the packages' in the case.

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
use std::sync::LazyLock;

use super::{CHECK_HELP, CHECK_USAGE, HELP, JUDGE_HELP, JUDGE_USAGE, USAGE, command, exit};
use crate::hit_gate::test_support::top;
use crate::json::{self, Object, Value};
use crate::judges;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::recovery_packages::repeat_support::{Run, campaign, create, write_run};

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("command_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

const CARRIED: &str = "the_command_writes_the_receipt_and_exits_by_credit";

fn members(value: &Value) -> &Object {
    match value {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

fn string(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_string(),
        other => panic!("a text, not {other:?}"),
    }
}

fn recorded(name: &str) -> &'static Value {
    RECORDED
        .get(name)
        .unwrap_or_else(|| panic!("the recorded document holds {name}"))
}

fn row(name: &str) -> &'static Object {
    let Value::Array(rows) = recorded("rows") else {
        panic!("the rows are a list");
    };
    rows.iter()
        .map(members)
        .find(|row| row.get("name").map(string).as_deref() == Some(name))
        .unwrap_or_else(|| panic!("the document holds the row {name:?}"))
}

fn field<'r>(row: &'r Object, key: &str) -> &'r Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row holds {key}"))
}

/// The outcome of one run, each text with the placeholders of the recorded document in place.
#[derive(Debug, PartialEq, Eq)]
struct Ran {
    exit: u8,
    out: String,
    err: String,
    written: Option<String>,
    entries: Vec<String>,
}

impl Ran {
    fn of(row: &Object) -> Self {
        let Value::Integer(exit) = field(row, "exit") else {
            panic!("the exit is an integer");
        };
        let text = |key: &str| match field(row, key) {
            Value::Null => None,
            value => Some(string(value)),
        };
        let Value::Array(entries) = field(row, "entries") else {
            panic!("the entries are a list");
        };
        Self {
            exit: exit.to_string().parse().expect("the exit is a byte"),
            out: text("stdout").expect("the row holds its standard output"),
            err: text("stderr").expect("the row holds its standard error"),
            written: text("written"),
            entries: entries.iter().map(string).collect(),
        }
    }
}

/// `Inputs` holds a row's inputs in a scratch directory: the repeat of `CR-1` that the self-test
/// writes, where the row's `run` is true, and each of the row's `files`.
struct Inputs(Scratch);

impl Inputs {
    fn of(row: &Object) -> Self {
        let scratch = Scratch::new("recovery-command");
        let inputs = Self(scratch);
        if matches!(field(row, "run"), Value::Bool(true)) {
            let directory = inputs.0.0.join("CR-1-1-0");
            DirBuilder::new()
                .mode(0o700)
                .create(&directory)
                .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
            let written = write_run(&directory, campaign("CR-1"), 1, &Run::new("CR-1"));
            let mut files = Object::new();
            for path in [written.receipt, written.stderr, written.stdout] {
                let name = path.file_name().expect("a file has a name");
                let bytes = fs::read(&path).expect("the run's file reads");
                files.insert(
                    name.to_str().expect("the name is UTF-8"),
                    Value::String(hexdigest(&bytes).into()),
                );
            }
            assert_eq!(
                json::line(&Value::Object(files)),
                json::line(field(row, "run_files")),
                "the repeat's files are the self-test's"
            );
        }
        for (name, text) in members(field(row, "files")).iter() {
            let bytes = string(text).replace("{dir}", &inputs.dir());
            create(&inputs.0.0.join(name.to_string()), bytes.as_bytes());
        }
        inputs
    }

    fn dir(&self) -> String {
        self.0
            .0
            .to_str()
            .expect("a scratch path is UTF-8")
            .to_owned()
    }

    fn args(&self, row: &Object) -> Vec<OsString> {
        let Value::Array(args) = field(row, "args") else {
            panic!("the arguments are a list");
        };
        args.iter()
            .map(|arg| OsString::from(string(arg).replace("{dir}", &self.dir())))
            .collect()
    }

    fn placed(&self, text: &str) -> String {
        let mut text = text.replace(&self.dir(), "{dir}");
        let digest = judges::digest("recovery_packages").expect("the packages have a digest");
        text = text.replace(digest, "{judge_sha256}");
        match fs::read(self.0.0.join("campaign.json")) {
            Ok(bytes) => text.replace(&hexdigest(&bytes), "{campaign_sha256}"),
            Err(_) => text,
        }
    }

    fn ran(&self, row: &Object, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
        command(&top(), &self.args(row), out, err)
    }

    fn outcome(&self, exit: u8, out: &[u8], err: &[u8]) -> Ran {
        let text =
            |bytes: &[u8]| self.placed(std::str::from_utf8(bytes).expect("a stream is UTF-8"));
        let written = self.0.0.join("package.json");
        let mut entries: Vec<String> = fs::read_dir(&self.0.0)
            .expect("the scratch directory lists")
            .map(|entry| {
                let entry = entry.expect("an entry reads");
                entry.file_name().into_string().expect("a name is UTF-8")
            })
            .collect();
        entries.sort();
        Ran {
            exit,
            out: text(out),
            err: text(err),
            written: written
                .is_file()
                .then(|| text(&fs::read(&written).expect("the receipt reads"))),
            entries,
        }
    }
}

fn ran(name: &str) -> Ran {
    let row = row(name);
    let inputs = Inputs::of(row);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = inputs.ran(row, &mut out, &mut err);
    inputs.outcome(exit, &out, &err)
}

fn held(name: &str) -> Ran {
    let found = ran(name);
    assert_eq!(found, Ran::of(row(name)), "{name}");
    found
}

fn held_to(name: &str, split: &str, own: &str) -> Ran {
    let found = ran(name);
    let recorded = Ran::of(row(name));
    assert_eq!(
        (found.exit, &found.out, &found.written, &found.entries),
        (
            recorded.exit,
            &recorded.out,
            &recorded.written,
            &recorded.entries
        ),
        "{name}"
    );
    let head = |err: &str| {
        err.split_once(split)
            .map(|(head, _)| head.to_owned())
            .unwrap_or_else(|| panic!("{name}: {err:?} holds {split:?}"))
    };
    assert_eq!(head(&found.err), head(&recorded.err), "{name}");
    assert_eq!(found.err, own, "{name}");
    found
}

fn receipt(ran: &Ran) -> Object {
    let text = ran.written.as_deref().unwrap_or(&ran.out);
    match json::parse_unique(text).expect("the receipt is JSON") {
        Value::Object(receipt) => receipt,
        other => panic!("the receipt is an object, not {other:?}"),
    }
}

#[test]
fn the_command_writes_the_receipt_and_exits_by_credit() {
    let manifest = fs::read(top().join(crate::hit_gate::MANIFEST)).expect("the manifest reads");
    assert_eq!(
        std::str::from_utf8(&manifest).ok(),
        Some(string(recorded("manifest")).as_str()),
        "the committed manifest is the recorded one"
    );
    let judged = held(&format!("{CARRIED}/0"));
    assert_eq!(judged.exit, 1);
    let written = receipt(&judged);
    assert_eq!(
        (
            string(field(&written, "manifest_sha256")),
            string(field(&written, "campaign_sha256"))
        ),
        (hexdigest(&manifest), "{campaign_sha256}".to_owned()),
        "the receipt binds the manifest and the campaign the case wrote"
    );
    let Value::Array(repeats) = field(&written, "repeats") else {
        panic!("the repeats are a list");
    };
    assert!(
        string(field(members(&repeats[0]), "missing")).contains("uncredited"),
        "the real lane refuses the synthetic receipt"
    );
    let refused = held_to(
        &format!("{CARRIED}/1"),
        " is not JSON: ",
        "recovery-packages: refused: campaign {dir}/campaign.json is not JSON: expected a value at byte 1\n",
    );
    assert!(refused.err.contains("refused"));
    let checked = held(&format!("{CARRIED}/2"));
    assert_eq!(checked.exit, 0);
    assert!(
        checked
            .out
            .contains("the package interface declares no repeat count")
    );
}

fn package_json() -> String {
    "package.json".to_owned()
}

#[test]
fn judge_prints_the_receipt_where_no_output_is_named() {
    let printed = held("judge_stdout");
    let written = held(&format!("{CARRIED}/0"));
    assert_eq!((printed.exit, printed.written.as_deref()), (1, None));
    assert_eq!(Some(printed.out.as_str()), written.written.as_deref());
    assert_eq!(written.out, "");
}

#[test]
fn an_empty_output_prints_the_receipt_and_creates_no_file() {
    let empty = held("judge_empty_output");
    assert_eq!(empty.written, None);
    assert!(!empty.entries.contains(&package_json()));
    assert_eq!(empty.out, held("judge_stdout").out);
    let named = held(&format!("{CARRIED}/0"));
    assert!(named.entries.contains(&package_json()));
}

#[test]
fn unique_prefixes_select_the_options() {
    let found = held("judge_prefixes");
    assert_eq!(found.written, held(&format!("{CARRIED}/0")).written);
}

fn campaign_text(name: &str) -> String {
    string(field(members(field(row(name), "files")), "campaign.json"))
}

#[test]
fn a_repeated_key_fires_the_parse_refusal_alone() {
    let line = "recovery-packages: refused: campaign {dir}/campaign.json repeats an object key\n";
    for name in ["judge_repeated_key", "judge_repeated_key_before_extra_data"] {
        let found = held(name);
        assert_eq!(
            (found.exit, found.out.as_str(), found.err.as_str()),
            (2, "", line),
            "{name}"
        );
    }
    assert_eq!(
        campaign_text("judge_repeated_key").replacen(r#""package": "CR-1", "#, "", 1),
        campaign_text("judge_stdout"),
        "the control's campaign holds each key once"
    );
    assert_eq!(held("judge_stdout").exit, 1);
}

#[test]
fn a_refused_manifest_is_refused_ahead_of_the_campaign() {
    let line = "recovery-packages: refused: malformed hardware manifest: top-level keys\n";
    for name in ["check_refused_manifest", "judge_refused_manifest"] {
        let found = held(name);
        assert_eq!(
            (found.exit, found.out.as_str(), found.err.as_str()),
            (2, "", line),
            "{name}"
        );
    }
    let control = held("check_manifest_given");
    assert_eq!(
        (control.exit, control.out),
        (0, held(&format!("{CARRIED}/2")).out)
    );
}

#[test]
fn a_refused_campaign_precedes_a_refused_path() {
    let refusals = [
        held("judge_refused_campaign"),
        held_to(
            "judge_unreadable_campaign",
            " is unreadable: ",
            "recovery-packages: refused: campaign '{dir}/absent.json' is unreadable: No such file or \
             directory\n",
        ),
        held("judge_refused_path"),
        held("judge_output_directory"),
        absent_directory(),
    ];
    for found in &refusals {
        assert_eq!((found.exit, found.out.as_str()), (2, ""), "{found:?}");
        assert!(found.err.starts_with("recovery-packages: refused: "));
        assert_eq!(found.written, None);
    }
    assert_eq!(
        refusals[0].err,
        "recovery-packages: refused: the campaign is not an object naming its id, a declared package and a \
         runs list\n"
    );
    assert!(refusals[2].err.contains("holds a `..` step"));
}

fn absent_directory() -> Ran {
    let name = "judge_output_absent_directory";
    let found = ran(name);
    let recorded = Ran::of(row(name));
    assert_eq!(
        (found.exit, &found.out, &found.written, &found.entries),
        (
            recorded.exit,
            &recorded.out,
            &recorded.written,
            &recorded.entries
        ),
    );
    let fault = members(field(row(name), "fault"));
    let text = string(field(fault, "text"));
    assert!(recorded.err.contains(&text), "{recorded:?}");
    let own = format!(
        "recovery-packages: refused: --output '{{dir}}/absent/package.json' is not written: {}: {text}\n",
        string(field(fault, "step"))
    );
    assert_eq!(found.err, own);
    found
}

#[test]
fn help_and_usage_at_both_levels() {
    let texts = members(recorded("texts"));
    for (key, text) in [
        ("usage", USAGE),
        ("help", HELP),
        ("check_usage", CHECK_USAGE),
        ("check_help", CHECK_HELP),
        ("judge_usage", JUDGE_USAGE),
        ("judge_help", JUDGE_HELP),
    ] {
        assert_eq!(string(field(texts, key)), text, "{key}");
    }
    for (name, help) in [
        ("help", HELP),
        ("check_help", CHECK_HELP),
        ("judge_help", JUDGE_HELP),
        ("help_ahead_of_reads", JUDGE_HELP),
    ] {
        let found = held(name);
        assert_eq!((found.exit, found.out.as_str()), (0, help), "{name}");
    }
    for (name, usage) in [
        ("absent_word", USAGE),
        ("unknown_word", USAGE),
        ("missing_campaign", JUDGE_USAGE),
        ("output_without_value", JUDGE_USAGE),
        ("unrecognized_ahead_of_reads", USAGE),
    ] {
        let found = held(name);
        assert_eq!(found.exit, 2, "{name}");
        assert!(found.err.starts_with(&format!("{usage}\n")), "{name}");
        assert_eq!(found.out, "", "{name}");
    }
    assert_eq!(held(&format!("{CARRIED}/2")).exit, 0);
    assert_eq!(held("judge_stdout").exit, 1);
}

fn credited(value: bool) -> Value {
    let mut receipt = Object::new();
    receipt.insert("credited", Value::Bool(value));
    Value::Object(receipt)
}

#[test]
fn the_exit_follows_the_receipts_credit() {
    assert_eq!(exit(&credited(true)), 0);
    assert_eq!(exit(&credited(false)), 1);
}

struct Failing;

impl Write for Failing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(libc::ENOSPC))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn exits(name: &str, out_fails: bool, err_fails: bool) -> (u8, String, String) {
    let row = row(name);
    let inputs = Inputs::of(row);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = match (out_fails, err_fails) {
        (false, false) => inputs.ran(row, &mut out, &mut err),
        (true, false) => inputs.ran(row, &mut Failing, &mut err),
        (false, true) => inputs.ran(row, &mut out, &mut Failing),
        (true, true) => inputs.ran(row, &mut Failing, &mut Failing),
    };
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("a stream is UTF-8");
    (exit, text(out), text(err))
}

#[test]
fn a_failing_stream_exits_120() {
    let line = "recovery-packages: standard output: No space left on device (os error 28)\n";
    for name in [
        format!("{CARRIED}/2"),
        "judge_stdout".to_owned(),
        "help".to_owned(),
    ] {
        assert_eq!(
            exits(&name, true, false),
            (120, String::new(), line.to_owned())
        );
        assert_eq!(exits(&name, true, true).0, 120);
        let (exit, out, err) = exits(&name, false, false);
        assert!(exit < 2 && !out.is_empty() && err.is_empty(), "{name}");
    }
    for name in ["judge_refused_campaign", "absent_word"] {
        assert_eq!(
            exits(name, false, true),
            (120, String::new(), String::new())
        );
        let (exit, out, err) = exits(name, false, false);
        assert_eq!(
            (exit, out.is_empty(), err.is_empty()),
            (2, true, false),
            "{name}"
        );
    }
}

#[test]
fn the_receipt_carries_the_packages_digest() {
    let row = row(&format!("{CARRIED}/0"));
    let inputs = Inputs::of(row);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(inputs.ran(row, &mut out, &mut err), 1);
    let bytes = fs::read(inputs.0.0.join("package.json")).expect("the receipt reads");
    let found = receipt(&Ran {
        exit: 1,
        out: String::new(),
        err: String::new(),
        written: Some(String::from_utf8(bytes).expect("the receipt is UTF-8")),
        entries: Vec::new(),
    });
    let digest = string(field(&found, "judge_sha256"));
    assert_eq!(Some(digest.as_str()), judges::digest("recovery_packages"));
    assert_ne!(Some(digest.as_str()), judges::digest("hit_gate"));
    assert_ne!(digest, string(recorded("judge_sha256")));
}
