use std::ffi::OsString;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use super::{
    CHECK_HELP, CHECK_USAGE, FLOORS_HELP, FLOORS_USAGE, HELP, USAGE, Unbuffered, checkout_sources,
    command, refused, run, unresolved,
};
use crate::environ::set;
use crate::fixtures::tests::script;
use crate::hit_gate::test_support::top;
use crate::hit_gate::{Form, READ_LIMIT, read_document};
use crate::json::{self, Object, Value};
use crate::measurement_frame::edits_support::string;
use crate::measurement_frame::frame_support::{Tree, edited, written};
use crate::measurement_frame::records::RecordKind;
use crate::measurement_frame::records_support::committed;
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::tracked_tree::commit;
use crate::measurement_frame::{Sources, check, level, load};
use crate::paths::tests::Scratch;
use crate::sizing_worksheet::evaluate_support::self_test_text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("command_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

const FILES: [(&str, &str); 6] = [
    ("manifest", "manifest.json"),
    ("obligations", "obligations.json"),
    ("frame", "records/frame.json"),
    ("statistics", "records/statistics.json"),
    ("policy", "records/policy.json"),
    ("log", "records/revisions.json"),
];

const LOG: &str = "verification/measurement/revisions.json";

fn recorded(name: &str) -> &'static Value {
    RECORDED
        .get(name)
        .unwrap_or_else(|| panic!("the recorded document holds {name}"))
}

fn input(name: &str) -> String {
    let inputs = members(recorded("inputs"));
    string(inputs.get(name).expect("the document holds each input")).to_string()
}

fn row(name: &str) -> &'static Object {
    items(recorded("rows"))
        .iter()
        .map(members)
        .find(|row| {
            row.get("name")
                .map(string)
                .is_some_and(|found| *found == name)
        })
        .unwrap_or_else(|| panic!("the document holds the row {name:?}"))
}

fn edited_text(text: &str) -> String {
    items(recorded("edits"))
        .iter()
        .fold(text.to_owned(), |text, edit| {
            let pair = items(edit);
            text.replace(&string(&pair[0]).to_string(), &string(&pair[1]).to_string())
        })
}

/// `tree` holds a file at each anchor of the recorded `frame` input, beside `files`.
fn tree(files: &[(&str, &[u8])]) -> Tree {
    let frame = json::parse_unique(&input("frame")).expect("the recorded frame is JSON");
    Tree::new(&frame, &[], files)
}

fn directory(path: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `Inputs` holds a row's inputs at the paths of `FILES`: a directory for each name of the row's
/// `directories`; at each other path, the edited document where the row's `edits` holds the name, and
/// the recorded text where it holds none.
struct Inputs(Scratch);

impl Inputs {
    fn of(row: &Object) -> Self {
        let scratch = Scratch::new("command");
        let edits = row.get("edits").map(members);
        let directories = row.get("directories").map_or(&[][..], items);
        for (name, file) in FILES {
            let path = scratch.0.join(file);
            if directories.iter().any(|entry| *string(entry) == name) {
                directory(&path);
                continue;
            }
            let text = match edits.and_then(|edits| edits.get(name)) {
                Some(steps) => {
                    let mut document = json::parse_unique(&input(name)).expect("an input is JSON");
                    edited(&mut document, steps);
                    if name == "log" {
                        json::line(&document)
                    } else {
                        self_test_text(&document)
                    }
                }
                None => input(name),
            };
            written(&path, text.as_bytes());
        }
        Self(scratch)
    }

    fn path(&self) -> String {
        self.0
            .0
            .to_str()
            .expect("a scratch path is UTF-8")
            .to_owned()
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Ran {
    exit: u8,
    out: String,
    err: String,
}

fn ran(args: &[String], sources: &mut Sources) -> Ran {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = command(&top(), &args, sources, &mut out, &mut err);
    Ran {
        exit,
        out: String::from_utf8(out).expect("the output is UTF-8"),
        err: String::from_utf8(err).expect("the error stream is UTF-8"),
    }
}

/// `placed` puts `inputs` at each `{inputs}` and `base` at each `{base}` of `text`, reading the
/// placeholders of `text` alone, so a placed value stays as it is.
fn placed(text: &str, inputs: &str, base: &str) -> String {
    text.split("{inputs}")
        .map(|part| part.replace("{base}", base))
        .collect::<Vec<_>>()
        .join(inputs)
}

fn recorded_args(row: &Object, inputs: &str, base: &str) -> Vec<String> {
    items(row.get("args").expect("a row holds its arguments"))
        .iter()
        .map(|arg| placed(&string(arg).to_string(), inputs, base))
        .collect()
}

/// `expected` is the row's exit and streams, both streams with the document's `edits` applied and
/// then `{inputs}` and `{base}` placed.
fn expected(row: &Object, inputs: &str, base: &str) -> Ran {
    let stream = |name: &str| {
        let text = string(row.get(name).expect("a row holds both streams")).to_string();
        placed(&edited_text(&text), inputs, base)
    };
    let exit = match row.get("exit") {
        Some(Value::Integer(exit)) => exit.to_string().parse().expect("an exit fits a byte"),
        other => panic!("a row holds its exit, not {other:?}"),
    };
    Ran {
        exit,
        out: stream("stdout"),
        err: stream("stderr"),
    }
}

/// `replayed` runs `command` for the row `name` over its inputs and asserts the row's exit and both
/// streams, byte for byte.
fn replayed(name: &str, sources: &mut Sources, base: &str) -> Ran {
    let row = row(name);
    let inputs = Inputs::of(row);
    let path = inputs.path();
    let found = ran(&recorded_args(row, &path, base), sources);
    assert_eq!(found, expected(row, &path, base), "{name}");
    found
}

/// `Starts` is the start log of a case's own wrappers: each of the Cargo and Python commands of a
/// tree's `Sources` and the `git` first on its `PATH` appends its name to `log`, then runs the program
/// it wraps by its whole path.
struct Starts {
    _scratch: Scratch,
    log: PathBuf,
}

impl Starts {
    fn lines(&self) -> Vec<String> {
        match std::fs::read_to_string(&self.log) {
            Ok(text) => text.lines().map(str::to_owned).collect(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("{}: {error}", self.log.display()),
        }
    }
}

/// `watched` returns the `Sources` of `tree` with each child it can start by name behind a wrapper of
/// [`Starts`], and that log.
fn watched(tree: &Tree) -> (Sources, Starts) {
    let plain = tree.sources();
    let scratch = Scratch::new("command-starts");
    let log = scratch.0.join("starts.log");
    let bin = scratch.0.join("bin");
    directory(&bin);
    let mut environ = plain.environ().clone();
    let path = crate::environ::get(&environ, "PATH")
        .cloned()
        .expect("the case's environment holds a PATH");
    let git = std::env::split_paths(&path)
        .map(|directory| directory.join("git"))
        .find(|candidate| candidate.is_file())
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
    let cargo = wrapper("cargo", Path::new(plain.cargo()));
    let python = wrapper("python3", Path::new(plain.python()));
    wrapper("git", &git);
    let searched =
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&path)))
            .expect("the search path joins");
    set(&mut environ, "PATH", searched);
    let sources = Sources::new(
        plain.root().to_path_buf(),
        plain.build().to_path_buf(),
        environ,
    )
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

/// `idle` runs `rows` and asserts that each leaves every replying stand-in's log as it stood and starts
/// no child of [`watched`], then runs `control`, whose check reads every reply and starts children.
fn idle(rows: &[&str], control: &str) {
    let tree = tree(&[]);
    let (mut sources, starts) = watched(&tree);
    let replies = tree.unread();
    assert!(!replies.is_empty());
    for name in rows {
        replayed(name, &mut sources, "");
        assert_eq!(tree.unread(), replies, "{name}");
        assert_eq!(starts.lines(), Vec::<String>::new(), "{name}");
    }
    replayed(control, &mut sources, "");
    assert_eq!(tree.unread(), Vec::<String>::new(), "{control}");
    assert!(!starts.lines().is_empty(), "{control}");
}

#[test]
fn the_usage_and_help_texts_are_the_recorded_ones_under_the_two_edits() {
    let texts = members(recorded("texts"));
    for (key, entry) in [
        ("usage", USAGE),
        ("help", HELP),
        ("check usage", CHECK_USAGE),
        ("check help", CHECK_HELP),
        ("floors usage", FLOORS_USAGE),
        ("floors help", FLOORS_HELP),
    ] {
        let text = string(texts.get(key).expect("the document holds each text")).to_string();
        assert_ne!(edited_text(&text), text, "{key}");
        assert_eq!(edited_text(&text), entry, "{key}");
    }
}

#[test]
fn help_at_both_levels_prints_the_recorded_text_and_starts_nothing() {
    idle(&["help", "long top help", "check help"], "check");
    idle(&["floors help"], "floors 4000");
}

#[test]
fn an_absent_or_unknown_command_word_is_a_usage_fault_and_report_and_ticket_are_unknown() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    replayed("no command", &mut sources, "");
    let unknown = replayed("another word", &mut sources, "");
    for word in ["report", "ticket"] {
        let found = ran(&[word.to_owned()], &mut sources);
        let own = unknown.err.replace("'frob'", &format!("'{word}'"));
        assert_ne!(own, unknown.err);
        assert_eq!(
            found,
            Ran {
                exit: 2,
                out: String::new(),
                err: own,
            },
            "{word}"
        );
    }
}

#[test]
fn a_count_that_is_missing_or_no_integer_is_a_usage_fault() {
    idle(
        &[
            "no count",
            "no integer",
            "a count with two separators in a row",
            "a usage fault over a refused manifest",
        ],
        "floors 0",
    );
}

#[test]
fn a_count_is_read_as_python_3_9_reads_an_integer_text() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    for (name, plain) in [
        (
            "a count with a sign, spaces, a separator and Arabic-Indic digits",
            "floors 4000",
        ),
        ("a count of minus zero", "floors 0"),
    ] {
        let found = replayed(name, &mut sources, "");
        assert_eq!(found, replayed(plain, &mut sources, ""), "{name}");
    }
    idle(&["a count of 4301 digits"], "a count of 4300 digits");
    let minus = row("a negative count of an Arabic-Indic digit");
    let script = expected(minus, "", "");
    assert_eq!(
        (script.exit, script.err.as_str()),
        (2, "measurement-frame: refused: --requests is negative\n")
    );
    let inputs = Inputs::of(minus);
    let found = ran(&recorded_args(minus, &inputs.path(), ""), &mut sources);
    let own = format!(
        "{FLOORS_USAGE}\nmeasurement-frame floors: error: argument --requests: expected one argument\n"
    );
    assert_eq!(
        found,
        Ran {
            exit: 2,
            out: String::new(),
            err: own,
        }
    );
}

#[test]
fn the_command_refusals_and_the_count_read_stand_behind_the_four_reads() {
    idle(
        &[
            "a negative count over a refused manifest",
            "a count above the largest over a refused manifest",
            "an empty base over a refused manifest",
        ],
        "check",
    );
    idle(
        &[
            "a negative count over a refused record",
            "a count above the largest over a refused record",
            "an empty base over a refused record",
            "a ceiling past R6 over a refused catalog",
        ],
        "check",
    );
}

#[test]
fn check_over_the_recorded_inputs_prints_its_open_items_whole() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let found = replayed("check", &mut sources, "");
    let open = json::parse_unique(&found.out).expect("the output is JSON");
    assert!(!items(members(&open).get("open").expect("an open list")).is_empty());
}

#[test]
fn a_count_of_zero_and_the_largest_print_their_floors_and_one_above_is_refused_ahead_of_the_check()
{
    let tree = tree(&[]);
    let (mut sources, starts) = watched(&tree);
    let replies = tree.unread();
    let above = row("floors above the largest");
    let script = expected(above, "", "");
    assert_eq!((script.exit, script.err.as_str()), (0, ""));
    let inputs = Inputs::of(above);
    let found = ran(&recorded_args(above, &inputs.path(), ""), &mut sources);
    assert_eq!(
        found,
        Ran {
            exit: 2,
            out: String::new(),
            err: "measurement-frame: refused: --requests 18446744073709551616 is above \
                  18446744073709551615, the largest count a floor takes\n"
                .to_owned(),
        }
    );
    assert_eq!(tree.unread(), replies);
    assert_eq!(starts.lines(), Vec::<String>::new());
    for name in ["floors at the largest", "floors 0", "floors 4000"] {
        replayed(name, &mut sources, "");
    }
    assert_eq!(tree.unread(), Vec::<String>::new());
    assert!(!starts.lines().is_empty());
}

fn printed(found: &Ran) -> Object {
    match json::parse_unique(&found.out).expect("the line is JSON") {
        Value::Object(printed) => printed,
        other => panic!("the line is an object, not {other:?}"),
    }
}

#[test]
fn the_floors_command_prints_the_4000_request_example() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let found = ran(
        &["floors", "--requests", "4000"].map(String::from),
        &mut sources,
    );
    assert_eq!((found.exit, found.err.as_str()), (0, ""));
    let printed = printed(&found);
    let kinds: Vec<(String, String)> = members(printed.get("kinds").expect("the kinds"))
        .iter()
        .map(|(name, kind)| (name.to_string(), string(kind).to_string()))
        .collect();
    let expected = [
        ("p50", "quantile"),
        ("p90", "quantile"),
        ("p99", "quantile"),
        ("p999", "edge"),
    ]
    .map(|(name, kind)| (name.to_owned(), kind.to_owned()));
    assert_eq!(kinds, expected);
    let (records, _) = committed();
    let (m, tail, z) = level(
        records.get(RecordKind::Statistics).document(),
        records.get(RecordKind::Policy).document(),
    )
    .expect("the committed records give a level");
    assert_eq!(printed.get("m"), Some(&Value::Integer(m.into())));
    assert_eq!(printed.get("per_tail"), Some(&Value::Float(tail)));
    assert_eq!(printed.get("z"), Some(&Value::Float(z)));
    assert_eq!((m, tail), (11, 0.05 / 22.0));
}

#[test]
fn a_small_accepted_alpha_keeps_a_finite_z() {
    let name = "a small accepted alpha";
    let inputs = Inputs::of(row(name));
    let (records, log) = load(&inputs.0.0.join("records")).expect("the written records load");
    let (manifest, _) = read_document(&inputs.0.0.join("manifest.json"), Form::Text)
        .expect("the recorded manifest reads");
    let qualification = members(&manifest)
        .get("qualification")
        .expect("a qualification");
    let tree = tree(&[]);
    let mut sources = tree.sources();
    check(&mut sources, &records, &log, qualification, None).expect("the records check");
    let (_, tail, z) = level(
        records.get(RecordKind::Statistics).document(),
        records.get(RecordKind::Policy).document(),
    )
    .expect("the records give a level");
    assert_eq!(tail, 1e-16 / 22.0);
    assert!(z > 8.0, "{z}");
    let found = replayed(name, &mut sources, "");
    assert_eq!(printed(&found).get("z"), Some(&Value::Float(z)));
}

#[test]
fn a_negative_request_count_is_refused_as_itself() {
    idle(&["a negative count"], "floors 0");
}

#[test]
fn the_committed_records_check_and_a_report_writes_no_pass() {
    let log = input("log");
    let rewritten = match row("a base with a rewritten log").get("committed") {
        Some(Value::String(rewritten)) => rewritten.to_string(),
        other => panic!("the row holds its committed log, not {other:?}"),
    };
    for (name, at_base, at_head) in [
        ("a base with the log", Some(&log), &rewritten),
        ("a base with a rewritten log", Some(&rewritten), &log),
        ("a base without a log", None, &rewritten),
    ] {
        let files: Vec<(&str, &[u8])> = at_base.iter().map(|log| (LOG, log.as_bytes())).collect();
        let tree = tree(&files);
        let base = commit(tree.root(), name);
        let head = tree.root().join(LOG);
        if at_base.is_some() {
            std::fs::remove_file(&head).expect("the committed log is removed");
        }
        written(&head, at_head.as_bytes());
        assert_ne!(commit(tree.root(), "head"), base);
        let mut sources = tree.sources();
        replayed(name, &mut sources, &base);
    }
    let tree = tree(&[(LOG, log.as_bytes())]);
    let base = commit(tree.root(), "base");
    let (mut sources, starts) = watched(&tree);
    let replies = tree.unread();
    replayed("an empty base", &mut sources, "");
    assert_eq!(tree.unread(), replies);
    assert_eq!(starts.lines(), Vec::<String>::new());
    replayed("a base with the log", &mut sources, &base);
    assert_eq!(tree.unread(), Vec::<String>::new());
    assert!(!starts.lines().is_empty());
    let live = std::fs::read_to_string(top().join(LOG)).expect("the committed log reads");
    let mut rewritten = json::parse_unique(&live).expect("the committed log is JSON");
    let steps = json::parse_unique(&format!(
        r#"[["set", ["statistics"], [{{"version": 1, "sha256": "{}"}}]]]"#,
        "0".repeat(64)
    ))
    .expect("the edit is JSON");
    edited(&mut rewritten, &steps);
    let rewritten = self_test_text(&rewritten);
    let refusal = "measurement-frame: refused: malformed measurement records: the statistics \
                   revisions rewrite or drop an entry the earlier log holds\n";
    for (at_base, at_head, err) in [
        (Some(&live), &rewritten, ""),
        (Some(&rewritten), &live, refusal),
        (None, &rewritten, ""),
    ] {
        let files: Vec<(&str, &[u8])> = at_base.iter().map(|log| (LOG, log.as_bytes())).collect();
        let tree = Tree::committed(&[], &files);
        let base = commit(tree.root(), "base");
        let head = tree.root().join(LOG);
        if at_base.is_some() {
            std::fs::remove_file(&head).expect("the committed log is removed");
        }
        written(&head, at_head.as_bytes());
        assert_ne!(commit(tree.root(), "head"), base);
        let mut sources = tree.sources();
        let found = ran(&["check", "--base", &base].map(String::from), &mut sources);
        assert_eq!(
            (found.exit, found.err.as_str()),
            (u8::from(!err.is_empty()) * 2, err)
        );
        assert_eq!(found.out.is_empty(), !err.is_empty());
    }
}

#[test]
fn a_manifest_whose_large_object_ceiling_leaves_r6_is_refused() {
    idle(
        &[
            "check over a large-object ceiling past R6",
            "a ceiling past R6 over a refused record",
        ],
        "check",
    );
    idle(
        &["floors over a large-object ceiling past R6"],
        "floors 4000",
    );
    idle(
        &["floors 10 over a large-object ceiling past R6"],
        "floors 10",
    );
    let steps = row("check over a large-object ceiling past R6")
        .get("edits")
        .map(members)
        .and_then(|edits| edits.get("manifest"))
        .expect("the row edits the manifest");
    let (mut manifest, _) =
        read_document(&top().join("scripts/hardware-profiles.json"), Form::Text)
            .expect("the committed manifest reads");
    edited(&mut manifest, steps);
    let scratch = Scratch::new("command-ceiling");
    let path = scratch.0.join("manifest.json");
    written(&path, self_test_text(&manifest).as_bytes());
    let path = path.to_str().expect("a scratch path is UTF-8");
    let tree = Tree::committed(&[], &[]);
    let (mut sources, starts) = watched(&tree);
    let replies = tree.unread();
    assert!(!replies.is_empty());
    for args in [&["check"][..], &["floors", "--requests", "10"]] {
        let mut edited_args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        edited_args.extend(["--manifest".to_owned(), path.to_owned()]);
        let found = ran(&edited_args, &mut sources);
        assert_eq!(
            found,
            Ran {
                exit: 2,
                out: String::new(),
                err: "measurement-frame: refused: malformed qualification: workload \
                      large-object p99_ms over 5.0\n"
                    .to_owned(),
            },
            "{args:?}"
        );
        assert_eq!(tree.unread(), replies, "{args:?}");
        assert_eq!(starts.lines(), Vec::<String>::new(), "{args:?}");
    }
    for args in [&["check"][..], &["floors", "--requests", "10"]] {
        let found = ran(
            &args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>(),
            &mut sources,
        );
        assert_eq!((found.exit, found.err.as_str()), (0, ""), "{args:?}");
    }
    assert_eq!(tree.unread(), Vec::<String>::new());
    assert!(!starts.lines().is_empty());
}

#[test]
fn a_refused_manifest_catalog_and_record_each_come_through_as_the_first_refusal() {
    idle(
        &[
            "a refused manifest, catalog and record",
            "a refused catalog and record",
            "a refused record",
        ],
        "check",
    );
}

/// `Full` refuses every write as a full device does.
struct Full;

impl Write for Full {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(28))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `Unflushed` takes every write and refuses its flush.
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
    let inputs = Inputs::of(row);
    let args: Vec<OsString> = recorded_args(row, &inputs.path(), "")
        .into_iter()
        .map(OsString::from)
        .collect();
    command(&top(), &args, sources, out, err)
}

#[test]
fn a_failed_write_of_either_stream_exits_120() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let mut err = Vec::new();
    assert_eq!(
        through("floors 4000", &mut sources, &mut Unflushed, &mut err),
        120
    );
    assert_eq!(
        String::from_utf8(err).expect("the error stream is UTF-8"),
        "measurement-frame: standard output: No space left on device (os error 28)\n"
    );
    for name in ["help", "floors 4000"] {
        let mut err = Vec::new();
        assert_eq!(
            through(name, &mut sources, &mut Full, &mut err),
            120,
            "{name}"
        );
        assert_eq!(
            String::from_utf8(err).expect("the error stream is UTF-8"),
            "measurement-frame: standard output: No space left on device (os error 28)\n",
            "{name}"
        );
        let mut out = Vec::new();
        assert_eq!(
            through(name, &mut sources, &mut out, &mut Full),
            0,
            "{name}"
        );
        assert!(!out.is_empty(), "{name}");
    }
    for name in ["a negative count", "no command"] {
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
fn checkout_sources_takes_the_resolved_top_and_the_first_variable_of_each_name() {
    let scratch = Scratch::new("command-top");
    let real = scratch.0.join("real");
    directory(&real);
    std::os::unix::fs::symlink("real", scratch.0.join("alias")).expect("the link is made");
    let environ = vec![
        (OsString::from("A"), OsString::from("1")),
        (OsString::from("B"), OsString::from("2")),
        (OsString::from("A"), OsString::from("3")),
    ];
    let sources =
        checkout_sources(&scratch.0.join("alias"), environ.clone()).expect("the top resolves");
    let resolved = real.canonicalize().expect("the directory resolves");
    assert_ne!(scratch.0.join("alias"), resolved);
    assert_eq!(sources.root(), resolved);
    assert_eq!(sources.build(), resolved);
    assert_eq!(sources.environ(), &environ[..2]);
    assert_eq!(sources.cargo(), "cargo");
    assert_eq!(sources.python(), "python3");
    assert_eq!(sources.limit(), Duration::from_secs(600));
    assert_eq!(sources.blob_limit(), READ_LIMIT);
    std::os::unix::fs::symlink("loop", scratch.0.join("loop")).expect("the loop is made");
    assert_eq!(
        checkout_sources(&scratch.0.join("loop"), Vec::new())
            .map(drop)
            .map_err(|error| error.to_string()),
        Err(format!(
            "symlink loop from {}",
            scratch.0.join("loop").display()
        ))
    );
}

#[test]
fn a_top_that_does_not_resolve_is_refused_on_one_line() {
    let scratch = Scratch::new("command-line");
    let looped = scratch.0.join("a\nloop");
    std::os::unix::fs::symlink("a\nloop", &looped).expect("the loop is made");
    let error = checkout_sources(&looped, Vec::new())
        .map(drop)
        .expect_err("a loop does not resolve");
    assert!(error.to_string().contains('\n'));
    let mut err = Vec::new();
    assert_eq!(refused(&mut err, &unresolved(&looped, &error)), 2);
    let line = String::from_utf8(err).expect("the error stream is UTF-8");
    assert!(
        line.starts_with("measurement-frame: refused: the checkout "),
        "{line}"
    );
    assert_eq!(line.matches('\n').count(), 1, "{line}");
    assert!(line.ends_with("loop\n"), "{line}");
}

#[test]
fn a_standard_stream_opened_for_reading_fails_its_write_with_120() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let read_only = File::open("/dev/null").expect("the null device opens for reading");
    let writable = OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .expect("the null device opens for writing");
    let mut err = Vec::new();
    let mut out = Unbuffered(read_only.as_fd());
    assert_eq!(through("help", &mut sources, &mut out, &mut err), 120);
    assert_eq!(
        String::from_utf8(err).expect("the error stream is UTF-8"),
        "measurement-frame: standard output: Bad file descriptor (os error 9)\n"
    );
    let mut err = Vec::new();
    let mut out = Unbuffered(writable.as_fd());
    assert_eq!(through("help", &mut sources, &mut out, &mut err), 0);
    assert!(err.is_empty());
    let mut out = Vec::new();
    let mut err = Unbuffered(read_only.as_fd());
    assert_eq!(through("help", &mut sources, &mut out, &mut err), 0);
    assert!(!out.is_empty());
    for name in ["no command", "a negative count"] {
        let mut out = Vec::new();
        let mut err = Unbuffered(read_only.as_fd());
        assert_eq!(
            through(name, &mut sources, &mut out, &mut err),
            120,
            "{name}"
        );
        let mut err = Unbuffered(writable.as_fd());
        assert_eq!(through(name, &mut sources, &mut out, &mut err), 2, "{name}");
        assert!(out.is_empty(), "{name}");
    }
}

const ROLE: &str = "KESTRIKE_FRAME_COMMAND_ROLE";
const ROLE_FILTER: &str = "measurement_frame::command::tests::role_of_the_closed_streams";

#[test]
fn closed_standard_streams_take_every_byte() {
    let scratch = Scratch::new("command-closed");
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
        std::fs::read_to_string(scratch.0.join("result")).expect("the role wrote its result"),
        "closed 0 2 2"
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
    let usage = run(&top(), &[OsString::from("frob")]);
    let refusal = run(&top(), &["check", "--base", ""].map(OsString::from));
    File::create_new(Path::new(&scratch).join("result"))
        .and_then(|mut result| write!(result, "{state} {help} {usage} {refusal}"))
        .expect("the result is written");
}

#[test]
fn an_expected_stream_keeps_a_placed_path_as_it_is() {
    let row = row("a ceiling past R6 over a refused catalog");
    let inputs = "/scratch/measurement-frame.py/{base}";
    let found = expected(row, inputs, "0123");
    assert!(
        found
            .err
            .contains("'/scratch/measurement-frame.py/{base}/obligations.json'"),
        "{}",
        found.err
    );
    assert!(recorded_args(row, inputs, "0123").contains(&format!("{inputs}/obligations.json")));
}

#[test]
fn a_refusal_of_the_floors_check_or_of_prior_log_comes_through_as_itself() {
    let listed = tree(&[]);
    let mut sources = listed.sources();
    replayed(
        "floors over a log whose last statistics digest is wrong",
        &mut sources,
        "",
    );
    replayed("floors 4000", &mut sources, "");
    let committed_tree = tree(&[]);
    let base = commit(committed_tree.root(), "base");
    let mut sources = committed_tree.sources();
    replayed("a base that names no commit", &mut sources, "");
    replayed("a base without a log", &mut sources, &base);
}

#[test]
fn a_fault_of_a_read_comes_through_the_refusal_line_with_the_entry_s_own_sentence() {
    let tree = tree(&[]);
    let (mut sources, starts) = watched(&tree);
    let replies = tree.unread();
    let fault = row("a catalog whose records member is a number");
    let prefix = "measurement-frame: refused: ";
    let script = expected(fault, "", "");
    assert_eq!((script.exit, script.out.as_str()), (2, ""));
    assert!(script.err.starts_with(prefix), "{}", script.err);
    let inputs = Inputs::of(fault);
    let found = ran(&recorded_args(fault, &inputs.path(), ""), &mut sources);
    let own = format!(
        "{prefix}catalog {}/obligations.json holds records of type int, which holds no items\n",
        inputs.path()
    );
    assert_ne!(own, script.err);
    assert_eq!(
        found,
        Ran {
            exit: 2,
            out: String::new(),
            err: own,
        }
    );
    assert_eq!(tree.unread(), replies);
    assert_eq!(starts.lines(), Vec::<String>::new());
    replayed("check", &mut sources, "");
    assert_eq!(tree.unread(), Vec::<String>::new());
    assert!(!starts.lines().is_empty());
}

#[test]
fn a_unique_prefix_selects_its_option_and_each_command_takes_its_own_options() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let prefixed = replayed("floors by unique prefixes", &mut sources, "");
    assert_eq!(prefixed, replayed("floors 4000", &mut sources, ""));
    for name in [
        "an ambiguous prefix",
        "an empty base by a prefix",
        "check with the count of floors",
        "floors with the base of check",
    ] {
        replayed(name, &mut sources, "");
    }
}

#[test]
fn an_attached_value_of_two_dashes_is_the_value_itself() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let usage = format!(
        "{FLOORS_USAGE}\nmeasurement-frame floors: error: argument --requests: invalid int value: '--'\n"
    );
    for (name, script_exit, err) in [
        (
            "a base of two dashes attached",
            2,
            "measurement-frame: refused: revision '--' names no commit of this repository\n"
                .to_owned(),
        ),
        ("a count of two dashes attached", 2, usage.clone()),
        ("a count of two dashes attached and a later count", 0, usage),
    ] {
        let row = row(name);
        let inputs = Inputs::of(row);
        let script = expected(row, &inputs.path(), "");
        assert_eq!(script.exit, script_exit, "{name}");
        let found = ran(&recorded_args(row, &inputs.path(), ""), &mut sources);
        assert_ne!(found, script, "{name}");
        assert_eq!(
            found,
            Ran {
                exit: 2,
                out: String::new(),
                err,
            },
            "{name}"
        );
    }
}

#[test]
fn an_empty_attachment_to_the_short_help_is_the_usage_fault_of_the_long_help() {
    let tree = tree(&[]);
    let (mut sources, starts) = watched(&tree);
    let replies = tree.unread();
    for name in [
        "an empty attachment to the long help",
        "an empty attachment to the long help of check",
        "an empty attachment to the long help of floors",
    ] {
        let long = replayed(name, &mut sources, "");
        let row = row(name);
        let inputs = Inputs::of(row);
        let short: Vec<String> = recorded_args(row, &inputs.path(), "")
            .into_iter()
            .map(|arg| {
                if arg == "--help=" {
                    "-h=".to_owned()
                } else {
                    arg
                }
            })
            .collect();
        assert!(short.iter().any(|arg| arg == "-h="), "{name}");
        assert_eq!(ran(&short, &mut sources), long, "{name}");
    }
    assert_eq!(tree.unread(), replies);
    assert_eq!(starts.lines(), Vec::<String>::new());
    replayed("check", &mut sources, "");
    assert_eq!(tree.unread(), Vec::<String>::new());
    assert!(!starts.lines().is_empty());
}

#[test]
fn a_usage_fault_writes_a_code_point_unicode_13_leaves_unassigned_as_itself() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let row = row("a count of an unassigned character");
    let inputs = Inputs::of(row);
    let script = expected(row, &inputs.path(), "");
    let own = script.err.replace("'\\u0378'", "'\u{378}'");
    assert_ne!(own, script.err);
    assert_eq!(
        ran(&recorded_args(row, &inputs.path(), ""), &mut sources),
        Ran {
            exit: script.exit,
            out: script.out,
            err: own,
        }
    );
}
