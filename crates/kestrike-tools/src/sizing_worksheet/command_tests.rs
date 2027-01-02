use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::{
    CHECK_HELP, CHECK_USAGE, EVALUATE_HELP, EVALUATE_USAGE, HELP, USAGE, Unbuffered, command,
    refused, run, unresolved,
};
use crate::environ::set;
use crate::fixtures::tests::script;
use crate::heap::{asked, limited, refusals};
use crate::hit_gate::test_support::{UNFIT_LIMIT, padded, repeated};
use crate::hit_gate::{Form, ObligationIds, Refusal, read_document};
use crate::json::{self, Object, Value};
use crate::judges;
use crate::measurement_frame::frame_support::{edited, written as added};
use crate::measurement_frame::test_support::{items, members, shell_word};
use crate::measurement_frame::tracked_tree::{
    environ, sources as tree_sources, starts as log_lines,
};
use crate::measurement_frame::{Sources, load};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::sizing_worksheet::check_support::command_support::{
    OneTree, below, input, made, one_tree, recorded,
};
use crate::sizing_worksheet::check_support::word;
use crate::sizing_worksheet::evaluate_support::self_test_text;
use crate::sizing_worksheet::{COUNTS, Constants, check};
use crate::text::Text;

const TOKEN: &str = "{dir}";

const FILES: [(&str, &str); 6] = [
    ("manifest", "manifest.json"),
    ("worksheet", "worksheet.json"),
    ("frame", "records/frame.json"),
    ("statistics", "records/statistics.json"),
    ("policy", "records/policy.json"),
    ("log", "records/revisions.json"),
];

fn about(name: &str) -> String {
    word(
        members(recorded("recorded"))
            .get(name)
            .unwrap_or_else(|| panic!("the recorded document's first member holds {name}")),
    )
    .to_owned()
}

fn row(name: &str) -> &'static Object {
    items(recorded("rows"))
        .iter()
        .map(members)
        .find(|row| row.get("name").map(word) == Some(name))
        .unwrap_or_else(|| panic!("the document holds the row {name:?}"))
}

fn edited_text(text: &str) -> String {
    items(recorded("edits"))
        .iter()
        .fold(text.to_owned(), |text, edit| {
            let pair = items(edit);
            text.replace(word(&pair[0]), word(&pair[1]))
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Receipt {
    Admitted,
    Recorded,
}

struct Inputs {
    scratch: Scratch,
    receipt: String,
    inputs: String,
}

fn frame_judge() -> &'static str {
    judges::digest("measurement_frame").expect("the frame is a judge")
}

fn worksheet_judge() -> &'static str {
    judges::digest("sizing_worksheet").expect("the worksheet is a judge")
}

impl Inputs {
    fn of(row: &Object, receipt: Receipt) -> Self {
        let scratch = Scratch::new("sizing-command");
        let directory = scratch
            .0
            .to_str()
            .expect("a scratch path is UTF-8")
            .to_owned();
        assert!(
            directory.bytes().all(
                |byte| (byte == b' ' || byte.is_ascii_graphic()) && !b"\"\\'{}".contains(&byte)
            ),
            "the scratch path {directory} is written in JSON and in a sentence as it stands"
        );
        made(&scratch.0.join("records"));
        let listed = |member: &str| row.get(member).map_or(&[][..], items);
        let named = |member: &str, name: &str| {
            row.get(member)
                .and_then(|texts| members(texts).get(name))
                .map(word)
        };
        for (name, file) in FILES {
            let path = scratch.0.join(file);
            if listed("directories")
                .iter()
                .any(|entry| word(entry) == name)
            {
                made(&path);
                continue;
            }
            let mut text = match row.get("edits").and_then(|edits| members(edits).get(name)) {
                Some(steps) => {
                    let mut document = json::parse_unique(input(name)).expect("an input is JSON");
                    edited(&mut document, steps);
                    if name == "log" {
                        json::line(&document)
                    } else {
                        self_test_text(&document)
                    }
                }
                None => input(name).to_owned(),
            };
            if let Some(replaced) = named("replaced", name) {
                replaced.clone_into(&mut text);
            }
            text.push_str(named("appended", name).unwrap_or_default());
            added(&path, text.as_bytes());
        }
        let evidence = members(recorded("evidence"));
        for (name, _) in evidence.iter() {
            below(&name.to_string());
        }
        let recorded_receipt = word(evidence.get("f3").expect("the evidence holds the receipt"));
        let judge = about("measurement_frame_sha256");
        assert_eq!(recorded_receipt.matches(&judge).count(), 1);
        let receipt = match receipt {
            Receipt::Admitted => recorded_receipt.replace(&judge, frame_judge()),
            Receipt::Recorded => recorded_receipt.to_owned(),
        };
        let mut inputs = String::new();
        for (name, text) in evidence.iter() {
            let name = name.to_string();
            let text = match name.as_str() {
                "f3" => receipt.clone(),
                "f14" => {
                    let digest = about("receipt_sha256");
                    assert_eq!(word(text).matches(&digest).count(), 1);
                    word(text).replace(&digest, &hexdigest(receipt.as_bytes()))
                }
                _ => word(text).to_owned(),
            }
            .replace(TOKEN, &directory);
            if name == "f14" {
                inputs.clone_from(&text);
            }
            added(&scratch.0.join(&name), text.as_bytes());
        }
        if let Some(link) = row.get("linked") {
            below(word(link));
            std::os::unix::fs::symlink("records", scratch.0.join(word(link)))
                .expect("the link is made");
        }
        Self {
            scratch,
            receipt,
            inputs,
        }
    }

    fn path(&self) -> &str {
        self.scratch.0.to_str().expect("a scratch path is UTF-8")
    }

    fn placed(&self, text: &str) -> String {
        text.replace("{inputs_sha256}", &hexdigest(self.inputs.as_bytes()))
            .replace("{judge_sha256}", worksheet_judge())
            .replace("{receipt_sha256}", &hexdigest(self.receipt.as_bytes()))
            .replace(TOKEN, self.path())
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Ran {
    exit: u8,
    out: String,
    err: String,
    written: Option<String>,
}

fn invoked(
    top: &Path,
    args: &[String],
    sources: &mut Sources,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    command(top, &args, sources, out, err)
}

/// `ran` runs the command with the thread's limit lifted, so a case that needs a limit calls
/// [`ran_within`].
fn ran(args: &[String], sources: &mut Sources, inputs: &Inputs) -> Ran {
    ran_within(usize::MAX, args, sources, inputs)
}

/// `ran_within` runs the command alone with `limit` as the thread's limit and reads the streams and
/// the output file after `limited` returns.
fn ran_within(limit: usize, args: &[String], sources: &mut Sources, inputs: &Inputs) -> Ran {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let top = sources.root().to_path_buf();
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let exit = limited(limit, || command(&top, &args, sources, &mut out, &mut err));
    let written = match std::fs::read_to_string(inputs.scratch.0.join("out.json")) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("the output reads: {error}"),
    };
    Ran {
        exit,
        out: String::from_utf8(out).expect("the output is UTF-8"),
        err: String::from_utf8(err).expect("the error stream is UTF-8"),
        written,
    }
}

fn recorded_args(row: &Object, inputs: &Inputs) -> Vec<String> {
    items(row.get("args").expect("a row holds its arguments"))
        .iter()
        .map(|arg| word(arg).replace(TOKEN, inputs.path()))
        .collect()
}

fn expected(row: &Object, inputs: &Inputs) -> Ran {
    let stream = |name: &str| match row.get(name) {
        Some(Value::String(text)) => {
            inputs.placed(&edited_text(text.to_str().expect("a stream is UTF-8")))
        }
        other => panic!("a row holds {name} as a text, not {other:?}"),
    };
    let exit = match row.get("exit") {
        Some(Value::Integer(exit)) => exit.to_string().parse().expect("an exit fits a byte"),
        other => panic!("a row holds its exit, not {other:?}"),
    };
    Ran {
        exit,
        out: stream("stdout"),
        err: stream("stderr"),
        written: row.get("written").map(|text| inputs.placed(word(text))),
    }
}

/// Successful `check` output with open items ends with the scratch worksheet's path and SHA-256
/// digest in `staged`.
fn staged_text(inputs: &Inputs) -> String {
    let path = format!("{}/worksheet.json", inputs.path());
    let sha256 = hexdigest(&std::fs::read(&path).expect("the scratch worksheet reads"));
    format!(
        ",\n \"staged\": {{\n  \"sha256\": \"{sha256}\",\n  \"worksheet\": \"{path}\"\n }}\n}}\n"
    )
}

/// `replayed_row` returns successful open-item `check` output in recorded-row form, with the
/// scratch-specific `staged` field removed.
fn replayed_row(name: &str, sources: &mut Sources) -> Ran {
    let row = row(name);
    let inputs = Inputs::of(row, Receipt::Admitted);
    let mut found = ran(&recorded_args(row, &inputs), sources, &inputs);
    if found.exit == 0 && found.out.starts_with("{\n \"open\"") {
        let staged = staged_text(&inputs);
        let ahead = found
            .out
            .strip_suffix(&staged)
            .unwrap_or_else(|| panic!("{name}: {} ends with {staged}", found.out));
        found.out = format!("{ahead}\n}}\n");
    }
    assert_eq!(found, expected(row, &inputs), "{name}");
    found
}

fn loaded(inputs: &Inputs) -> (crate::measurement_frame::Records, Value, Value) {
    let (records, log) =
        load(&inputs.scratch.0.join("records")).expect("the recorded records load");
    let (manifest, _) = read_document(&inputs.scratch.0.join("manifest.json"), Form::Text)
        .expect("the recorded manifest reads");
    let qualification = members(&manifest)
        .get("qualification")
        .expect("the manifest holds its qualification")
        .clone();
    (records, log, qualification)
}

#[test]
fn the_frame_s_check_passes_over_the_one_tree() {
    let tree = one_tree();
    let inputs = Inputs::of(row("check"), Receipt::Admitted);
    let (records, log, qualification) = loaded(&inputs);
    let unread = tree.unread();
    assert!(tree.framed.iter().all(|digest| unread.contains(digest)));
    crate::measurement_frame::check(&mut tree.sources(), &records, &log, &qualification, None)
        .unwrap_or_else(|refusal| panic!("the frame's check passes over the one tree: {refusal}"));
    let unread = tree.unread();
    assert_eq!(
        tree.framed
            .iter()
            .filter(|digest| unread.contains(digest))
            .collect::<Vec<_>>(),
        Vec::<&String>::new()
    );
}

#[test]
fn the_worksheet_s_check_gives_the_recorded_open_items_over_the_one_tree() {
    let tree = one_tree();
    let inputs = Inputs::of(row("check"), Receipt::Admitted);
    let (records, _, _) = loaded(&inputs);
    let worksheet = json::parse_unique(input("worksheet")).expect("the worksheet is JSON");
    let open = check(
        &worksheet,
        &records,
        &mut tree.sources(),
        &mut Constants::new(),
        &COUNTS,
    )
    .unwrap_or_else(|refusal| panic!("the worksheet's check passes over the one tree: {refusal}"));
    let printed = json::parse_unique(word(row("check").get("stdout").expect("a stream")))
        .expect("the recorded output is JSON");
    let recorded: Vec<Value> = items(members(&printed).get("open").expect("an open list")).to_vec();
    assert_eq!(
        open.into_iter().map(Value::String).collect::<Vec<_>>(),
        recorded
    );
}

struct Starts {
    _scratch: Scratch,
    log: PathBuf,
}

fn watched(tree: &OneTree) -> (Sources, Starts) {
    let scratch = Scratch::new("sizing-command-starts");
    let log = scratch.0.join("starts.log");
    let bin = scratch.0.join("bin");
    made(&bin);
    let mut environ = environ();
    let path = crate::environ::get(&environ, "PATH")
        .cloned()
        .expect("the case's environment holds a PATH");
    let git = std::env::split_paths(&path)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join("git"))
        .find(|candidate| {
            std::fs::metadata(candidate)
                .is_ok_and(|status| status.is_file() && status.permissions().mode() & 0o111 != 0)
        })
        .expect("git stands on the PATH");
    let wrapper = |name: &str, target: &Path| {
        let at = bin.join(name);
        script(
            &at,
            &format!(
                "#!/bin/sh\necho {name} >> {}\nexec {} \"$@\"\n",
                shell_word(&log),
                shell_word(target)
            ),
        );
        at
    };
    let cargo = wrapper("cargo", &tree.stand_ins.cargo);
    wrapper("git", &git);
    let searched =
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&path)))
            .expect("the search path joins");
    set(&mut environ, "PATH", searched);
    let sources = Sources::new(tree.root.clone(), tree.root.clone(), environ)
        .with_cargo(cargo.into_os_string());
    (
        sources,
        Starts {
            _scratch: scratch,
            log,
        },
    )
}

fn idle(rows: &[&str], control: &str) {
    let tree = one_tree();
    let (mut sources, starts) = watched(&tree);
    let replies = tree.unread();
    assert!(!replies.is_empty());
    for name in rows {
        replayed_row(name, &mut sources);
        assert_eq!(tree.unread(), replies, "{name}");
        assert_eq!(log_lines(&starts.log), Vec::<String>::new(), "{name}");
    }
    replayed_row(control, &mut sources);
    assert_eq!(tree.unread(), Vec::<String>::new(), "{control}");
    let lines = log_lines(&starts.log);
    assert!(!lines.is_empty(), "{control}");
    for program in ["git", "cargo"] {
        assert_eq!(
            lines.iter().filter(|line| *line == program).count(),
            1,
            "{control}: {lines:?}"
        );
    }
}

#[test]
fn the_cli_validates_the_records_checks_and_evaluates_and_refuses_with_exit_2() {
    let tree = one_tree();
    let mut sources = tree.sources();
    let checked = replayed_row("check", &mut sources);
    assert_eq!(checked.exit, 0);
    let printed = json::parse_unique(&checked.out).expect("the output is JSON");
    assert!(
        items(members(&printed).get("open").expect("an open list")).contains(&Value::String(
            Text::from("scenario standby-takeover records no quantile")
        ))
    );
    let row = row("evaluate to a file");
    let inputs = Inputs::of(row, Receipt::Admitted);
    let found = ran(&recorded_args(row, &inputs), &mut sources, &inputs);
    assert_eq!(found, expected(row, &inputs));
    let written = json::parse_unique(found.written.as_deref().expect("the output is written"))
        .expect("the output is JSON");
    let digest = |name: &str| members(&written).get(name).map(word).map(str::to_owned);
    assert_eq!(
        digest("inputs_sha256"),
        Some(hexdigest(inputs.inputs.as_bytes()))
    );
    assert_eq!(
        digest("worksheet_sha256"),
        Some(hexdigest(input("worksheet").as_bytes()))
    );
    assert_eq!(found.exit, 0);
    let bad = replayed_row("a value off its kind", &mut sources);
    assert_eq!(bad.exit, 2);
    assert!(
        bad.err
            .contains("volume_bandwidth, which is no measured input")
    );
    let unlogged = replayed_row("a frame record one byte longer", &mut sources);
    assert_eq!(unlogged.exit, 2);
    assert!(unlogged.err.contains("is not its last logged revision"));
    idle(
        &[
            "a frame record one byte longer",
            "a frame record one byte longer under evaluate",
        ],
        "check",
    );
}

fn own(name: &str, sources: &mut Sources, split: &str, line: &str) {
    let row = row(name);
    let inputs = Inputs::of(row, Receipt::Admitted);
    let found = ran(&recorded_args(row, &inputs), sources, &inputs);
    let script = expected(row, &inputs);
    assert_eq!(
        (found.exit, &found.out, &found.written),
        (script.exit, &script.out, &script.written),
        "{name}"
    );
    let head = |text: &str| {
        text.split_once(split)
            .unwrap_or_else(|| panic!("{name}: {text:?} holds {split:?}"))
            .0
            .to_owned()
    };
    assert_eq!(head(&found.err), head(&script.err), "{name}");
    assert_eq!(found.err, inputs.placed(line), "{name}");
}

#[test]
fn the_usage_and_help_texts_are_the_recorded_ones_under_the_edit() {
    let texts = members(recorded("texts"));
    for (key, entry) in [
        ("usage", USAGE),
        ("help", HELP),
        ("check usage", CHECK_USAGE),
        ("check help", CHECK_HELP),
        ("evaluate usage", EVALUATE_USAGE),
        ("evaluate help", EVALUATE_HELP),
    ] {
        let text = word(texts.get(key).expect("the document holds each text"));
        assert_ne!(edited_text(text), text, "{key}");
        assert_eq!(edited_text(text), entry, "{key}");
    }
}

#[test]
fn help_at_both_levels_prints_the_recorded_text_and_starts_nothing() {
    idle(
        &[
            "help",
            "long top help",
            "check help",
            "evaluate help",
            "help over a refused worksheet",
            "top help alone",
            "evaluate help with no inputs",
        ],
        "check",
    );
}

#[test]
fn an_absent_or_unknown_word_and_a_missing_or_foreign_option_are_usage_faults() {
    idle(
        &[
            "no command",
            "another word",
            "no inputs",
            "no inputs over a refused worksheet",
            "check with the inputs of evaluate",
            "check with the output of evaluate",
            "an option with no value",
            "an empty attachment to the long help of check",
        ],
        "evaluate to standard output",
    );
}

/// The head's member `receipt_sha256` is the SHA-256 of the receipt the evidence holds as `f3`.
/// [`Inputs::of`] writes the digest of the receipt it plants over the head's pin in the inputs
/// file, so each case that plants its inputs through it passes a head whose pin, with its one
/// copy in the inputs file, is the digest of other bytes than the recorded receipt's, as a pin
/// that a change of the receipt's bytes left behind.
#[test]
fn the_head_pins_the_bytes_of_the_recorded_receipt() {
    let evidence = members(recorded("evidence"));
    let receipt = word(evidence.get("f3").expect("the evidence holds the receipt"));
    assert_eq!(about("receipt_sha256"), hexdigest(receipt.as_bytes()));
}

/// `f18`, the inputs file of the two rows whose value is off its kind, names `f17` as its receipt.
/// The command refuses both rows that take `f18` before it checks the receipt.
/// If `f18` holds a stale digest for `f17`, every replay passes and the `sha256` assertion fails.
#[test]
fn the_second_inputs_file_names_the_bytes_of_the_second_receipt() {
    let evidence = members(recorded("evidence"));
    let held = |name: &str| {
        word(
            evidence
                .get(name)
                .unwrap_or_else(|| panic!("the evidence holds {name}")),
        )
    };
    let inputs = json::parse_unique(held("f18")).expect("the second inputs file is JSON");
    let receipt = members(
        members(&inputs)
            .get("receipt")
            .expect("the second inputs file names its receipt"),
    );
    assert_eq!(receipt.get("path").map(word), Some("{dir}/f17"));
    assert_eq!(
        receipt.get("sha256").map(word),
        Some(hexdigest(held("f17").as_bytes()).as_str()),
        "the digest in f18 follows a change of the bytes of f17"
    );
}

#[test]
fn a_receipt_of_the_frame_script_s_digest_is_not_admitted_beside_the_frame_s_own() {
    let tree = one_tree();
    let mut sources = tree.sources();
    let row = row("evaluate to standard output");
    let mut outputs = Vec::new();
    for receipt in [Receipt::Recorded, Receipt::Admitted] {
        let inputs = Inputs::of(row, receipt);
        let found = ran(&recorded_args(row, &inputs), &mut sources, &inputs);
        assert_eq!((found.exit, found.err.as_str()), (0, ""));
        let printed = json::parse_unique(&found.out).expect("the output is JSON");
        let stated = json::parse_unique(&inputs.receipt).expect("the receipt is JSON");
        let judge = word(members(&stated).get("judge_sha256").expect("a judge")).to_owned();
        outputs.push((printed, judge));
    }
    let reasons = |printed: &Value| {
        items(
            members(printed)
                .get("receipt_reasons")
                .expect("the reasons"),
        )
        .to_vec()
    };
    let reason = "the receipt was judged by another measurement-frame.py or manifest than the committed ones";
    assert_eq!(
        reasons(&outputs[0].0),
        vec![Value::String(Text::from(reason))]
    );
    assert_eq!(outputs[0].1, about("measurement_frame_sha256"));
    assert_eq!(reasons(&outputs[1].0), Vec::<Value>::new());
    assert_eq!(outputs[1].1, frame_judge());
    for (printed, _) in &outputs {
        assert_eq!(
            members(printed).get("judge_sha256").map(word),
            Some(worksheet_judge())
        );
    }
    assert_ne!(frame_judge(), worksheet_judge());
}

/// `within` runs `call` on a thread whose working directory is `directory`, which leaves the test
/// process's own working directory as it is.
fn within<T: Send>(directory: &Path, call: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds
                // its own working directory.
                let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
                assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
                std::env::set_current_dir(directory).expect("the thread enters its directory");
                call()
            })
            .join()
            .expect("the thread's call returns")
    })
}

fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| {
            let name = entry.expect("an entry reads").file_name();
            name.to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn evaluate_prints_to_standard_output_for_an_absent_or_empty_output() {
    let tree = one_tree();
    let mut sources = tree.sources();
    let file = replayed_row("evaluate to a file", &mut sources);
    assert!(file.out.is_empty() && file.written.is_some());
    for name in [
        "evaluate to standard output",
        "evaluate with an empty output",
    ] {
        let found = replayed_row(name, &mut sources);
        assert_eq!(found.written, None, "{name}");
        assert!(found.out.starts_with("{\n \"envelope\""), "{name}");
    }
    let name = "evaluate to an output of two dashes attached";
    let cwd = Scratch::new("sizing-command-cwd");
    added(&cwd.0.join("--"), b"kept\n");
    let found = within(&cwd.0, || replayed_row(name, &mut sources));
    assert!(found.out.starts_with("{\n \"envelope\""), "{name}");
    assert_eq!(names(&cwd.0), ["--"]);
    assert_eq!(
        std::fs::read(cwd.0.join("--")).expect("`--` reads"),
        b"kept\n"
    );
    let row = row(name);
    let inputs = Inputs::of(row, Receipt::Admitted);
    let args: Vec<String> = recorded_args(row, &inputs)
        .into_iter()
        .map(|arg| {
            if arg == "--output=--" {
                "--output=./--".to_owned()
            } else {
                arg
            }
        })
        .collect();
    let into = within(&cwd.0, || ran(&args, &mut sources, &inputs));
    assert_eq!((into.exit, into.out.as_str()), (0, ""));
    assert!(
        std::fs::read_to_string(cwd.0.join("--"))
            .expect("`--` reads")
            .starts_with("{\n \"envelope\"")
    );
    replayed_row("evaluate by unique prefixes", &mut sources);
    assert_eq!(
        replayed_row("check by unique prefixes", &mut sources).out,
        replayed_row("check", &mut sources).out
    );
}

#[test]
fn evaluate_hashes_the_worksheet_bytes_it_reads() {
    let tree = one_tree();
    let mut sources = tree.sources();
    let digest = |found: &Ran| {
        let printed = json::parse_unique(&found.out).expect("the output is JSON");
        word(members(&printed).get("worksheet_sha256").expect("a digest")).to_owned()
    };
    let longer = replayed_row("evaluate over a worksheet one byte longer", &mut sources);
    let plain = replayed_row("evaluate to standard output", &mut sources);
    assert_eq!(
        digest(&longer),
        hexdigest(format!("{}\n", input("worksheet")).as_bytes())
    );
    assert_eq!(digest(&plain), hexdigest(input("worksheet").as_bytes()));
}

#[test]
fn a_refused_inputs_file_comes_ahead_of_a_refused_worksheet() {
    let tree = one_tree();
    let mut sources = tree.sources();
    let inputs = replayed_row(
        "a refused inputs file ahead of a refused worksheet",
        &mut sources,
    );
    let worksheet = replayed_row("a refused worksheet", &mut sources);
    assert!(inputs.err.contains("refused: inputs file "));
    assert!(worksheet.err.contains("refused: sizing worksheet "));
    own(
        "inputs that are no JSON ahead of a refused worksheet",
        &mut sources,
        "is not JSON: ",
        "sizing-worksheet: refused: inputs file is not JSON: expected a key at byte 1\n",
    );
    own(
        "inputs that are no JSON ahead of an unreadable worksheet",
        &mut sources,
        "is not JSON: ",
        "sizing-worksheet: refused: inputs file is not JSON: expected a value at byte 0\n",
    );
    own(
        "a worksheet that is no JSON",
        &mut sources,
        "is not JSON: ",
        "sizing-worksheet: refused: sizing worksheet is not JSON: expected a key at byte 1\n",
    );
    own(
        "a worksheet that is no JSON ahead of a refused record",
        &mut sources,
        "is not JSON: ",
        "sizing-worksheet: refused: sizing worksheet is not JSON: expected a key at byte 1\n",
    );
}

#[test]
fn a_refused_worksheet_record_and_manifest_each_come_through_as_the_first_refusal() {
    let tree = one_tree();
    let mut sources = tree.sources();
    for name in [
        "a refused worksheet ahead of a refused record",
        "a refused record ahead of a refused manifest",
        "a refused manifest",
        "a manifest of another version",
        "a worksheet of another frame pin",
    ] {
        assert_eq!(replayed_row(name, &mut sources).exit, 2, "{name}");
    }
    own(
        "a manifest that is no JSON",
        &mut sources,
        "is not JSON: ",
        "sizing-worksheet: refused: manifest {dir}/manifest.json is not JSON: expected a value at byte 1\n",
    );
    own(
        "a manifest with no qualification",
        &mut sources,
        "refused: ",
        "sizing-worksheet: refused: the manifest holds no qualification\n",
    );
    assert_eq!(replayed_row("check", &mut sources).exit, 0);
}

fn cited(manifest: &Value) -> ObligationIds {
    let qualification = members(manifest)
        .get("qualification")
        .expect("the manifest holds its qualification");
    let preservation = members(qualification)
        .get("preservation")
        .expect("the qualification holds its preservation");
    let obligation = members(preservation)
        .get("obligation")
        .expect("the preservation cites its obligation");
    ObligationIds::of(std::slice::from_ref(obligation)).expect("an obligation id is a text")
}

fn gate_checked(inputs: &Inputs) -> Result<(), String> {
    let (manifest, _) = read_document(&inputs.scratch.0.join("manifest.json"), Form::Text)
        .expect("the manifest reads");
    crate::hit_gate::check(&manifest, &cited(&manifest))
        .map(drop)
        .map_err(|refusal| refusal.to_string())
}

#[test]
fn a_manifest_the_hit_gate_refuses_is_refused_by_the_frame_s_check() {
    let tree = one_tree();
    let mut sources = tree.sources();
    let ceiling = Inputs::of(
        row("a manifest the hit gate refuses under check"),
        Receipt::Admitted,
    );
    let refusal = gate_checked(&ceiling).expect_err("the hit gate refuses");
    assert!(refusal.contains("p99_ms over 5.0"), "{refusal}");
    let reordered = Inputs::of(row("a manifest of reordered phases"), Receipt::Admitted);
    let refusal = gate_checked(&reordered).expect_err("the hit gate refuses");
    assert!(refusal.contains("phases"), "{refusal}");
    let plain = Inputs::of(row("check"), Receipt::Admitted);
    gate_checked(&plain).expect("the hit gate takes the recorded manifest");
    for name in [
        "a manifest the hit gate refuses under check",
        "a manifest the hit gate refuses under evaluate",
        "a manifest the hit gate refuses over a value off its kind",
    ] {
        let found = replayed_row(name, &mut sources);
        assert_eq!(found.exit, 2, "{name}");
        assert!(
            found.err.contains("the frame pins another hit gate"),
            "{name}"
        );
    }
    assert_eq!(replayed_row("check", &mut sources).exit, 0);
    assert_eq!(
        replayed_row("a manifest of reordered phases", &mut sources).out,
        replayed_row("check", &mut sources).out
    );
    assert!(
        replayed_row("a value off its kind", &mut sources)
            .err
            .contains("volume_bandwidth, which is no measured input")
    );
}

#[test]
fn the_write_s_refusals_and_faults_come_through_the_refusal_line_and_leave_no_file() {
    let tree = one_tree();
    let mut sources = tree.sources();
    for name in [
        "an output with a parent step",
        "an output that names a directory",
        "an output in a linked directory",
        "evaluate to a file",
    ] {
        let row = row(name);
        let inputs = Inputs::of(row, Receipt::Admitted);
        let before = listing(&inputs);
        let found = ran(&recorded_args(row, &inputs), &mut sources, &inputs);
        assert_eq!(found, expected(row, &inputs), "{name}");
        let after = listing(&inputs);
        if name == "evaluate to a file" {
            let added: Vec<&String> = after
                .iter()
                .filter(|entry| !before.contains(entry))
                .collect();
            assert_eq!(added, ["out.json"], "{name}");
        } else {
            assert_eq!((found.exit, &after), (2, &before), "{name}");
        }
    }
    let row = row("an output under an absent directory");
    let fault = members(row.get("fault").expect("the row records its fault"));
    assert_eq!(
        (fault.get("class").map(word), fault.get("errno").map(word)),
        (Some("FileNotFoundError"), Some("ENOENT"))
    );
    let inputs = Inputs::of(row, Receipt::Admitted);
    let found = ran(&recorded_args(row, &inputs), &mut sources, &inputs);
    let line = format!(
        "sizing-worksheet: refused: --output '{}/absent/out.json' is not written: the sibling's create: {}\n",
        inputs.path(),
        word(fault.get("text").expect("the system's text"))
    );
    assert_eq!(
        found,
        Ran {
            exit: 2,
            out: String::new(),
            err: line,
            written: None,
        }
    );
    assert!(!inputs.scratch.0.join("absent").exists());
}

/// `Inputs::of` holds a row's `linked` name to [`below`] before it makes the link, as it holds the
/// evidence keys. The row `an output in a linked directory` with a name that climbs out of its
/// scratch directory into a second one is refused, and the second directory stays empty. An
/// `Inputs::of` that joins the name as recorded makes the link in the second directory and
/// returns.
#[test]
fn a_linked_name_that_leaves_the_scratch_directory_is_refused_and_no_link_is_made() {
    let outside = Scratch::new("sizing-command-outside");
    let name = outside.0.file_name().and_then(|name| name.to_str());
    let linked = format!("../{}/escaped", name.expect("a scratch name is UTF-8"));
    let mut row = row("an output in a linked directory").clone();
    row.insert("linked", Value::String(Text::from(linked.as_str())));
    let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        Inputs::of(&row, Receipt::Admitted);
    }));
    let entries = std::fs::read_dir(&outside.0)
        .expect("the second directory reads")
        .count();
    assert_eq!(entries, 0, "a link stands outside the inputs' directory");
    let message = found
        .expect_err("the inputs refuse the linked name")
        .downcast::<String>()
        .map(|message| *message)
        .expect("the refusal's message is a text");
    assert_eq!(message, format!("{linked:?} names a file below the tree"));
}

fn listing(inputs: &Inputs) -> Vec<String> {
    let mut entries = Vec::new();
    for (prefix, directory) in [
        ("", inputs.scratch.0.clone()),
        ("records/", inputs.scratch.0.join("records")),
    ] {
        for entry in std::fs::read_dir(&directory).expect("the directory lists") {
            let name = entry.expect("an entry reads").file_name();
            entries.push(format!("{prefix}{}", name.to_string_lossy()));
        }
    }
    entries.sort();
    entries
}

#[test]
fn the_default_paths_stand_under_the_top() {
    let tree = one_tree();
    let mut sources = tree.sources();
    let top = Scratch::new("sizing-command-top");
    let run = |sources: &mut Sources, args: &[&str]| {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = invoked(&top.0, &args, sources, &mut out, &mut err);
        (
            exit,
            String::from_utf8(out).expect("the output is UTF-8"),
            String::from_utf8(err).expect("the error stream is UTF-8"),
        )
    };
    let (exit, out, err) = run(&mut sources, &["check"]);
    assert_eq!((exit, out.as_str()), (2, ""));
    assert!(
        err.starts_with(&format!(
            "sizing-worksheet: refused: sizing worksheet '{}/verification/measurement/sizing.json' is unreadable: ",
            top.0.display()
        )),
        "{err}"
    );
    for (name, path) in [
        ("manifest", "scripts/hardware-profiles.json"),
        ("worksheet", "verification/measurement/sizing.json"),
        ("frame", "verification/measurement/frame.json"),
        ("statistics", "verification/measurement/statistics.json"),
        ("policy", "verification/measurement/policy.json"),
        ("log", "verification/measurement/revisions.json"),
    ] {
        added(&top.0.join(path), input(name).as_bytes());
    }
    let checked = row("check");
    assert_eq!(
        run(&mut sources, &["check"]),
        (
            0,
            word(checked.get("stdout").expect("a stream")).to_owned(),
            String::new()
        )
    );
}

struct Full;

impl Write for Full {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(28))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Unflushed;

impl Write for Unflushed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(28))
    }
}

fn through(name: &str, sources: &mut Sources, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let row = row(name);
    let inputs = Inputs::of(row, Receipt::Admitted);
    let top = sources.root().to_path_buf();
    invoked(&top, &recorded_args(row, &inputs), sources, out, err)
}

#[test]
fn a_failed_write_of_either_stream_exits_120() {
    let tree = one_tree();
    let mut sources = tree.sources();
    let full = "sizing-worksheet: standard output: No space left on device (os error 28)\n";
    for name in ["help", "check", "evaluate to standard output"] {
        for failing in [&mut Full as &mut dyn Write, &mut Unflushed] {
            let mut err = Vec::new();
            assert_eq!(
                through(name, &mut sources, failing, &mut err),
                120,
                "{name}"
            );
            assert_eq!(String::from_utf8(err).expect("UTF-8"), full, "{name}");
        }
        let mut out = Vec::new();
        assert_eq!(
            through(name, &mut sources, &mut out, &mut Full),
            0,
            "{name}"
        );
        assert!(!out.is_empty(), "{name}");
    }
    let mut err = Vec::new();
    assert_eq!(
        through("evaluate to a file", &mut sources, &mut Full, &mut err),
        0
    );
    assert!(err.is_empty());
    for name in ["a refused manifest", "no command"] {
        let mut out = Vec::new();
        assert_eq!(
            through(name, &mut sources, &mut out, &mut Full),
            120,
            "{name}"
        );
        assert!(out.is_empty(), "{name}");
        let mut err = Vec::new();
        assert_eq!(through(name, &mut sources, &mut out, &mut err), 2, "{name}");
        assert!(out.is_empty() && !err.is_empty(), "{name}");
    }
}

#[test]
fn the_reader_s_differences_and_an_absent_worksheet_give_the_entry_s_own_usage_fault_or_refusal() {
    let tree = one_tree();
    let mut sources = tree.sources();
    for (name, script, line) in [
        (
            "a word of an unassigned character",
            "'\\u0378'",
            format!(
                "{USAGE}\nsizing-worksheet: error: argument command: invalid choice: '\u{378}' (choose from 'check', 'evaluate')\n"
            ),
        ),
        (
            "a worksheet path of a minus and an Arabic-Indic digit",
            "'-\u{665}' is unreadable",
            "sizing-worksheet: refused: sizing worksheet '-\u{665}' is unreadable: No such file or directory\n".to_owned(),
        ),
        (
            "an inputs path of two dashes attached",
            "inputs file [] is unreadable",
            "sizing-worksheet: refused: inputs file '--' is unreadable: No such file or directory\n".to_owned(),
        ),
    ] {
        let row = row(name);
        let inputs = Inputs::of(row, Receipt::Admitted);
        let recorded = expected(row, &inputs);
        assert_eq!(recorded.exit, 2, "{name}");
        assert!(recorded.err.contains(script), "{name}: {}", recorded.err);
        let cwd = Scratch::new("sizing-command-cwd");
        let found = within(&cwd.0, || {
            ran(&recorded_args(row, &inputs), &mut sources, &inputs)
        });
        assert_eq!(names(&cwd.0), Vec::<String>::new(), "{name}");
        assert_eq!(
            found,
            Ran {
                exit: 2,
                out: String::new(),
                err: line,
                written: None,
            },
            "{name}"
        );
    }
    for (name, usage, prefix) in [
        (
            "an empty attachment to the short help",
            USAGE,
            "sizing-worksheet",
        ),
        (
            "an empty attachment to the short help of check",
            CHECK_USAGE,
            "sizing-worksheet check",
        ),
    ] {
        let row = row(name);
        let inputs = Inputs::of(row, Receipt::Admitted);
        assert_eq!(
            (row.get("raised").map(word), expected(row, &inputs).exit),
            (Some("IndexError"), 1),
            "{name}"
        );
        let found = ran(&recorded_args(row, &inputs), &mut sources, &inputs);
        assert_eq!(
            found,
            Ran {
                exit: 2,
                out: String::new(),
                err: format!(
                    "{usage}\n{prefix}: error: argument -h/--help: ignored explicit argument ''\n"
                ),
                written: None,
            },
            "{name}"
        );
    }
}

#[test]
fn a_standard_stream_opened_for_reading_fails_its_write_with_exit_120() {
    let scratch = Scratch::new("sizing-command-streams");
    let mut sources = tree_sources(&scratch.0);
    let read = std::fs::File::open("/dev/null").expect("the null device opens for reading");
    let writable = OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .expect("the null device opens for writing");
    let mut call = |args: &[&str], out: &mut dyn Write, err: &mut dyn Write| {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        invoked(&scratch.0, &args, &mut sources, out, err)
    };
    let mut err = Vec::new();
    assert_eq!(
        call(&["--help"], &mut Unbuffered(read.as_fd()), &mut err),
        120
    );
    assert_eq!(
        String::from_utf8(err).expect("UTF-8"),
        "sizing-worksheet: standard output: Bad file descriptor (os error 9)\n"
    );
    let mut err = Vec::new();
    assert_eq!(
        call(&["--help"], &mut Unbuffered(writable.as_fd()), &mut err),
        0
    );
    assert!(err.is_empty());
    let mut out = Vec::new();
    assert_eq!(
        call(&["frob"], &mut out, &mut Unbuffered(read.as_fd())),
        120
    );
    assert_eq!(
        call(&["frob"], &mut out, &mut Unbuffered(writable.as_fd())),
        2
    );
    assert!(out.is_empty());
}

#[test]
fn a_top_that_does_not_resolve_is_refused_on_one_line() {
    let mut err = Vec::new();
    let error = io::Error::other("first\nsecond");
    assert_eq!(
        refused(&mut err, &unresolved(Path::new("/a\nb"), &error)),
        2
    );
    assert_eq!(
        String::from_utf8(err).expect("UTF-8"),
        "sizing-worksheet: refused: the checkout '/a\\nb' does not resolve: first\\nsecond\n"
    );
    assert_eq!(
        refused(&mut Full, &unresolved(Path::new("/a"), &error)),
        120
    );
}

/// Under a limit that refuses every request of the allocator, `refused` writes the line of a marked
/// refusal and returns 2, returns 120 where the stream refuses the write, and asks for no byte.
#[test]
fn the_refusal_line_for_no_room_asks_nothing_of_the_allocator() {
    let mark = Refusal::unfit();
    let mut err = Vec::with_capacity(64);
    let ((taken, failed), bytes) = limited(0, || {
        asked(|| (refused(&mut err, &mark), refused(&mut Full, &mark)))
    });
    assert_eq!(taken, 2, "the written line's exit");
    assert_eq!(
        std::str::from_utf8(&err),
        Ok("sizing-worksheet: refused: \n")
    );
    assert_eq!(failed, 120, "the failed write's exit");
    assert_eq!(bytes, 0, "bytes asked");
}

/// Under a limit that refuses every request of the allocator, `refused` writes the line of a refusal
/// that holds a sentence and returns 2, and returns 120 where the stream refuses the write. Each
/// call makes one request, for the line's room, which the limit refuses. A plain fault and the
/// fault of a refused reservation take the same line: a handler that told the second by its
/// answer for the reservation would write the mark's fixed line in its place.
#[test]
fn the_line_of_a_refusal_with_a_sentence_is_written_where_its_room_is_refused() {
    let sentence = || Text::from("the bytes do not fit in memory");
    let line = "sizing-worksheet: refused: the bytes do not fit in memory\n";
    let reserved = Refusal::unreserved(Ok(sentence()));
    for worded in [Refusal::fault(sentence()), reserved] {
        let mut err = Vec::with_capacity(96);
        let ((taken, failed), asks) = limited(0, || {
            refusals(|| (refused(&mut err, &worded), refused(&mut Full, &worded)))
        });
        assert_eq!(taken, 2, "the written line's exit");
        assert_eq!(std::str::from_utf8(&err), Ok(line), "{worded:?}");
        assert_eq!(failed, 120, "the failed write's exit");
        assert_eq!(asks, 2, "requests the limit refused");
    }
}

const ROLE: &str = "KESTRIKE_SIZING_COMMAND_ROLE";

#[test]
fn closed_standard_streams_take_every_byte() {
    let scratch = Scratch::new("sizing-command-closed");
    let output =
        std::process::Command::new(std::env::current_exe().expect("the test executable is named"))
            .args([
                "--exact",
                "sizing_worksheet::command::tests::role_of_the_closed_streams",
                "--test-threads=1",
            ])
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
        std::fs::read_to_string(scratch.0.join("result")).expect("the role wrote its result"),
        "closed 0 2"
    );
}

#[test]
fn role_of_the_closed_streams() {
    let filter = "sizing_worksheet::command::tests::role_of_the_closed_streams";
    let started: Vec<String> = std::env::args().skip(1).collect();
    if started != ["--exact", filter, "--test-threads=1"] {
        return;
    }
    let Some(top) = std::env::var_os(ROLE) else {
        return;
    };
    let top = PathBuf::from(top);
    // SAFETY: `close` takes no pointer, and this process runs this case alone on one test thread, so
    // no other thread writes to descriptors 1 and 2 while `run` does.
    let closed = unsafe { (libc::close(1), libc::close(2)) };
    let state = if closed == (0, 0) { "closed" } else { "open" };
    let help = run(&top, &[OsString::from("--help")]);
    let usage = run(&top, &[OsString::from("frob")]);
    std::fs::write(top.join("result"), format!("{state} {help} {usage}"))
        .expect("the result is written");
}

fn replaced(path: &Path, bytes: &[u8]) {
    std::fs::remove_file(path).expect("the case's own file is removed");
    added(path, bytes);
}

fn evaluated(inputs: &Inputs, sources: &mut Sources, limit: usize) -> Ran {
    let args = recorded_args(row("evaluate to a file"), inputs);
    ran_within(limit, &args, sources, inputs)
}

fn unfit() -> Ran {
    Ran {
        exit: 2,
        out: String::new(),
        err: "sizing-worksheet: refused: \n".to_owned(),
        written: Some("earlier\n".to_owned()),
    }
}

#[test]
fn an_inputs_file_or_a_worksheet_that_repeats_a_key_is_refused_by_the_key_s_name_with_no_output() {
    let tree = one_tree();
    let mut sources = tree.sources();
    let inputs = Inputs::of(row("evaluate to a file"), Receipt::Admitted);
    for (file, what) in [
        ("f14", "inputs file"),
        ("worksheet.json", "sizing worksheet"),
    ] {
        let path = inputs.scratch.0.join(file);
        let sound = std::fs::read_to_string(&path).expect("the sound file reads");
        let parsed = json::parse_unique(&sound).expect("the sound file holds each key once");
        for (text, key) in repeated(&parsed) {
            replaced(&path, text.as_bytes());
            let refusal =
                format!("sizing-worksheet: refused: {what} repeats the object key {key}\n");
            assert_eq!(
                evaluated(&inputs, &mut sources, usize::MAX),
                Ran {
                    exit: 2,
                    out: String::new(),
                    err: refusal.clone(),
                    written: None,
                },
                "{file}: {text}"
            );
            if file == "worksheet.json" {
                let args = recorded_args(row("check"), &inputs);
                let checked = ran(&args, &mut sources, &inputs);
                assert_eq!(
                    (checked.exit, checked.out.as_str(), checked.err),
                    (2, "", refusal),
                    "check: {text}"
                );
            }
        }
        replaced(&path, sound.as_bytes());
    }
    let found = evaluated(&inputs, &mut sources, usize::MAX);
    assert_eq!(
        (found.exit, found.out.as_str(), found.err.as_str()),
        (0, "", "")
    );
    let written =
        json::parse_unique(&found.written.expect("the output stands")).expect("the output is JSON");
    assert_eq!(
        members(&written).get("inputs_sha256").map(word),
        Some(hexdigest(inputs.inputs.as_bytes()).as_str())
    );
}

/// One run of `evaluate` whose inputs file finds no room for its bytes. The file is the recorded
/// one with blanks behind it past the limit, under which the recorded file is evaluated, so the
/// limit refuses the room for the file's bytes and grants every other request; with room the same
/// file is evaluated. The command's own step returns a fault that names the file, says its bytes
/// do not fit and answers for the refused reservation, which a fault worded from the read's error
/// at that place would not. The whole command writes that sentence on its refusal line, returns 2
/// and leaves the earlier output and the directory as they were.
#[test]
fn an_inputs_file_whose_bytes_find_no_room_is_a_fault_with_its_line_and_exit_2() {
    let tree = one_tree();
    let mut sources = tree.sources();
    let inputs = Inputs::of(row("evaluate to a file"), Receipt::Admitted);
    let fitting = evaluated(&inputs, &mut sources, UNFIT_LIMIT);
    assert_eq!(
        (
            fitting.exit,
            fitting.err.as_str(),
            fitting.written.is_some()
        ),
        (0, "", true),
        "the recorded inputs file is evaluated under the limit"
    );
    let mut wide = inputs.inputs.clone().into_bytes();
    wide.resize(UNFIT_LIMIT + 1, b' ');
    replaced(&inputs.scratch.0.join("f14"), &wide);
    replaced(&inputs.scratch.0.join("out.json"), b"earlier\n");
    let before = names(&inputs.scratch.0);
    let sentence = format!(
        "inputs file '{}/f14' cannot be read: the bytes do not fit in memory",
        inputs.path()
    );

    let args = recorded_args(row("evaluate to a file"), &inputs);
    assert_eq!(args.first().map(String::as_str), Some("evaluate"));
    let args: Vec<OsString> = args.iter().skip(1).map(OsString::from).collect();
    let reader = crate::args::Reader::new(
        "sizing-worksheet evaluate",
        super::EVALUATE_USAGE,
        super::EVALUATE_HELP,
        crate::args::Prefixes::Select,
        &super::EVALUATE,
    );
    let crate::args::Parsed::Run(values) = reader.parse(&args) else {
        panic!("the row's arguments are those of `evaluate`");
    };
    let top = sources.root().to_path_buf();
    let stepped = limited(UNFIT_LIMIT, || {
        super::commanded(&top, "evaluate", &values, &mut sources)
    });
    let refusal = stepped.expect_err("the inputs file finds no room");
    assert_eq!(
        (refusal.kind(), refusal.found_no_room(), refusal.to_string()),
        (crate::hit_gate::Kind::Fault, true, sentence.clone())
    );

    assert_eq!(
        evaluated(&inputs, &mut sources, UNFIT_LIMIT),
        Ran {
            err: format!("sizing-worksheet: refused: {sentence}\n"),
            ..unfit()
        }
    );
    assert_eq!(names(&inputs.scratch.0), before);

    std::fs::remove_file(inputs.scratch.0.join("out.json")).expect("the case's own output");
    let roomy = evaluated(&inputs, &mut sources, usize::MAX);
    assert_eq!(
        (roomy.exit, roomy.err.as_str(), roomy.written.is_some()),
        (0, "", true),
        "with room the padded inputs file is evaluated to the output"
    );
}

#[test]
fn an_inputs_file_whose_value_finds_no_room_is_refused_and_the_earlier_output_stays() {
    let tree = one_tree();
    let mut sources = tree.sources();
    let inputs = Inputs::of(row("evaluate to a file"), Receipt::Admitted);
    let fitting = evaluated(&inputs, &mut sources, UNFIT_LIMIT);
    assert_eq!(
        (
            fitting.exit,
            fitting.err.as_str(),
            fitting.written.is_some()
        ),
        (0, "", true),
        "the inputs file without its padding is evaluated under the limit"
    );
    let padded = padded(&inputs.inputs, "values");
    replaced(&inputs.scratch.0.join("f14"), padded.as_bytes());
    replaced(&inputs.scratch.0.join("out.json"), b"earlier\n");
    let before = names(&inputs.scratch.0);
    assert_eq!(evaluated(&inputs, &mut sources, UNFIT_LIMIT), unfit());
    assert_eq!(names(&inputs.scratch.0), before);
    assert_eq!(
        evaluated(&inputs, &mut sources, usize::MAX),
        Ran {
            err: "sizing-worksheet: refused: inputs file repeats the object key 'values'\n"
                .to_owned(),
            ..unfit()
        },
        "with room the reader reaches the end of the padded text, whose padding repeats a key"
    );
    assert_eq!(names(&inputs.scratch.0), before);
}

#[test]
fn a_comparison_receipt_whose_value_finds_no_room_is_a_fault_and_no_receipt_reason() {
    let tree = one_tree();
    let mut sources = tree.sources();
    let inputs = Inputs::of(row("evaluate to a file"), Receipt::Admitted);
    let fitting = evaluated(&inputs, &mut sources, UNFIT_LIMIT);
    assert_eq!(
        (
            fitting.exit,
            fitting.err.as_str(),
            fitting.written.is_some()
        ),
        (0, "", true),
        "the receipt without its padding is admitted under the limit"
    );
    let admitted = json::parse_unique(&fitting.written.expect("the output stands"))
        .expect("the output is JSON");
    let reasons = members(&admitted).get("receipt_reasons").map(items);
    assert_eq!(
        reasons,
        Some(&[][..]),
        "the receipt without its padding gives no reason under the limit"
    );
    std::fs::remove_file(inputs.scratch.0.join("out.json")).expect("the case's own output");
    let padded = padded(&inputs.receipt, "envelope");
    replaced(&inputs.scratch.0.join("f3"), padded.as_bytes());
    let (old, new) = (
        hexdigest(inputs.receipt.as_bytes()),
        hexdigest(padded.as_bytes()),
    );
    assert_eq!(inputs.inputs.matches(&old).count(), 1);
    replaced(
        &inputs.scratch.0.join("f14"),
        inputs.inputs.replace(&old, &new).as_bytes(),
    );
    added(&inputs.scratch.0.join("out.json"), b"earlier\n");
    let before = names(&inputs.scratch.0);
    assert_eq!(evaluated(&inputs, &mut sources, UNFIT_LIMIT), unfit());
    assert_eq!(names(&inputs.scratch.0), before);
    let passed = evaluated(&inputs, &mut sources, usize::MAX);
    assert_eq!(
        (passed.exit, passed.out.as_str(), passed.err.as_str()),
        (0, "", "")
    );
    let written = json::parse_unique(&passed.written.expect("the output stands"))
        .expect("the output is JSON");
    let reasons = members(&written).get("receipt_reasons").map(items);
    assert_eq!(reasons, Some(&[][..]), "the receipt is admitted");
}

mod pinned {
    use super::*;
    use crate::sizing_worksheet::WORKSHEET;
    use crate::sizing_worksheet::pins::{ACCEPTANCE, READINESS};

    fn acceptance(sizing: &str) -> String {
        format!("{{\n \"records\": {{\n  \"sizing\": \"{sizing}\"\n }}\n}}\n")
    }

    fn readiness(acceptance_sha256: &str) -> String {
        format!("{{\n \"pins\": {{\n  \"acceptance_sha256\": \"{acceptance_sha256}\"\n }}\n}}\n")
    }

    fn sha(text: &str) -> String {
        hexdigest(text.as_bytes())
    }

    fn placed(tree: &OneTree, path: &str, text: &str) {
        let place = tree.root.join(path);
        made(place.parent().expect("a record has a directory"));
        std::fs::write(place, text).expect("the record is written");
    }

    struct Checked {
        tree: OneTree,
        inputs: Inputs,
        held: String,
    }

    /// The link makes the recorded `--worksheet` path and `WORKSHEET` resolve to the same pinned
    /// worksheet.
    fn checked() -> Checked {
        let tree = one_tree();
        let inputs = Inputs::of(row("check"), Receipt::Admitted);
        let sheet = inputs.scratch.0.join("worksheet.json");
        let held = std::fs::read_to_string(&sheet).expect("the worksheet reads");
        let record = acceptance(&sha(&held));
        placed(&tree, READINESS, &readiness(&sha(&record)));
        placed(&tree, ACCEPTANCE, &record);
        std::os::unix::fs::symlink(&sheet, tree.root.join(WORKSHEET))
            .expect("the tree's worksheet path is linked");
        Checked { tree, inputs, held }
    }

    impl Checked {
        fn ran(&self, worksheet: &str) -> Ran {
            self.ran_within(usize::MAX, worksheet)
        }

        fn ran_within(&self, limit: usize, worksheet: &str) -> Ran {
            std::fs::write(self.inputs.scratch.0.join("worksheet.json"), worksheet)
                .expect("the worksheet is written");
            let args = recorded_args(row("check"), &self.inputs);
            super::ran_within(limit, &args, &mut self.tree.sources(), &self.inputs)
        }

        fn ran_at(&self, worksheet: Option<&Path>) -> Ran {
            let mut args = recorded_args(row("check"), &self.inputs);
            let at = args
                .iter()
                .position(|arg| arg == "--worksheet")
                .expect("the row names its worksheet");
            match worksheet {
                Some(path) => {
                    args[at + 1] = path.to_str().expect("a scratch path is UTF-8").to_owned();
                }
                None => {
                    args.drain(at..at + 2);
                }
            }
            ran(&args, &mut self.tree.sources(), &self.inputs)
        }

        fn valued(&self, owners: usize) -> String {
            let valued = self
                .held
                .replacen("\"value\": null", "\"value\": 7", owners);
            assert_eq!(valued.matches("\"value\": 7").count(), owners);
            assert_eq!(
                valued
                    .lines()
                    .filter(|line| line.contains("\"value\": 7"))
                    .count(),
                owners,
                "each value stands on a line of its own"
            );
            valued
        }
    }

    fn pins_of(out: &str) -> Vec<(String, String, String)> {
        let printed = json::parse_unique(out).expect("the check's output is JSON");
        let Some(pins) = members(&printed).get("pins") else {
            return Vec::new();
        };
        items(pins)
            .iter()
            .map(|pin| {
                let pin = members(pin);
                let at = |key: &str| word(pin.get(key).expect("a pin's member")).to_owned();
                assert_eq!(pin.len(), 3);
                (at("record"), at("member"), at("sha256"))
            })
            .collect()
    }

    fn expected_pins(worksheet: &str) -> Vec<(String, String, String)> {
        vec![
            (
                ACCEPTANCE.to_owned(),
                "records.sizing".to_owned(),
                sha(worksheet),
            ),
            (
                READINESS.to_owned(),
                "pins.acceptance_sha256".to_owned(),
                sha(&acceptance(&sha(worksheet))),
            ),
        ]
    }

    #[test]
    fn check_over_records_that_hold_their_pins_prints_the_recorded_text() {
        let checked = checked();
        let found = checked.ran(&checked.held);
        assert_eq!(found, expected(row("check"), &checked.inputs));
        assert_eq!(pins_of(&found.out), []);
    }

    #[test]
    fn check_names_both_pins_with_their_digests_once_one_owner_value_is_written() {
        let checked = checked();
        let one = checked.valued(1);
        let found = checked.ran(&one);
        assert_eq!((found.exit, found.err.as_str()), (0, ""));
        assert_eq!(pins_of(&found.out), expected_pins(&one));
        let open = json::parse_unique(&found.out).expect("the output is JSON");
        let recorded = json::parse_unique(&expected(row("check"), &checked.inputs).out)
            .expect("the recorded output is JSON");
        let count = |printed: &Value| items(members(printed).get("open").expect("open")).len();
        assert_eq!(count(&open) + 1, count(&recorded));
    }

    #[test]
    fn check_names_one_digest_for_each_pin_once_two_owners_values_are_written() {
        let checked = checked();
        let two = checked.valued(2);
        let found = checked.ran(&two);
        assert_eq!((found.exit, found.err.as_str()), (0, ""));
        let pins = pins_of(&found.out);
        assert_eq!(pins, expected_pins(&two));
        assert_ne!(pins, expected_pins(&checked.valued(1)));
    }

    fn keys_of(out: &str) -> Vec<String> {
        let printed = json::parse_unique(out).expect("the check's output is JSON");
        members(&printed)
            .iter()
            .map(|(key, _)| key.to_string())
            .collect()
    }

    fn staged_of(out: &str) -> Option<(String, String)> {
        let printed = json::parse_unique(out).expect("the check's output is JSON");
        let staged = members(members(&printed).get("staged")?);
        let at = |key: &str| word(staged.get(key).expect("a member of staged")).to_owned();
        assert_eq!(staged.len(), 2);
        Some((at("worksheet"), at("sha256")))
    }

    #[test]
    fn check_of_a_path_that_resolves_to_the_tree_s_worksheet_names_the_pins() {
        let checked = checked();
        let one = checked.valued(1);
        let linked = checked.ran(&one);
        assert_eq!((linked.exit, linked.err.as_str()), (0, ""));
        assert_eq!(keys_of(&linked.out), ["open", "pins"]);
        assert_eq!(pins_of(&linked.out), expected_pins(&one));
        let own = checked.tree.root.join(WORKSHEET);
        let dotted = checked
            .tree
            .root
            .join("verification/./measurement/sizing.json");
        for (name, worksheet) in [
            ("the tree's own path", Some(own.as_path())),
            ("another spelling of that path", Some(dotted.as_path())),
            ("no option", None),
        ] {
            assert_eq!(checked.ran_at(worksheet), linked, "{name}");
        }
    }

    #[test]
    fn check_of_another_file_prints_its_digest_under_staged_and_reads_no_record() {
        let checked = checked();
        let one = checked.valued(1);
        let draft = checked.inputs.scratch.0.join("draft.json");
        added(&draft, one.as_bytes());
        let source = draft.to_str().expect("a scratch path is UTF-8").to_owned();
        let found = checked.ran_at(Some(&draft));
        assert_eq!((found.exit, found.err.as_str()), (0, ""));
        assert_eq!(keys_of(&found.out), ["open", "staged"]);
        assert_eq!(staged_of(&found.out), Some((source, sha(&one))));
        let own = checked.ran_at(None);
        assert_eq!(
            keys_of(&own.out),
            ["open"],
            "the tree's worksheet moves no pin"
        );
        let count = |out: &str| {
            let printed = json::parse_unique(out).expect("the output is JSON");
            items(members(&printed).get("open").expect("open")).len()
        };
        assert_eq!(count(&found.out) + 1, count(&own.out));
        placed_over(&checked.tree, ACCEPTANCE, "{\"records\": {}}\n");
        assert_eq!(
            checked.ran_at(Some(&draft)),
            found,
            "a record that refuses the tree's worksheet leaves the other file's check as it was"
        );
        assert_eq!(checked.ran_at(None).exit, 2);
        std::fs::remove_file(checked.tree.root.join(WORKSHEET)).expect("the link is removed");
        let sheet = checked.inputs.scratch.0.join("worksheet.json");
        let unlinked = checked.ran_at(Some(&sheet));
        assert_eq!((unlinked.exit, unlinked.err.as_str()), (0, ""));
        assert_eq!(
            staged_of(&unlinked.out),
            Some((
                sheet.to_str().expect("a scratch path is UTF-8").to_owned(),
                sha(&checked.held)
            )),
            "a tree with no entry at its worksheet path pins no file"
        );
        assert_eq!(keys_of(&unlinked.out), ["open", "staged"]);
    }

    #[test]
    fn check_refuses_an_acceptance_record_that_holds_no_sizing_pin() {
        let checked = checked();
        placed_over(&checked.tree, ACCEPTANCE, "{\"records\": {}}\n");
        let found = checked.ran(&checked.held);
        assert_eq!(
            (found.exit, found.out.as_str(), found.err),
            (
                2,
                "",
                format!(
                    "sizing-worksheet: refused: acceptance record {ACCEPTANCE} holds \
                     records.sizing other than once\n"
                )
            )
        );
    }

    #[test]
    fn check_refuses_an_acceptance_record_whose_value_finds_no_room() {
        let checked = checked();
        let fitting = checked.ran_within(UNFIT_LIMIT, &checked.held);
        assert_eq!(
            fitting,
            expected(row("check"), &checked.inputs),
            "the record without its padding is read under the limit"
        );
        let record = padded(&acceptance(&sha(&checked.held)), "padding");
        placed_over(&checked.tree, ACCEPTANCE, &record);
        let found = checked.ran_within(UNFIT_LIMIT, &checked.held);
        assert_eq!(
            found,
            Ran {
                exit: 2,
                out: String::new(),
                err: "sizing-worksheet: refused: \n".to_owned(),
                written: None,
            }
        );
        let passed = checked.ran(&checked.held);
        assert_eq!((passed.exit, passed.err.as_str()), (0, ""));
        assert_eq!(
            pins_of(&passed.out),
            [(
                READINESS.to_owned(),
                "pins.acceptance_sha256".to_owned(),
                sha(&record)
            )],
            "the padded record holds its sizing pin and moves the readiness pin"
        );
    }

    fn placed_over(tree: &OneTree, path: &str, text: &str) {
        std::fs::write(tree.root.join(path), text).expect("the record is written");
    }
}
