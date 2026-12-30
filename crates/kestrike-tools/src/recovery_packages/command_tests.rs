//! Each case runs `command` over a row of `command_recorded.json` in a scratch directory of its own and
//! holds the exit, both streams, the written receipt and the directory's entries to the row. In the row,
//! `{dir}` stands for the scratch directory, `{campaign_sha256}` for the SHA-256 of the campaign file and
//! `{judge_sha256}` for the judge's digest: the script's own in the recording, the packages' in the case.
//! Each case rejects raw output containing a literal placeholder before replacing the scratch path and
//! digests with their placeholders.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, symlink};
use std::path::Path;
use std::sync::LazyLock;

use super::{
    CHECK_HELP, CHECK_USAGE, HELP, JUDGE_HELP, JUDGE_USAGE, USAGE, Unbuffered, command, exit, lane,
    run,
};
use crate::heap::{asked, limited};
use crate::hit_gate::run_support::as_object as members;
use crate::hit_gate::test_support::{Counted, sparse, starved_read};
use crate::hit_gate::test_support::{UNFIT_LIMIT, top};
use crate::hit_gate::{READ_LIMIT, Refusal};
use crate::json::{self, Object, Value};
use crate::judges;
use crate::paths::single;
use crate::paths::tests::{Scratch, names_in};
use crate::python::hexdigest;
use crate::recovery_packages::campaign_support::campaign_of;
use crate::recovery_packages::repeat_support::{
    MANIFEST, REVISION, Run, campaign, create, rewrite, write_run,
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
const PLACEHOLDERS: [&str; 3] = ["{dir}", "{judge_sha256}", "{campaign_sha256}"];

fn string(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_string(),
        other => panic!("a text, not {other:?}"),
    }
}

fn number(value: &Value) -> u64 {
    match value {
        Value::Integer(number) => number.to_string().parse().expect("a count"),
        other => panic!("an integer, not {other:?}"),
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
        let text = |key: &str| match field(row, key) {
            Value::Null => None,
            value => Some(string(value)),
        };
        let Value::Array(entries) = field(row, "entries") else {
            panic!("the entries are a list");
        };
        Self {
            exit: u8::try_from(number(field(row, "exit"))).expect("the exit is a byte"),
            out: text("stdout").expect("the row holds its standard output"),
            err: text("stderr").expect("the row holds its standard error"),
            written: text("written"),
            entries: entries.iter().map(string).collect(),
        }
    }
}

/// `Inputs` holds a row's inputs in a scratch directory: the repeat of `CR-1` that the self-test
/// writes, where the row's `run` is true, and each of the row's `files`: a directory of mode 0700 for
/// `null`, a symbolic link for `{"link": <target>}`, the UTF-16 bytes of `{"utf-16": <text>}` and the
/// UTF-8 bytes of a text. `campaign` is the SHA-256 of `campaign.json` as the case wrote it.
struct Inputs {
    scratch: Scratch,
    campaign: Option<String>,
}

impl Inputs {
    fn of(row: &Object) -> Self {
        let scratch = Scratch::new("recovery-command");
        let dir = scratch
            .0
            .to_str()
            .expect("a scratch path is UTF-8")
            .to_owned();
        assert!(
            dir.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"/._- ".contains(&byte)),
            "the scratch path {dir:?} reads the same in JSON and in a quoted path"
        );
        let run = match field(row, "run") {
            Value::Bool(run) => *run,
            other => panic!("a row's run is true or false, not {other:?}"),
        };
        if run {
            let directory = scratch.0.join("CR-1-1-0");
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
            assert_eq!(
                json::line(&Value::Object(files)),
                json::line(field(row, "run_files")),
                "the repeat's files are the self-test's"
            );
        }
        for (name, text) in members(field(row, "files")).iter() {
            let name = name.to_string();
            assert!(single(OsStr::new(&name)), "{name:?} is one name");
            let path = scratch.0.join(&name);
            match text {
                Value::Null => directory_of(&path),
                Value::Object(form) if form.get("link").is_some() => {
                    symlink(string(field(form, "link")), &path).expect("the link is made");
                }
                Value::Object(form) => {
                    let text = string(field(form, "utf-16")).replace("{dir}", &dir);
                    let mut bytes = vec![0xff, 0xfe];
                    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
                    create(&path, &bytes);
                }
                text => create(&path, string(text).replace("{dir}", &dir).as_bytes()),
            }
        }
        let campaign =
            regular_bytes(&scratch.0.join("campaign.json")).map(|bytes| hexdigest(&bytes));
        Self { scratch, campaign }
    }

    fn path(&self) -> &Path {
        &self.scratch.0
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
        for placeholder in PLACEHOLDERS {
            assert!(!text.contains(placeholder), "{text:?} holds {placeholder}");
        }
        let mut text = text.replace(&self.dir(), "{dir}");
        let digest = judges::digest("recovery_packages").expect("the packages have a digest");
        text = text.replace(digest, "{judge_sha256}");
        match &self.campaign {
            Some(campaign) => text.replace(campaign, "{campaign_sha256}"),
            None => text,
        }
    }

    /// Runs the row's command on a thread whose working directory is the scratch directory, so a
    /// relative path among the row's arguments names an entry of that directory alone.
    fn ran(&self, row: &Object, out: &mut (dyn Write + Send), err: &mut (dyn Write + Send)) -> u8 {
        let run = || {
            // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds its
            // own working directory.
            assert_eq!(unsafe { libc::unshare(libc::CLONE_FS) }, 0);
            std::env::set_current_dir(self.path()).expect("the thread enters the directory");
            command(&top(), &self.args(row), out, err)
        };
        std::thread::scope(|scope| scope.spawn(run).join().expect("the command returns"))
    }

    fn outcome(&self, exit: u8, out: &[u8], err: &[u8]) -> Ran {
        let text =
            |bytes: &[u8]| self.placed(std::str::from_utf8(bytes).expect("a stream is UTF-8"));
        Ran {
            exit,
            out: text(out),
            err: text(err),
            written: regular_bytes(&self.path().join("package.json")).map(|bytes| text(&bytes)),
            entries: names_in(self.path()),
        }
    }
}

/// `regular_bytes` opens `path` once, without following a link at its last name, and returns the
/// bytes read through that descriptor where the opened entry is a regular file. It returns `None`
/// for `ENOENT`, `ELOOP`, or an opened non-regular file. `Inputs` hashes the bytes from
/// `campaign.json` and uses the bytes from `package.json` for `Ran::written`.
fn regular_bytes(path: &Path) -> Option<Vec<u8>> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    let mut file = match opened {
        Ok(file) => file,
        Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ELOOP)) => {
            return None;
        }
        Err(error) => panic!("{}: {error}", path.display()),
    };
    let status = file.metadata().expect("the opened entry has a status");
    if !status.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    Some(bytes)
}

/// The readable sentinel distinguishes link rejection from a missing target.
#[test]
fn a_link_at_the_campaigns_or_the_receipts_name_is_read_as_no_file() {
    let made = |files: &str| {
        let row = json::parse_unique(&format!(r#"{{"run": false, "files": {files}}}"#))
            .expect("the row parses");
        Inputs::of(members(&row))
    };
    let plain = made(r#"{"campaign.json": "{}", "package.json": "{}"}"#);
    assert_eq!(plain.campaign, Some(hexdigest(b"{}")));
    let found = plain.outcome(0, b"", b"");
    assert_eq!(found.written.as_deref(), Some("{}"));
    let linked = made(
        r#"{"sentinel": "{}", "campaign.json": {"link": "sentinel"},
            "package.json": {"link": "sentinel"}}"#,
    );
    for name in ["campaign.json", "package.json"] {
        let link = linked.path().join(name);
        assert_eq!(fs::read(&link).expect("the link reads"), b"{}", "{name}");
        assert_eq!(regular_bytes(&link), None, "{name} is a link");
    }
    assert_eq!(regular_bytes(&linked.path().join("absent")), None);
    assert_eq!(regular_bytes(linked.path()), None, "a directory");
    assert_eq!(linked.campaign, None);
    let found = linked.outcome(0, b"", b"");
    assert_eq!(found.written, None);
    assert_eq!(found.entries, ["campaign.json", "package.json", "sentinel"]);
}

#[test]
#[should_panic(expected = "holds {dir}")]
fn an_output_that_holds_a_placeholder_fails_its_case() {
    let inputs = Inputs::of(row(&format!("{CARRIED}/2")));
    inputs.placed("the campaign {dir}/campaign.json");
}

fn directory_of(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn ran_in(name: &str) -> (Ran, Inputs) {
    let row = row(name);
    let inputs = Inputs::of(row);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = inputs.ran(row, &mut out, &mut err);
    (inputs.outcome(exit, &out, &err), inputs)
}

fn ran(name: &str) -> Ran {
    ran_in(name).0
}

fn held(name: &str) -> Ran {
    let found = ran(name);
    assert_eq!(found, Ran::of(row(name)), "{name}");
    found
}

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

/// `held_to` checks standard error for rows whose recorded text ends in the interpreter's words: the
/// text up to `split` matches the recorded row, and the whole text equals `own`.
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

fn own(name: &str, exit: u8, out: &str, err: &str) -> (Ran, Ran) {
    let found = ran(name);
    let recorded = Ran::of(row(name));
    assert_eq!(
        (found.exit, found.out.as_str(), found.err.as_str()),
        (exit, out, err),
        "{name}"
    );
    assert_eq!(
        (&found.written, &found.entries),
        (&recorded.written, &recorded.entries),
        "{name}"
    );
    (found, recorded)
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

fn refused(sentence: &str) -> String {
    format!("recovery-packages: refused: {sentence}\n")
}

const UNREADABLE: &str = "is unreadable: No such file or directory";

#[test]
fn the_command_writes_the_receipt_and_exits_by_credit() {
    let manifest = fs::read(top().join(crate::hit_gate::MANIFEST)).expect("the manifest reads");
    assert_eq!(
        std::str::from_utf8(&manifest).ok(),
        Some(string(recorded("manifest")).as_str()),
        "the committed manifest is the recorded one"
    );
    let name = format!("{CARRIED}/0");
    let (judged, inputs) = ran_in(&name);
    assert_eq!(judged, Ran::of(row(&name)), "{name}");
    assert_eq!(judged.exit, 1);
    let raw = fs::read_to_string(inputs.path().join("package.json")).expect("the receipt reads");
    let written = receipt(&raw);
    assert_eq!(
        (
            Some(string(field(&written, "manifest_sha256"))),
            Some(string(field(&written, "campaign_sha256")))
        ),
        (Some(hexdigest(&manifest)), inputs.campaign.clone()),
        "the receipt binds the manifest and the campaign the case wrote"
    );
    let Value::Array(repeats) = field(&written, "repeats") else {
        panic!("the repeats are a list");
    };
    assert!(
        string(field(members(&repeats[0]), "missing")).contains("uncredited"),
        "the real lane refuses the synthetic receipt"
    );
    let refused_line = held_to(
        &format!("{CARRIED}/1"),
        " is not JSON: ",
        &refused("campaign {dir}/campaign.json is not JSON: expected a value at byte 1"),
    );
    assert!(refused_line.err.contains("refused"));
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
    assert_eq!(
        held("check_manifest_prefix").err,
        held("check_refused_manifest").err
    );
}

fn campaign_text(name: &str) -> String {
    string(field(members(field(row(name), "files")), "campaign.json"))
}

#[test]
fn a_repeated_key_fires_the_parse_refusal_alone() {
    let line = refused("campaign {dir}/campaign.json repeats an object key");
    for name in ["judge_repeated_key", "judge_repeated_key_before_extra_data"] {
        let found = held(name);
        assert_eq!(
            (found.exit, found.out.as_str(), found.err.as_str()),
            (2, "", line.as_str()),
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
        &refused("campaign {dir}/campaign.json is not JSON: text after the value at byte 9"),
    );
    assert_ne!(extra.err, line);
}

const PACKAGES_REFUSED: &str = "malformed packages: repeats is a count from 1 to 64 or null";

#[test]
fn a_refused_manifest_is_refused_ahead_of_the_campaign() {
    let line = refused("malformed hardware manifest: top-level keys");
    for name in ["check_refused_manifest", "judge_refused_manifest"] {
        let found = held(name);
        assert_eq!(
            (found.exit, found.out.as_str(), found.err.as_str()),
            (2, "", line.as_str()),
            "{name}"
        );
    }
    let packages = held("check_refused_packages");
    assert_eq!(
        (packages.exit, packages.out.as_str(), packages.err),
        (2, "", refused(PACKAGES_REFUSED))
    );
    // A row that gives the command a manifest of its own holds that manifest as a fixture. Later changes of
    // the committed manifest were carried into it, so it is no byte-for-byte copy of the manifest its row was
    // recorded over. The comparison below is of the package check's output for the two paths, the explicit
    // one and the default, and not of the manifests' bytes.
    let control = held("check_manifest_given");
    assert_eq!(
        (control.exit, control.out),
        (0, held(&format!("{CARRIED}/2")).out)
    );
}

#[test]
fn the_campaign_is_read_and_parsed_ahead_of_the_packages_check() {
    let packages = held("judge_refused_packages");
    assert_eq!(
        (packages.exit, packages.out.as_str(), packages.err),
        (2, "", refused(PACKAGES_REFUSED))
    );
    held_to(
        "judge_refused_packages_absent_campaign",
        " is unreadable: ",
        &refused(&format!("campaign '{{dir}}/absent.json' {UNREADABLE}")),
    );
    let repeated = held("judge_refused_packages_repeated_key");
    assert_eq!(
        repeated.err,
        refused("campaign {dir}/campaign.json repeats an object key")
    );
}

#[test]
fn a_refused_campaign_precedes_a_refused_path() {
    let shaped = held("judge_refused_campaign");
    let unreadable = held_to(
        "judge_unreadable_campaign",
        " is unreadable: ",
        &refused(&format!("campaign '{{dir}}/absent.json' {UNREADABLE}")),
    );
    let path = held("judge_refused_path");
    let link = held("judge_output_link");
    let refusals = [
        &shaped,
        &unreadable,
        &path,
        &held("judge_output_directory"),
        &link,
        &absent_directory(),
    ];
    for found in refusals {
        assert_eq!((found.exit, found.out.as_str()), (2, ""), "{found:?}");
        assert!(found.err.starts_with("recovery-packages: refused: "));
        assert_eq!(found.written, None);
    }
    let shape = "the campaign is not an object naming its id, a declared package and a runs list";
    assert_eq!(shaped.err, refused(shape));
    assert!(path.err.contains("holds a `..` step"));
    assert_eq!(
        link.err,
        refused("--output '{dir}/alias/package.json' lies in '{dir}/alias', a symbolic link")
    );
    let absent = held("judge_refused_campaign_writable_output");
    assert_eq!((has_receipt(&absent), absent.err), (false, refused(shape)));
    let existing = held("judge_refused_campaign_existing_output");
    assert_eq!(existing.written.as_deref(), Some("sentinel\n"));
    assert!(has_receipt(&held(&format!("{CARRIED}/0"))));
}

fn absent_directory() -> Ran {
    let name = "judge_output_absent_directory";
    let (found, recorded) = held_but_err(name);
    let fault = members(field(row(name), "fault"));
    let text = string(field(fault, "text"));
    assert_eq!(
        (string(field(fault, "class")), string(field(fault, "errno"))),
        ("FileNotFoundError".to_owned(), "ENOENT".to_owned())
    );
    assert_eq!(
        text,
        crate::plants::files::strerror(&io::Error::from_raw_os_error(libc::ENOENT))
    );
    assert!(recorded.err.contains(&text), "{recorded:?}");
    assert_eq!(
        found.err,
        refused(&format!(
            "--output '{{dir}}/absent/package.json' is not written: the sibling's create: {text}"
        ))
    );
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
        ("manifest_without_value", CHECK_USAGE),
        ("unrecognized_ahead_of_reads", USAGE),
    ] {
        let found = held(name);
        assert_eq!(found.exit, 2, "{name}");
        assert!(found.err.starts_with(&format!("{usage}\n")), "{name}");
        assert_eq!(found.out, "", "{name}");
    }
    let word = held("negative_digits_ahead_of_the_word");
    assert!(word.err.contains("invalid choice: '-\u{665}'"));
    assert_eq!(held(&format!("{CARRIED}/2")).exit, 0);
    assert_eq!(held("judge_stdout").exit, 1);
    held_to(
        "judge_absent_campaign",
        " is unreadable: ",
        &refused(&format!("campaign '{{dir}}/absent.json' {UNREADABLE}")),
    );
    held_to(
        "check_absent_manifest",
        " is unreadable: ",
        &refused(&format!("manifest '{{dir}}/absent.json' {UNREADABLE}")),
    );
}

#[test]
fn an_empty_attachment_to_the_short_help_is_a_usage_fault() {
    for (name, usage, program) in [
        ("empty_short_help", USAGE, "recovery-packages"),
        (
            "check_empty_short_help",
            CHECK_USAGE,
            "recovery-packages check",
        ),
        (
            "judge_empty_short_help",
            JUDGE_USAGE,
            "recovery-packages judge",
        ),
    ] {
        let line = format!(
            "{usage}\n{program}: error: argument -h/--help: ignored explicit argument ''\n"
        );
        let (_, recorded) = own(name, 2, "", &line);
        assert_eq!(recorded.exit, 1, "{name}");
        assert_eq!(
            string(field(row(name), "raised")),
            "IndexError: string index out of range\n"
        );
    }
    assert_eq!(held("help").exit, 0);
    assert_eq!(held("check_help").exit, 0);
}

#[test]
fn the_stated_differences_give_the_entrys_own_outcome() {
    let (_, utf16) = own(
        "judge_utf16_campaign",
        2,
        "",
        &refused("campaign {dir}/campaign.json is not JSON: the bytes are not UTF-8 from byte 0"),
    );
    assert_eq!((utf16.exit, utf16.out), (1, held("judge_stdout").out));
    let (_, manifest) = own(
        "check_utf16_manifest",
        2,
        "",
        &refused("manifest {dir}/manifest.json is not JSON: the bytes are not UTF-8 from byte 0"),
    );
    assert_eq!(
        (manifest.exit, manifest.out),
        (0, held("check_manifest_given").out)
    );
    let (_, word) = own(
        "unknown_word_unassigned",
        2,
        "",
        &format!(
            "{USAGE}\nrecovery-packages: error: argument command: invalid choice: '\u{378}' (choose \
             from 'check', 'judge')\n"
        ),
    );
    assert!(word.err.contains(r"'\u0378'"));
    let (_, directory) = own(
        "judge_campaign_directory_unassigned",
        2,
        "",
        &refused("campaign '{dir}/\u{378}' is not a regular file"),
    );
    assert!(
        directory
            .err
            .contains(r"'{dir}/\u0378' is not a regular file")
    );
    for name in [
        "manifest_negative_digits",
        "manifest_negative_digits_attached",
    ] {
        let absent = refused(&format!("manifest '-\u{665}' {UNREADABLE}"));
        held_to(name, " is unreadable: ", &absent);
    }
    for (name, what) in [
        ("manifest_dashes", "manifest"),
        ("campaign_dashes", "campaign"),
    ] {
        let (_, dashes) = own(name, 2, "", &refused(&format!("{what} '--' {UNREADABLE}")));
        assert!(
            dashes.err.contains(&format!("{what} [] is unreadable: ")),
            "{name}"
        );
    }
}

/// The recorded manifest is nested `json::MAX_DEPTH` deep. The entry reads it and its manifest check
/// refuses the document, where the script refuses the text as no JSON. One level deeper, the entry's
/// reader refuses the text.
#[test]
fn a_manifest_nested_to_the_readers_bound_is_read_and_checked() {
    let name = "check_nested_manifest";
    let nested = |depth: usize| "[".repeat(depth) + &"]".repeat(depth);
    assert_eq!(
        string(field(members(field(row(name), "files")), "manifest.json")),
        nested(json::MAX_DEPTH)
    );
    let (_, script) = own(
        name,
        2,
        "",
        &refused("malformed hardware manifest: top-level keys"),
    );
    assert_eq!((script.exit, script.out.as_str()), (2, ""));
    let no_json = "recovery-packages: refused: manifest {dir}/manifest.json is not JSON: ";
    assert!(
        script.err.starts_with(no_json) && script.err.contains("recursion"),
        "{script:?}"
    );
    let scratch = Scratch::new("recovery-command");
    let manifest = scratch.0.join("manifest.json");
    create(&manifest, nested(json::MAX_DEPTH + 1).as_bytes());
    let args = [
        OsString::from("check"),
        OsString::from("--manifest"),
        manifest.clone().into_os_string(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = command(&top(), &args, &mut out, &mut err);
    let path = manifest.to_str().expect("a scratch path is UTF-8");
    assert_eq!(
        (exit, out.is_empty(), String::from_utf8(err).expect("UTF-8")),
        (
            2,
            true,
            refused(&format!(
                "manifest {path} is not JSON: nesting deeper than the reader takes at byte {}",
                json::MAX_DEPTH
            ))
        )
    );
}

#[test]
fn an_output_of_two_dashes_prints_the_receipt_and_writes_no_file() {
    let found = held("output_dashes");
    assert_eq!((found.exit, found.written.as_deref()), (1, None));
    assert_eq!(found.out, held("judge_stdout").out);
    assert!(
        fs::symlink_metadata("--").is_err(),
        "no entry named -- stands in the working directory"
    );
    assert!(has_receipt(&held(&format!("{CARRIED}/0"))));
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
    let scratch = Scratch::new("recovery-command");
    let written = write_run(&scratch.0, campaign("CR-1"), 1, &Run::new("CR-1"));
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

#[derive(Clone, Copy)]
enum Stream {
    Buffer,
    Fails,
    FlushFails,
    Short,
    Stops,
}

struct Sink {
    stream: Stream,
    bytes: Vec<u8>,
}

/// A `FlushFails` sink keeps the bytes it took ahead of its failing flush, a `Short` sink takes
/// seven bytes of each write at most, and a `Stops` sink accepts up to seven bytes while its buffer
/// is empty. Once the buffer contains bytes, every write returns `ENOSPC`.
impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let taken = match self.stream {
            Stream::Buffer | Stream::FlushFails => bytes.len(),
            Stream::Fails => return Err(io::Error::from_raw_os_error(libc::ENOSPC)),
            Stream::Short => bytes.len().min(7),
            Stream::Stops if self.bytes.is_empty() => bytes.len().min(7),
            Stream::Stops => return Err(io::Error::from_raw_os_error(libc::ENOSPC)),
        };
        self.bytes.extend_from_slice(&bytes[..taken]);
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.stream {
            Stream::FlushFails => Err(io::Error::from_raw_os_error(libc::ENOSPC)),
            _ => Ok(()),
        }
    }
}

fn sunk(row: &Object, out: Stream, err: Stream) -> (Inputs, u8, String, String) {
    let inputs = Inputs::of(row);
    let sink = |stream| Sink {
        stream,
        bytes: Vec::new(),
    };
    let (mut out, mut err) = (sink(out), sink(err));
    let exit = inputs.ran(row, &mut out, &mut err);
    let text = |sink: Sink| String::from_utf8(sink.bytes).expect("a stream is UTF-8");
    (inputs, exit, text(out), text(err))
}

fn exits_on(row: &Object, out: Stream, err: Stream) -> (u8, String, String) {
    let (_, exit, out, err) = sunk(row, out, err);
    (exit, out, err)
}

/// `exits` returns the exit and both streams of the row `name`, with the scratch directory and the
/// digests replaced by placeholders in both streams.
fn exits(name: &str, out: Stream, err: Stream) -> (u8, String, String) {
    let (inputs, exit, out, err) = sunk(row(name), out, err);
    (exit, inputs.placed(&out), inputs.placed(&err))
}

const FULL: &str = "recovery-packages: standard output: No space left on device (os error 28)\n";

#[test]
fn a_failing_stream_exits_120() {
    let carried = format!("{CARRIED}/2");
    for name in [carried.as_str(), "judge_stdout", "help"] {
        let (exit, out, err) = exits(name, Stream::Buffer, Stream::Buffer);
        assert!(exit < 2 && !out.is_empty() && err.is_empty(), "{name}");
        let found = exits(name, Stream::Fails, Stream::Buffer);
        assert_eq!(found, (120, String::new(), FULL.to_owned()), "{name}");
        let found = exits(name, Stream::FlushFails, Stream::Buffer);
        assert_eq!(found, (120, out.clone(), FULL.to_owned()), "{name}");
        for failing in [Stream::Fails, Stream::FlushFails] {
            assert_eq!(exits(name, failing, failing).0, 120, "{name}");
        }
        let short = exits(name, Stream::Short, Stream::Short);
        assert_eq!(short, (exit, out.clone(), err), "{name}");
        let stopped = exits(name, Stream::Stops, Stream::Buffer);
        assert_eq!(
            stopped,
            (120, out[..7].to_owned(), FULL.to_owned()),
            "{name}"
        );
    }
    for name in ["judge_refused_campaign", "absent_word"] {
        let (exit, out, err) = exits(name, Stream::Buffer, Stream::Buffer);
        assert_eq!(
            (exit, out.is_empty(), err.is_empty()),
            (2, true, false),
            "{name}"
        );
        let found = exits(name, Stream::Buffer, Stream::Fails);
        assert_eq!(found, (120, String::new(), String::new()), "{name}");
        let found = exits(name, Stream::Buffer, Stream::FlushFails);
        assert_eq!(found, (120, String::new(), err.clone()), "{name}");
        let short = exits(name, Stream::Short, Stream::Short);
        assert_eq!(short, (exit, out, err.clone()), "{name}");
        let stopped = exits(name, Stream::Buffer, Stream::Stops);
        assert_eq!(stopped, (120, String::new(), err[..7].to_owned()), "{name}");
    }
    let written = exits(&format!("{CARRIED}/0"), Stream::Fails, Stream::Buffer);
    assert_eq!(written, (1, String::new(), String::new()));
}

/// A recorded row whose `stdout_bytes` reaches `chunk` and passes `blksize` fails inside the script's
/// `try` with exit 2; a smaller one fails at the interpreter's exit with 120. The entry exits 120 for
/// each.
#[test]
fn a_full_standard_output_exits_120_on_either_side_of_the_scripts_buffer() {
    let Value::Array(rows) = recorded("stream_full") else {
        panic!("the stream rows are a list");
    };
    let mut over = Vec::new();
    for row in rows.iter().map(members) {
        let name = string(field(row, "name"));
        let bytes = number(field(row, "stdout_bytes"));
        let past = bytes >= number(field(row, "chunk")) && bytes > number(field(row, "blksize"));
        let recorded = string(field(row, "stderr"));
        assert!(recorded.contains("No space left on device"), "{name}");
        let refused = recorded.starts_with("recovery-packages: refused: ");
        let exit = number(field(row, "exit"));
        assert_eq!(
            (exit, refused),
            if past { (2, true) } else { (120, false) },
            "{name}"
        );
        let found = exits_on(row, Stream::Fails, Stream::Buffer);
        assert_eq!(found, (120, String::new(), FULL.to_owned()), "{name}");
        let printed = exits_on(row, Stream::Buffer, Stream::Buffer);
        assert_eq!(printed.1.len() as u64, bytes, "{name}");
        over.push(past);
    }
    assert_eq!(over, [false, false, true]);
}

#[test]
fn the_receipt_carries_the_packages_digest() {
    let name = format!("{CARRIED}/0");
    let (found, inputs) = ran_in(&name);
    assert_eq!(found.exit, 1);
    let text = fs::read_to_string(inputs.path().join("package.json")).expect("the receipt reads");
    let digest = string(field(&receipt(&text), "judge_sha256"));
    assert_eq!(Some(digest.as_str()), judges::digest("recovery_packages"));
    assert_ne!(Some(digest.as_str()), judges::digest("hit_gate"));
    assert_ne!(digest, string(recorded("judge_sha256")));
}

fn opened(path: &Path, write: bool) -> File {
    OpenOptions::new()
        .read(!write)
        .write(write)
        .create(write)
        .truncate(write)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn run_on(args: &[&str], out: &File, err: &File) -> u8 {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    command(
        &top(),
        &args,
        &mut Unbuffered(out.as_fd()),
        &mut Unbuffered(err.as_fd()),
    )
}

#[test]
fn a_stream_opened_for_reading_exits_120() {
    let scratch = Scratch::new("recovery-command");
    let (out_path, err_path) = (scratch.0.join("out"), scratch.0.join("err"));
    create(&out_path, b"");
    create(&err_path, b"");
    let (out, err) = (opened(&out_path, false), opened(&err_path, true));
    assert_eq!(run_on(&["check"], &out, &err), 120);
    let line = "recovery-packages: standard output: Bad file descriptor (os error 9)\n";
    assert_eq!(fs::read_to_string(&err_path).expect("reads"), line);
    let (out, err) = (opened(&out_path, true), opened(&err_path, false));
    assert_eq!(run_on(&[], &out, &err), 120);
    let (out, err) = (opened(&out_path, true), opened(&err_path, true));
    assert_eq!(run_on(&["check"], &out, &err), 0);
    assert_eq!(
        fs::read_to_string(&out_path).expect("reads"),
        Ran::of(row(&format!("{CARRIED}/2"))).out
    );
    assert_eq!(run_on(&[], &out, &err), 2);
    assert!(
        fs::read_to_string(&err_path)
            .expect("reads")
            .starts_with(USAGE)
    );
}

const ROLE: &str = "KESTRIKE_RECOVERY_COMMAND_ROLE";
const ROLE_FILTER: &str = "recovery_packages::command::tests::role_of_the_closed_streams";

#[test]
fn a_closed_stream_takes_every_byte() {
    let scratch = Scratch::new("recovery-command");
    let output =
        std::process::Command::new(std::env::current_exe().expect("the test executable is named"))
            .args(["--exact", ROLE_FILTER, "--test-threads=1"])
            .env(ROLE, &scratch.0)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .output()
            .expect("the role starts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(
        fs::read_to_string(scratch.0.join("result")).expect("the role wrote its result"),
        "closed 0 0 2"
    );
}

#[test]
fn role_of_the_closed_streams() {
    let started: Vec<String> = std::env::args().skip(1).collect();
    if started != ["--exact", ROLE_FILTER, "--test-threads=1"] {
        return;
    }
    let Some(scratch) = std::env::var_os(ROLE) else {
        return;
    };
    // SAFETY: `close` takes no pointer, and this process runs this case alone on one test thread, so
    // no other thread writes to descriptors 1 and 2 while `run` does.
    let closed = unsafe { (libc::close(1), libc::close(2)) };
    let state = if closed == (0, 0) { "closed" } else { "open" };
    let help = run(&top(), &[OsString::from("--help")]);
    let check = run(&top(), &[OsString::from("check")]);
    let usage = run(&top(), &[]);
    File::create_new(Path::new(&scratch).join("result"))
        .and_then(|mut result| write!(result, "{state} {help} {check} {usage}"))
        .expect("the result is written");
}

/// A directory opens for reading alone, so a write to a stream on it returns `EBADF`: the command exits
/// 120 if it writes to the directory descriptor. If it writes only to the other stream, `check` returns
/// 0 and an empty argument list returns 2. `judge` with `--output` writes the receipt to its path and
/// returns the receipt's exit with both streams on the directory.
#[test]
fn a_written_stream_on_a_directory_exits_120() {
    let scratch = Scratch::new("recovery-command");
    let (out_path, err_path) = (scratch.0.join("out"), scratch.0.join("err"));
    let out = File::create_new(&out_path).expect("the output file is new");
    let err = File::create_new(&err_path).expect("the error file is new");
    let directory = File::open(&scratch.0).expect("the directory opens for reading");
    assert_eq!(run_on(&["check"], &directory, &err), 120);
    let line = "recovery-packages: standard output: Bad file descriptor (os error 9)\n";
    assert_eq!(fs::read_to_string(&err_path).expect("reads"), line);
    assert_eq!(run_on(&[], &out, &directory), 120);
    assert_eq!(fs::read(&out_path).expect("reads"), b"");
    assert_eq!(run_on(&["check"], &out, &directory), 0);
    assert_eq!(
        fs::read_to_string(&out_path).expect("reads"),
        Ran::of(row(&format!("{CARRIED}/2"))).out
    );
    assert_eq!(run_on(&[], &directory, &err), 2);
    let usage = fs::read_to_string(&err_path).expect("reads");
    assert!(usage[line.len()..].starts_with(USAGE), "{usage}");
    let row = row(&format!("{CARRIED}/0"));
    let inputs = Inputs::of(row);
    let exit = inputs.ran(
        row,
        &mut Unbuffered(directory.as_fd()),
        &mut Unbuffered(directory.as_fd()),
    );
    assert_eq!(inputs.outcome(exit, b"", b""), Ran::of(row));
    assert!(has_receipt(&Ran::of(row)));
}

#[test]
fn the_default_manifest_stands_under_top() {
    let scratch = Scratch::new("recovery-command");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = command(&scratch.0, &[OsString::from("check")], &mut out, &mut err);
    let manifest = scratch.0.join(crate::hit_gate::MANIFEST);
    let manifest = manifest.to_str().expect("a scratch path is UTF-8");
    assert_eq!(
        (exit, out.is_empty(), String::from_utf8(err).expect("UTF-8")),
        (
            2,
            true,
            refused(&format!("manifest '{manifest}' {UNREADABLE}"))
        )
    );
    assert_eq!(held(&format!("{CARRIED}/2")).exit, 0);
}

#[test]
fn a_campaign_past_the_read_limit_is_refused_ahead_of_the_write() {
    let scratch = Scratch::new("recovery-command");
    let campaign = scratch.0.join("campaign.json");
    let made = File::create_new(&campaign)
        .unwrap_or_else(|error| panic!("{}: {error}", campaign.display()));
    sparse(&made, READ_LIMIT + 1);
    drop(made);
    let output = scratch.0.join("package.json");
    let args = ["judge", "--campaign", "", "--output", ""].map(OsString::from);
    let mut args = args.to_vec();
    args[2] = campaign.clone().into_os_string();
    args[4] = output.clone().into_os_string();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = command(&top(), &args, &mut out, &mut err);
    let path = campaign.to_str().expect("a scratch path is UTF-8");
    assert_eq!(
        (exit, out.is_empty(), String::from_utf8(err).expect("UTF-8")),
        (
            2,
            true,
            refused(&format!("campaign '{path}' exceeds {READ_LIMIT} bytes"))
        )
    );
    assert!(fs::symlink_metadata(&output).is_err());
    assert!(has_receipt(&held(&format!("{CARRIED}/0"))));
}

/// `judged_with` writes the repeat and the campaign of the carried row into a scratch directory, the
/// campaign's budget replaced by `budget`, and judges it. When `output` is `Some(path)`,
/// `judged_with` passes `inputs.path().join(path)` to `--output`. It returns the exit, both streams
/// and the directory.
fn judged_with(budget: &str, output: Option<&str>) -> (u8, String, String, Inputs) {
    let row = row(&format!("{CARRIED}/0"));
    let inputs = Inputs::of(row);
    let campaign = inputs.path().join("campaign.json");
    let text = regular_bytes(&campaign).expect("the campaign is a regular file");
    let text = String::from_utf8(text).expect("the campaign is UTF-8");
    let budget_of = r#""budget_usd": 40"#;
    assert_eq!(text.matches(budget_of).count(), 1);
    crate::recovery_packages::repeat_support::rewrite(
        &campaign,
        text.replace(budget_of, &format!(r#""budget_usd": {budget}"#))
            .as_bytes(),
    );
    let mut args = vec![
        OsString::from("judge"),
        OsString::from("--campaign"),
        campaign.into_os_string(),
    ];
    if let Some(output) = output {
        args.push(OsString::from("--output"));
        args.push(inputs.path().join(output).into_os_string());
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = command(&top(), &args, &mut out, &mut err);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("a stream is UTF-8");
    (exit, text(out), text(err), inputs)
}

/// A path that ends in `--` names a file, where an `--output` of exactly `--` prints the receipt.
#[test]
fn an_output_that_ends_in_two_dashes_is_written() {
    let (exit, out, err, inputs) = judged_with("40", Some("out--"));
    assert_eq!((exit, out.as_str(), err.as_str()), (1, "", ""));
    let written =
        regular_bytes(&inputs.path().join("out--")).expect("the receipt is a regular file");
    let written = String::from_utf8(written).expect("the receipt is UTF-8");
    assert_eq!(
        inputs.placed(&written),
        Ran::of(row("judge_stdout")).out,
        "the file holds the receipt that the command prints with no --output"
    );
}

#[test]
fn the_campaigns_parse_takes_an_integer_of_4300_digits_and_a_float_of_any_length() {
    let digits = |count: usize| "1".repeat(count);
    let (exit, out, err, _) = judged_with(&digits(4300), None);
    assert_eq!((exit, err.as_str()), (1, ""));
    assert!(out.contains("\"verdict\": "), "{out}");
    let (exit, out, err, inputs) = judged_with(&digits(4301), None);
    assert_eq!((exit, out.as_str()), (2, ""));
    let campaign = regular_bytes(&inputs.path().join("campaign.json")).expect("a regular file");
    let campaign = String::from_utf8(campaign).expect("the campaign is UTF-8");
    let key = r#""budget_usd": "#;
    let token = campaign.find(key).expect("the campaign holds its budget") + key.len();
    assert_eq!(
        inputs.placed(&err),
        refused(&format!(
            "campaign {{dir}}/campaign.json is not JSON: an integer of more digits than the \
             reader takes at byte {token}"
        ))
    );
    for float in [
        format!("{}.5", digits(5000)),
        format!("0.{}", digits(5000)),
        format!("1e{}", digits(5000)),
    ] {
        let (exit, out, err, _) = judged_with(&float, None);
        assert_eq!((exit, err.as_str()), (1, ""), "{}", &float[..8]);
        assert!(out.contains("\"verdict\": "), "{out}");
    }
}

#[test]
fn a_stream_on_a_full_device_exits_120() {
    let scratch = Scratch::new("recovery-command");
    let (out_path, err_path) = (scratch.0.join("out"), scratch.0.join("err"));
    let out = File::create_new(&out_path).expect("the output file is new");
    let err = File::create_new(&err_path).expect("the error file is new");
    let full = OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full opens for writing");
    let device = full.metadata().expect("the opened device has a status");
    assert!(device.file_type().is_char_device(), "/dev/full is a device");
    assert_eq!(
        (libc::major(device.rdev()), libc::minor(device.rdev())),
        (1, 7),
        "/dev/full is the full device"
    );
    assert_eq!(run_on(&["check"], &full, &err), 120);
    assert_eq!(fs::read_to_string(&err_path).expect("reads"), FULL);
    assert_eq!(run_on(&[], &out, &full), 120);
    assert_eq!(fs::read(&out_path).expect("reads"), b"");
    assert_eq!(run_on(&["check"], &out, &full), 0);
    assert_eq!(
        fs::read_to_string(&out_path).expect("reads"),
        Ran::of(row(&format!("{CARRIED}/2"))).out
    );
}

#[test]
fn a_campaign_whose_value_finds_no_room_is_refused_and_the_earlier_receipt_stays() {
    let scratch = Scratch::new("recovery-unfit");
    let (path, output) = (
        scratch.0.join("campaign.json"),
        scratch.0.join("package.json"),
    );
    let empty = json::line(&Value::Object(campaign_of("CR-1", Vec::new())));
    let zeros = vec!["0"; 1_000_000].join(",");
    let text = empty.replace("\"runs\": []", &format!("\"runs\": [{zeros}]"));
    assert_ne!(text, empty, "the campaign lists its runs");
    create(&path, empty.as_bytes());
    create(&output, b"earlier\n");
    let args: Vec<OsString> = vec![
        "judge".into(),
        "--campaign".into(),
        path.clone().into(),
        "--output".into(),
        output.clone().into(),
    ];
    let ran = |limit: usize| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = limited(limit, || command(&top(), &args, &mut out, &mut err));
        assert_eq!(names_in(&scratch.0), ["campaign.json", "package.json"]);
        let kept = fs::read(&output).expect("the receipt reads") == b"earlier\n";
        (exit, out, String::from_utf8(err).expect("UTF-8"), kept)
    };
    assert_eq!(
        ran(UNFIT_LIMIT),
        (1, Vec::new(), String::new(), false),
        "the campaign without its padding is judged under the limit and its receipt written"
    );
    rewrite(&path, text.as_bytes());
    rewrite(&output, b"earlier\n");
    assert_eq!(
        ran(UNFIT_LIMIT),
        (
            2,
            Vec::new(),
            "recovery-packages: refused: \n".to_owned(),
            true
        )
    );
    assert_eq!(
        ran(usize::MAX),
        (
            2,
            Vec::new(),
            refused(
                "the campaign lists 1000000 runs, more than the 64 repeats a package may declare"
            ),
            true
        )
    );
}

/// A campaign file laid sparse at twice the limit, under the read's own cap: under the limit the
/// read of the file finds no room ahead of its parse, and `judge` exits 2 with the tool's fixed
/// line, an empty standard output and the earlier receipt kept. The campaign at its own length is
/// read and judged under the same limit, and with room the long file is read and refused by its
/// parse.
#[test]
fn a_campaign_whose_file_finds_no_room_is_refused_and_the_earlier_receipt_stays() {
    let scratch = Scratch::new("recovery-unfit-file");
    let (path, output) = (
        scratch.0.join("campaign.json"),
        scratch.0.join("package.json"),
    );
    let empty = json::line(&Value::Object(campaign_of("CR-1", Vec::new())));
    create(&path, empty.as_bytes());
    create(&output, b"earlier\n");
    let args: Vec<OsString> = vec![
        "judge".into(),
        "--campaign".into(),
        path.clone().into(),
        "--output".into(),
        output.clone().into(),
    ];
    let ran = |limit: usize| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = limited(limit, || command(&top(), &args, &mut out, &mut err));
        assert_eq!(names_in(&scratch.0), ["campaign.json", "package.json"]);
        let kept = fs::read(&output).expect("the receipt reads") == b"earlier\n";
        (exit, out, String::from_utf8(err).expect("UTF-8"), kept)
    };
    assert_eq!(
        ran(UNFIT_LIMIT),
        (1, Vec::new(), String::new(), false),
        "the campaign at its own length is judged under the limit and its receipt written"
    );
    let long = 2 * UNFIT_LIMIT as u64;
    assert!(long <= READ_LIMIT, "the file stands under the read's cap");
    let opened = OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("the campaign opens for writing");
    sparse(&opened, long);
    rewrite(&output, b"earlier\n");
    assert_eq!(
        ran(UNFIT_LIMIT),
        (
            2,
            Vec::new(),
            "recovery-packages: refused: \n".to_owned(),
            true
        )
    );
    let (exit, out, err, kept) = ran(usize::MAX);
    assert_eq!((exit, out, kept), (2, Vec::new(), true));
    assert!(
        err.starts_with("recovery-packages: refused: ") && err.contains(" is not JSON: "),
        "with room the long file is read and refused by its parse: {err}"
    );
}

/// A fault that a read has just returned for want of room goes to `refused` under a limit that
/// refuses every request of the allocator: the line is the tool's fixed text in one write and one
/// flush, exit 2, with no byte asked. A stream that takes the whole line and fails its flush
/// alone gives 120.
#[test]
fn the_fault_of_a_read_that_found_no_room_is_one_write_of_the_fixed_line_and_asks_nothing() {
    let fault = starved_read();
    assert!(fault.is_unfit(), "{fault:?}");
    let (mut taking, mut unflushed) = (Counted::taking(), Counted::unflushed());
    let ((written, failed), bytes) = limited(0, || {
        asked(|| {
            (
                super::refused(&mut taking, &fault),
                super::refused(&mut unflushed, &fault),
            )
        })
    });
    let line = &b"recovery-packages: refused: \n"[..];
    assert_eq!(written, 2, "the written line's exit");
    assert_eq!(
        taking.seen(),
        (line, 1, 1),
        "the line, its writes and flushes"
    );
    assert_eq!(failed, 120, "the failed flush's exit");
    assert_eq!(
        unflushed.seen(),
        (line, 1, 1),
        "the line, its writes and flushes"
    );
    assert_eq!(bytes, 0, "bytes asked");
}

/// Under a limit that refuses every request of the allocator, the command's `refused` writes the
/// line of a marked refusal and returns 2, returns 120 where the stream refuses the write, and asks
/// for no byte.
#[test]
fn the_refusal_line_for_no_room_asks_nothing_of_the_allocator() {
    let mark = Refusal::unfit();
    let mut err = Vec::with_capacity(64);
    let mut full = Sink {
        stream: Stream::Fails,
        bytes: Vec::new(),
    };
    let ((taken, failed), bytes) = limited(0, || {
        asked(|| {
            (
                super::refused(&mut err, &mark),
                super::refused(&mut full, &mark),
            )
        })
    });
    assert_eq!(taken, 2, "the written line's exit");
    assert_eq!(
        std::str::from_utf8(&err),
        Ok("recovery-packages: refused: \n")
    );
    assert_eq!(failed, 120, "the failed write's exit");
    assert_eq!(bytes, 0, "bytes asked");
}
