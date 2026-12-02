//! Each case runs `command` over a row of `command_recorded.json` in a scratch directory of its own and
//! holds the exit, both streams, the written receipt and the directory's entries to the row. In the row,
//! `{dir}` stands for the scratch directory, `{campaign_sha256}` for the SHA-256 of the campaign file and
//! `{judge_sha256}` for the judge's digest: the script's own in the recording, the packages' in the case.

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::sync::LazyLock;

use super::{CHECK_HELP, CHECK_USAGE, HELP, JUDGE_HELP, JUDGE_USAGE, USAGE, command, exit, lane};
use crate::hit_gate::test_support::top;
use crate::json::{self, Object, Value};
use crate::judges;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::recovery_packages::repeat_support::{
    MANIFEST, REVISION, Run, campaign, create, write_run,
};
use crate::text::Text;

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
/// writes, where the row's `run` is true, and each of the row's `files`, a directory of mode 0700 where
/// the file's text is `null`.
struct Inputs(Scratch);

impl Inputs {
    fn of(row: &Object) -> Self {
        let inputs = Self(Scratch::new("recovery-command"));
        if matches!(field(row, "run"), Value::Bool(true)) {
            let directory = inputs.path().join("CR-1-1-0");
            directory_of(&directory);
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
            if let Some(recorded) = row.get("run_files") {
                assert_eq!(
                    json::line(&Value::Object(files)),
                    json::line(recorded),
                    "the repeat's files are the self-test's"
                );
            }
        }
        for (name, text) in members(field(row, "files")).iter() {
            let path = inputs.path().join(name.to_string());
            match text {
                Value::Null => directory_of(&path),
                text => create(
                    &path,
                    string(text).replace("{dir}", &inputs.dir()).as_bytes(),
                ),
            }
        }
        inputs
    }

    fn path(&self) -> &Path {
        &self.0.0
    }

    fn dir(&self) -> String {
        self.path()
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
        match fs::read(self.path().join("campaign.json")) {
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
        let written = self.path().join("package.json");
        let mut entries: Vec<String> = fs::read_dir(self.path())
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

fn directory_of(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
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

/// `held_but_err` runs the row `name` and holds every field of its outcome but standard error to the
/// row; it returns the outcome and the recorded one.
fn held_but_err(name: &str) -> (Ran, Ran) {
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
    (found, recorded)
}

/// `held_to` holds a row whose script's standard error ends in the interpreter's text: standard error
/// up to `split` equals the recorded one, and the whole of it equals `own`.
fn held_to(name: &str, split: &str, own: &str) -> Ran {
    let (found, recorded) = held_but_err(name);
    let head = |err: &str| {
        err.split_once(split)
            .map(|(head, _)| head.to_owned())
            .unwrap_or_else(|| panic!("{name}: {err:?} holds {split:?}"))
    };
    assert_eq!(head(&found.err), head(&recorded.err), "{name}");
    assert_eq!(found.err, own, "{name}");
    found
}

fn receipt(text: &str) -> Object {
    match json::parse_unique(text).expect("the receipt is JSON") {
        Value::Object(receipt) => receipt,
        other => panic!("the receipt is an object, not {other:?}"),
    }
}

fn has_receipt(ran: &Ran) -> bool {
    ran.entries.iter().any(|entry| entry == "package.json")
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
    let written = receipt(judged.written.as_deref().expect("the receipt is written"));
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
    assert!(!has_receipt(&empty));
    assert_eq!(empty.out, held("judge_stdout").out);
    assert!(has_receipt(&held(&format!("{CARRIED}/0"))));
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
    let extra = held_to(
        "judge_extra_data",
        " is not JSON: ",
        "recovery-packages: refused: campaign {dir}/campaign.json is not JSON: text after the value at byte 9\n",
    );
    assert_ne!(extra.err, line);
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
    let packages = held("check_refused_packages");
    assert_eq!(
        (packages.exit, packages.out.as_str(), packages.err.as_str()),
        (
            2,
            "",
            "recovery-packages: refused: malformed packages: repeats is a count from 1 to 64 or null\n"
        )
    );
    let control = held("check_manifest_given");
    assert_eq!(
        (control.exit, control.out),
        (0, held(&format!("{CARRIED}/2")).out)
    );
}

#[test]
fn the_campaign_is_read_ahead_of_the_packages_check() {
    let packages = held("judge_refused_packages");
    assert_eq!(
        (packages.exit, packages.out.as_str(), packages.err.as_str()),
        (
            2,
            "",
            "recovery-packages: refused: malformed packages: repeats is a count from 1 to 64 or null\n"
        )
    );
    held_to(
        "judge_refused_packages_absent_campaign",
        " is unreadable: ",
        "recovery-packages: refused: campaign '{dir}/absent.json' is unreadable: No such file or \
         directory\n",
    );
}

#[test]
fn a_refused_campaign_precedes_a_refused_path() {
    let shaped = held("judge_refused_campaign");
    let unreadable = held_to(
        "judge_unreadable_campaign",
        " is unreadable: ",
        "recovery-packages: refused: campaign '{dir}/absent.json' is unreadable: No such file or \
         directory\n",
    );
    let path = held("judge_refused_path");
    let refusals = [
        &shaped,
        &unreadable,
        &path,
        &held("judge_output_directory"),
        &absent_directory(),
    ];
    for found in refusals {
        assert_eq!((found.exit, found.out.as_str()), (2, ""), "{found:?}");
        assert!(found.err.starts_with("recovery-packages: refused: "));
        assert_eq!(found.written, None);
    }
    assert_eq!(
        shaped.err,
        "recovery-packages: refused: the campaign is not an object naming its id, a declared package and a \
         runs list\n"
    );
    assert!(path.err.contains("holds a `..` step"));
}

fn absent_directory() -> Ran {
    let name = "judge_output_absent_directory";
    let (found, recorded) = held_but_err(name);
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
    held_to(
        "judge_absent_campaign",
        " is unreadable: ",
        "recovery-packages: refused: campaign '{dir}/absent.json' is unreadable: No such file or \
         directory\n",
    );
    held_to(
        "check_absent_manifest",
        " is unreadable: ",
        "recovery-packages: refused: manifest '{dir}/absent.json' is unreadable: No such file or \
         directory\n",
    );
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

#[test]
fn the_lane_holds_each_receipt_to_the_campaigns_revision() {
    let inputs = Inputs(Scratch::new("recovery-command"));
    let written = write_run(inputs.path(), campaign("CR-1"), 1, &Run::new("CR-1"));
    let text = fs::read_to_string(&written.receipt).expect("the receipt reads");
    let receipts = [json::parse_unique(&text).expect("the receipt is JSON")];
    let document = members(&MANIFEST);
    let name = "cr1-controller-reset";
    let named = |revision: &str| {
        lane(
            field(document, "platforms"),
            &Text::from(name),
            field(members(field(document, "profiles")), name),
            &receipts,
            &Text::from("d".repeat(64)),
            &Text::from(revision),
        )
        .expect("the lane judges the receipt")
        .iter()
        .any(|reason| {
            reason
                .to_string()
                .starts_with("the receipts name revision ")
        })
    };
    assert!(named(&"e".repeat(40)));
    assert!(!named(REVISION));
}

struct Failing {
    writes: bool,
}

impl Write for Failing {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self.writes {
            true => Ok(bytes.len()),
            false => Err(io::Error::from_raw_os_error(libc::ENOSPC)),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::ENOSPC))
    }
}

#[derive(Clone, Copy)]
enum Stream {
    Buffer,
    Fails,
    FlushFails,
}

fn exits_on(row: &Object, out: Stream, err: Stream) -> (u8, String, String) {
    let inputs = Inputs::of(row);
    let (mut out_buffer, mut err_buffer) = (Vec::new(), Vec::new());
    let (mut out_failing, mut err_failing) = (
        Failing {
            writes: matches!(out, Stream::FlushFails),
        },
        Failing {
            writes: matches!(err, Stream::FlushFails),
        },
    );
    let out_writer: &mut dyn Write = match out {
        Stream::Buffer => &mut out_buffer,
        _ => &mut out_failing,
    };
    let err_writer: &mut dyn Write = match err {
        Stream::Buffer => &mut err_buffer,
        _ => &mut err_failing,
    };
    let exit = inputs.ran(row, out_writer, err_writer);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("a stream is UTF-8");
    (exit, text(out_buffer), text(err_buffer))
}

fn exits(name: &str, out: Stream, err: Stream) -> (u8, String, String) {
    exits_on(row(name), out, err)
}

#[test]
fn a_failing_stream_exits_120() {
    let line = "recovery-packages: standard output: No space left on device (os error 28)\n";
    let carried = format!("{CARRIED}/2");
    for name in [carried.as_str(), "judge_stdout", "help"] {
        for failing in [Stream::Fails, Stream::FlushFails] {
            let found = exits(name, failing, Stream::Buffer);
            assert_eq!(found, (120, String::new(), line.to_owned()), "{name}");
            assert_eq!(exits(name, failing, failing).0, 120, "{name}");
        }
        let (exit, out, err) = exits(name, Stream::Buffer, Stream::Buffer);
        assert!(exit < 2 && !out.is_empty() && err.is_empty(), "{name}");
    }
    for name in ["judge_refused_campaign", "absent_word"] {
        for failing in [Stream::Fails, Stream::FlushFails] {
            let found = exits(name, Stream::Buffer, failing);
            assert_eq!(found, (120, String::new(), String::new()), "{name}");
        }
        let (exit, out, err) = exits(name, Stream::Buffer, Stream::Buffer);
        assert_eq!(
            (exit, out.is_empty(), err.is_empty()),
            (2, true, false),
            "{name}"
        );
    }
    let written = exits(&format!("{CARRIED}/0"), Stream::Fails, Stream::Buffer);
    assert_eq!(written, (1, String::new(), String::new()));
}

/// The script, with standard output on `/dev/full`, exits 120 where its text fits the interpreter's
/// buffer and 2 behind the refusal line where the text is larger; the entry exits 120 for each.
#[test]
fn a_full_standard_output_exits_120_on_either_side_of_the_scripts_buffer() {
    let Value::Array(rows) = recorded("stream_full") else {
        panic!("the stream rows are a list");
    };
    let line = "recovery-packages: standard output: No space left on device (os error 28)\n";
    let mut sides = Vec::new();
    for row in rows.iter().map(members) {
        let number = |key: &str| match field(row, key) {
            Value::Integer(number) => number.to_string(),
            other => panic!("{key} is an integer, not {other:?}"),
        };
        let bytes: u64 = number("stdout_bytes").parse().expect("a count");
        let buffer: u64 = number("buffer").parse().expect("a count");
        sides.push((bytes > buffer, number("exit")));
        let name = string(field(row, "name"));
        let found = exits_on(row, Stream::Fails, Stream::Buffer);
        assert_eq!(found, (120, String::new(), line.to_owned()), "{name}");
        let printed = exits_on(row, Stream::Buffer, Stream::Buffer);
        assert_eq!(printed.1.len() as u64, bytes, "{name}");
    }
    assert_eq!(
        sides,
        [
            (false, "120".to_owned()),
            (false, "120".to_owned()),
            (true, "2".to_owned())
        ]
    );
}

#[test]
fn the_receipt_carries_the_packages_digest() {
    let row = row(&format!("{CARRIED}/0"));
    let inputs = Inputs::of(row);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(inputs.ran(row, &mut out, &mut err), 1);
    let text = fs::read_to_string(inputs.path().join("package.json")).expect("the receipt reads");
    let digest = string(field(&receipt(&text), "judge_sha256"));
    assert_eq!(Some(digest.as_str()), judges::digest("recovery_packages"));
    assert_ne!(Some(digest.as_str()), judges::digest("hit_gate"));
    assert_ne!(digest, string(recorded("judge_sha256")));
}
