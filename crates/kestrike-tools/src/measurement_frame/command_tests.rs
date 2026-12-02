use std::ffi::OsString;
use std::fs::DirBuilder;
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use super::{
    CHECK_HELP, CHECK_USAGE, FLOORS_HELP, FLOORS_USAGE, HELP, USAGE, checkout_sources, command,
};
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

/// `indented_by_one` writes `value` as Python's `json.dumps(value, indent=1)` with a line feed: members
/// in document order, one space for each level.
fn indented_by_one(value: &Value) -> String {
    let mut text = String::new();
    for line in json::indented_in_order(value).split('\n') {
        let depth = line.len() - line.trim_start_matches(' ').len();
        text.push_str(&line[depth / 2..]);
        text.push('\n');
    }
    text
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
                        indented_by_one(&document)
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

fn placed(text: &str, inputs: &str, base: &str) -> String {
    text.replace("{inputs}", inputs).replace("{base}", base)
}

fn recorded_args(row: &Object, inputs: &str, base: &str) -> Vec<String> {
    items(row.get("args").expect("a row holds its arguments"))
        .iter()
        .map(|arg| placed(&string(arg).to_string(), inputs, base))
        .collect()
}

/// `expected` is the row's exit and streams, both streams with `{inputs}` and `{base}` placed and the
/// document's `edits` applied.
fn expected(row: &Object, inputs: &str, base: &str) -> Ran {
    let stream = |name: &str| {
        let text = string(row.get(name).expect("a row holds both streams")).to_string();
        edited_text(&placed(&text, inputs, base))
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

/// `idle` runs `rows` and asserts that each leaves every replying stand-in's log as it stood, then runs
/// `control`, whose check reads every reply.
fn idle(rows: &[&str], control: &str) {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let replies = tree.unread();
    assert!(!replies.is_empty());
    for name in rows {
        replayed(name, &mut sources, "");
        assert_eq!(tree.unread(), replies, "{name}");
    }
    replayed(control, &mut sources, "");
    assert_eq!(tree.unread(), Vec::<String>::new(), "{control}");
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
    idle(&["help", "check help"], "check");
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
    let mut sources = tree.sources();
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
    for name in ["floors at the largest", "floors 0", "floors 4000"] {
        replayed(name, &mut sources, "");
    }
    assert_eq!(tree.unread(), Vec::<String>::new());
}

fn owned(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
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
    let found = ran(&owned(&["floors", "--requests", "4000"]), &mut sources);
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
    let mut sources = tree.sources();
    let replies = tree.unread();
    replayed("an empty base", &mut sources, "");
    assert_eq!(tree.unread(), replies);
    replayed("a base with the log", &mut sources, &base);
    assert_eq!(tree.unread(), Vec::<String>::new());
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
