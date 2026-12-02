use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::{
    CHECK_HELP, CHECK_USAGE, EVALUATE_HELP, EVALUATE_USAGE, HELP, USAGE, Unbuffered, command,
    refused, run, unresolved,
};
use crate::environ::set;
use crate::fixtures::tests::script;
use crate::hit_gate::{Form, ObligationIds, read_document};
use crate::json::{self, Object, Value};
use crate::judges;
use crate::measurement_frame::frame_support::{anchors, edited, written as added};
use crate::measurement_frame::replay;
use crate::measurement_frame::sources_support::{self, Replayed, replayed};
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::tracked_tree::{
    environ, sources as tree_sources, starts as log_lines, tracked_tree,
};
use crate::measurement_frame::{Sources, VARIANT, load};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::sizing_worksheet::check_support::{self, word};
use crate::sizing_worksheet::evaluate_support::self_test_text;
use crate::sizing_worksheet::{COUNTS, Constants, check};
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("command_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

const TOKEN: &str = "{dir}";

const FILES: [(&str, &str); 6] = [
    ("manifest", "manifest.json"),
    ("worksheet", "worksheet.json"),
    ("frame", "records/frame.json"),
    ("statistics", "records/statistics.json"),
    ("policy", "records/policy.json"),
    ("log", "records/revisions.json"),
];

fn recorded(name: &str) -> &'static Value {
    RECORDED
        .get(name)
        .unwrap_or_else(|| panic!("the recorded document holds {name}"))
}

fn about(name: &str) -> String {
    word(
        members(recorded("recorded"))
            .get(name)
            .unwrap_or_else(|| panic!("the recorded document's first member holds {name}")),
    )
    .to_owned()
}

fn input(name: &str) -> &'static str {
    word(
        members(recorded("inputs"))
            .get(name)
            .unwrap_or_else(|| panic!("the recorded inputs hold {name}")),
    )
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

fn made(directory: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
}

fn declared_as(symbol: &str) -> &'static str {
    if VARIANT.fullmatch(&Text::from(symbol)) {
        "variant"
    } else {
        "item"
    }
}

fn producers(frame: &Value) -> Vec<String> {
    let mut found = Vec::new();
    for section in ["fields", "stages", "calibration"] {
        let Some(Value::Object(terms)) = members(frame).get(section) else {
            continue;
        };
        for (_, term) in terms.iter() {
            let Some(Value::Object(sources)) = members(term).get("sources") else {
                continue;
            };
            for (_, source) in sources.iter() {
                let source = members(source);
                if source.get("kind").map(word) == Some("producer") {
                    let path = word(source.get("path").expect("a producer names its path"));
                    if !found.iter().any(|known| known == path) {
                        found.push(path.to_owned());
                    }
                }
            }
        }
    }
    found
}

fn refused_anywhere(digest: &str) -> bool {
    [
        replay::recorded("refused"),
        sources_support::recorded("refused"),
        check_support::recorded("refused"),
    ]
    .into_iter()
    .any(|refused| members(refused).get(digest).is_some())
}

fn rows_anywhere(digest: &str) -> bool {
    [
        replay::recorded("rows"),
        sources_support::recorded("rows"),
        check_support::recorded("replies"),
    ]
    .into_iter()
    .any(|rows| members(rows).get(digest).is_some())
}

/// `reply` writes `text` at `path`, or asserts that the entry `replayed` wrote there holds `text`.
fn reply(path: &Path, text: &str) {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => file
            .write_all(text.as_bytes())
            .expect("the reply is written"),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => assert_eq!(
            std::fs::read_to_string(path).expect("the reply reads"),
            text,
            "the recordings give one reply for {}",
            path.display()
        ),
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

struct OneTree {
    _scratch: Scratch,
    root: PathBuf,
    stand_ins: Replayed,
    replied: Vec<String>,
    framed: Vec<String>,
}

fn one_tree() -> OneTree {
    let frame = json::parse_unique(input("frame")).expect("the recorded frame is JSON");
    let mut files: Vec<(String, String)> = items(check_support::recorded("files"))
        .iter()
        .map(|pair| match items(pair) {
            [path, text] => (word(path).to_owned(), word(text).to_owned()),
            other => panic!("a file is a path and a text, not {other:?}"),
        })
        .collect();
    let mut rust: BTreeMap<String, String> = members(check_support::recorded("replies"))
        .iter()
        .map(|(digest, reply)| (digest.to_string(), word(reply).to_owned()))
        .collect();
    let mut python = BTreeMap::new();
    let mut framed = Vec::new();
    let held = |files: &[(String, String)], path: &Path| {
        files.iter().any(|(known, _)| Path::new(known) == path)
    };
    for path in producers(&frame) {
        let place = Path::new(&path);
        let parent = place.with_file_name("mod.rs");
        let Some(at) = files
            .iter()
            .position(|(known, _)| Path::new(known) == parent)
        else {
            continue;
        };
        let stem = place
            .file_stem()
            .and_then(|stem| stem.to_str())
            .expect("a producer's name is UTF-8");
        let line = format!("pub mod {stem}");
        if files[at].1.lines().any(|known| known == format!("{line};")) {
            continue;
        }
        let before = files[at].1.clone();
        let rows = rust
            .remove(&hexdigest(before.as_bytes()))
            .expect("the parent module has its recorded reply");
        let after = format!("{before}{line};\n");
        framed.retain(|digest| *digest != hexdigest(before.as_bytes()));
        framed.push(hexdigest(after.as_bytes()));
        rust.insert(
            hexdigest(after.as_bytes()),
            format!("{rows}production\tmodule\t{line}\n"),
        );
        files[at].1 = after;
    }
    let mut manifests = Vec::new();
    for (path, symbols) in anchors(&frame) {
        if let Some((_, text)) = files.iter().find(|(known, _)| *known == path) {
            framed.push(hexdigest(text.as_bytes()));
            let rows = rust
                .get_mut(&hexdigest(text.as_bytes()))
                .expect("the recorded tree's file has its reply");
            for symbol in &symbols {
                if !rows
                    .lines()
                    .any(|row| row.split('\t').nth(2) == Some(symbol))
                {
                    rows.push_str(&format!("production\t{}\t{symbol}\n", declared_as(symbol)));
                }
            }
            continue;
        }
        let mut content = format!("{path}\n");
        for symbol in &symbols {
            content.push_str(symbol);
            content.push('\n');
        }
        let digest = hexdigest(content.as_bytes());
        framed.push(digest.clone());
        if path.ends_with(".py") {
            let mut rows = String::from("declared\n");
            for symbol in &symbols {
                rows.push_str(symbol);
                rows.push('\n');
            }
            python.insert(digest, rows);
        } else {
            let mut rows = String::new();
            for symbol in &symbols {
                rows.push_str(&format!("production\t{}\t{symbol}\n", declared_as(symbol)));
            }
            rust.insert(digest, rows);
            let directory = Path::new(&path)
                .parent()
                .expect("an anchor has a directory");
            let named = directory.with_extension("rs");
            let parented = ["mod.rs", "lib.rs", "main.rs"]
                .iter()
                .any(|name| held(&files, &directory.join(name)))
                || held(&files, &named);
            let manifest = directory.join("Cargo.toml");
            if !parented && !manifests.contains(&manifest) {
                manifests.push(manifest);
            }
        }
        files.push((path, content));
    }
    let scratch = Scratch::new("worksheet-command");
    let root = scratch.0.join("tree");
    made(&root);
    let stand_ins = replayed(&scratch.0);
    let mut replied = Vec::new();
    for (folder, written) in [("rust", &rust), ("python", &python)] {
        for (digest, rows) in written {
            assert!(
                !refused_anywhere(digest),
                "{digest} stands as rows and as refused"
            );
            reply(&scratch.0.join(folder).join(digest), rows);
            replied.push(digest.clone());
        }
    }
    for (digest, text) in members(check_support::recorded("refused")).iter() {
        let digest = digest.to_string();
        assert!(
            !rows_anywhere(&digest),
            "{digest} stands as refused and as rows"
        );
        reply(
            &scratch.0.join("rust").join(format!("{digest}.refused")),
            word(text),
        );
    }
    for manifest in &manifests {
        added(&root.join(manifest), b"[package]\nname = \"tree\"\n");
    }
    for (path, text) in &files {
        added(&root.join(path), text.as_bytes());
    }
    tracked_tree(&root);
    OneTree {
        _scratch: scratch,
        root,
        stand_ins,
        replied,
        framed,
    }
}

impl OneTree {
    fn sources(&self) -> Sources {
        tree_sources(&self.root)
            .with_cargo(self.stand_ins.cargo.clone().into_os_string())
            .with_python(self.stand_ins.python.clone().into_os_string())
    }

    fn unread(&self) -> Vec<String> {
        let listed: Vec<String> = [&self.stand_ins.rust_log, &self.stand_ins.python_log]
            .into_iter()
            .flat_map(|log| log_lines(log))
            .collect();
        self.replied
            .iter()
            .filter(|digest| !listed.contains(digest))
            .cloned()
            .collect()
    }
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

fn ran(args: &[String], sources: &mut Sources, inputs: &Inputs) -> Ran {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let top = sources.root().to_path_buf();
    let exit = invoked(&top, args, sources, &mut out, &mut err);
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

fn replayed_row(name: &str, sources: &mut Sources) -> Ran {
    let row = row(name);
    let inputs = Inputs::of(row, Receipt::Admitted);
    let found = ran(&recorded_args(row, &inputs), sources, &inputs);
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
        for quoted in [log.as_path(), at.as_path(), target] {
            assert!(
                !quoted.to_string_lossy().contains('\''),
                "{} needs no quote",
                quoted.display()
            );
        }
        script(
            &at,
            &format!(
                "#!/bin/sh\necho {name} >> '{}'\nexec '{}' \"$@\"\n",
                log.display(),
                target.display()
            ),
        );
        at
    };
    let cargo = wrapper("cargo", &tree.stand_ins.cargo);
    let python = wrapper("python3", &tree.stand_ins.python);
    wrapper("git", &git);
    let searched =
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&path)))
            .expect("the search path joins");
    set(&mut environ, "PATH", searched);
    let sources = Sources::new(tree.root.clone(), tree.root.clone(), environ)
        .with_cargo(cargo.into_os_string())
        .with_python(python.into_os_string());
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
fn the_shared_reader_s_differences_give_the_entry_s_own_usage_fault_or_refusal() {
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
            format!(
                "{CHECK_USAGE}\nsizing-worksheet check: error: argument --worksheet: expected one argument\n"
            ),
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
