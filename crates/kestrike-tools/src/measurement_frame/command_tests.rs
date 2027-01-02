use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use super::{
    CHECK_HELP, FLOORS_HELP, HELP, REPORT_HELP, Reporter, TICKET_HELP, Unbuffered,
    checkout_sources, command, lane, refused, run, unresolved, usage,
};
use crate::environ::set;
use crate::fixtures::tests::script;
use crate::hardware_lane::ENVELOPE;
use crate::heap::{asked, limited};
use crate::hit_gate::run_support::{Arranged, EPISODE, client_named, text as gate_text};
use crate::hit_gate::test_support::{
    CANDIDATE, DIGEST, MAIN, REQUESTS, UNFIT_LIMIT, padded, repeated, top,
};
use crate::hit_gate::{
    Form, Lane, ObligationIds, READ_LIMIT, Refusal, parse_unique, read_document, read_file, render,
};
use crate::json::{self, Object, Value};
use crate::judges;
use crate::measurement_frame::binding::tests::COMMIT;
use crate::measurement_frame::edits_support::string;
use crate::measurement_frame::frame_support::{Tree, edited, written};
use crate::measurement_frame::measure_support::{Valued, noise, regressing};
use crate::measurement_frame::records::{RecordKind, Records, canonical};
use crate::measurement_frame::records_support::{build, committed, object};
use crate::measurement_frame::report::comparison_support::{
    BASE, Comparison, IDLE, PATCH, TARGET, WARM, passing_gate, scored_campaign,
};
use crate::measurement_frame::report::{Judges, Own, report_by};
use crate::measurement_frame::report_support::{
    Campaign, at, at_mut, holding, id_at, pinned, supported, word,
};
use crate::measurement_frame::samples::per_request;
use crate::measurement_frame::test_support::{
    Opens, counts, items, members, padded_key, shell_word,
};
use crate::measurement_frame::tracked_tree::commit;
use crate::measurement_frame::{Sources, check, level, load, own_commit, pin, report, ticket};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::sizing_worksheet::check_support::command_support::input as worksheet_input;
use crate::sizing_worksheet::evaluate_support::self_test_text;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("command_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

const FILES: [(&str, &str); 8] = [
    ("manifest", "manifest.json"),
    ("obligations", "obligations.json"),
    ("frame", "records/frame.json"),
    ("statistics", "records/statistics.json"),
    ("policy", "records/policy.json"),
    ("log", "records/revisions.json"),
    ("campaign", "campaign.json"),
    ("receipt", "receipt.json"),
];

const LOG: &str = "verification/measurement/revisions.json";

/// The build-time digest of the frame's judge, which the entry writes as a receipt's `judge_sha256`.
fn judge() -> &'static str {
    judges::digest("measurement_frame").expect("the build holds the frame's digest")
}

/// The build-time digest of the hit gate's judge, which a receipt's hit gate part writes.
fn gate_judge() -> &'static str {
    judges::digest("hit_gate").expect("the build holds the hit gate's digest")
}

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

thread_local! {
    /// The directory that [`entered`] runs its call in on this thread; `within` alone sets it.
    static PRIVATE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// `within` runs `call` on a thread that holds its own working directory, which leaves the test
/// process's working directory as it is. On that thread each call through [`entered`] runs in
/// `directory`, and the rest of `call` runs in the starting directory, where a relative temporary
/// directory resolves.
fn within<T: Send>(directory: &Path, call: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds
                // its own working directory.
                let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
                assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
                PRIVATE.set(Some(directory.to_owned()));
                call()
            })
            .join()
            .expect("the thread's call returns")
    })
}

/// `Returned` returns its thread to the directory it holds when it drops, so the thread leaves a
/// private directory where the call inside it unwinds too.
struct Returned(PathBuf);

impl Drop for Returned {
    fn drop(&mut self) {
        let returned = std::env::set_current_dir(&self.0);
        if !std::thread::panicking() {
            returned.expect("the thread returns to its starting directory");
        }
    }
}

/// `entered` runs `call` in the directory `within` gave this thread and returns the thread to the
/// directory it came from, where `call` returns and where it panics; on a thread with no such
/// directory it runs `call` where the thread is.
fn entered<T>(call: impl FnOnce() -> T) -> T {
    let Some(private) = PRIVATE.with_borrow(Clone::clone) else {
        return call();
    };
    let start = std::env::current_dir().expect("the starting directory reads");
    std::env::set_current_dir(&private).expect("the thread enters its directory");
    let _returned = Returned(start);
    call()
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

/// `Inputs` holds a row's inputs at the paths of `FILES`: a directory for each name of the row's
/// `directories`; at each other path, the row's `replaced` text where it holds the name, else the
/// recorded text, then that text's document with the row's `edits` for the name applied, then the
/// row's `appended` text for the name, with the frame's build-time digest at each `{judge_sha256}`.
/// The recorder builds a row's files in the same order.
struct Inputs(Scratch);

impl Inputs {
    fn of(row: &Object) -> Self {
        Self::labeled(row, "command")
    }

    /// `labeled` builds the row's inputs in a scratch directory whose name holds `label`.
    fn labeled(row: &Object, label: &str) -> Self {
        let scratch = Scratch::new(label);
        let edits = row.get("edits").map(members);
        let directories = row.get("directories").map_or(&[][..], items);
        let text_of = |member: &str, name: &str| {
            row.get(member)
                .and_then(|texts| members(texts).get(name))
                .map(|text| string(text).to_string())
        };
        for (name, file) in FILES {
            let path = scratch.0.join(file);
            if directories.iter().any(|entry| *string(entry) == name) {
                directory(&path);
                continue;
            }
            let text = text_of("replaced", name).unwrap_or_else(|| input(name));
            let text = match edits.and_then(|edits| edits.get(name)) {
                Some(steps) => {
                    let mut document = json::parse_unique(&text).expect("an edited text is JSON");
                    edited(&mut document, steps);
                    if name == "log" {
                        json::line(&document)
                    } else {
                        self_test_text(&document)
                    }
                }
                None => text,
            };
            let text = text + &text_of("appended", name).unwrap_or_default();
            written(&path, text.replace("{judge_sha256}", judge()).as_bytes());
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

fn ran<A: AsRef<OsStr>>(args: &[A], sources: &mut Sources) -> Ran {
    ran_by(args, sources, &mut report)
}

/// `ran_by` runs `command` for `args` with `reporter` in place of the public `report`.
fn ran_by<A: AsRef<OsStr>>(args: &[A], sources: &mut Sources, reporter: &mut Reporter<'_>) -> Ran {
    let args: Vec<OsString> = args.iter().map(|arg| arg.as_ref().to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = entered(|| command(&top(), &args, sources, reporter, &mut out, &mut err));
    Ran {
        exit,
        out: String::from_utf8(out).expect("the output is UTF-8"),
        err: String::from_utf8(err).expect("the error stream is UTF-8"),
    }
}

/// `placed` puts the frame's build-time digest at each `{judge_sha256}`, `base` at each `{base}` and
/// `inputs` at each `{inputs}` of `text`.
fn placed(text: &str, inputs: &str, base: &str) -> String {
    let place = |part: &str| {
        part.replace("{judge_sha256}", judge())
            .replace("{base}", base)
    };
    let mut parts = text.split("{inputs}");
    let mut out = place(parts.next().unwrap_or_default());
    for part in parts {
        match part.split_once('\'').filter(|_| out.ends_with('\'')) {
            Some((rest, behind)) => {
                out.pop();
                out += &Text::from(format!("{inputs}{}", place(rest))).repr();
                out += &place(behind);
            }
            None => {
                out += inputs;
                out += &place(part);
            }
        }
    }
    out
}

/// `recorded_args` places each argument of the row that is UTF-8, and gives an argument with a lone
/// surrogate the bytes that the script's file system encoding gives it.
fn recorded_args(row: &Object, inputs: &str, base: &str) -> Vec<OsString> {
    items(row.get("args").expect("a row holds its arguments"))
        .iter()
        .map(|arg| {
            let arg = string(arg);
            arg.to_str().map_or_else(
                || arg.to_os().expect("a surrogate argument has its bytes"),
                |text| OsString::from(placed(text, inputs, base)),
            )
        })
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

fn replayed(name: &str, sources: &mut Sources, base: &str) -> Ran {
    replay(row(name), sources, base)
}

/// `replay` runs `command` for `row` over its inputs and asserts the row's exit and both streams,
/// byte for byte; it asserts the placed `written` text at the row's placed `output`, and no
/// `out.json` where the row holds no `output`.
fn replay(row: &Object, sources: &mut Sources, base: &str) -> Ran {
    replay_labeled(row, sources, base, "command")
}

/// `replay_labeled` is [`replay`] with the row's inputs under a scratch name that holds `label`.
fn replay_labeled(row: &Object, sources: &mut Sources, base: &str, label: &str) -> Ran {
    let name = string(row.get("name").expect("a row is named")).to_string();
    let inputs = Inputs::labeled(row, label);
    let path = inputs.path();
    let found = ran(&recorded_args(row, &path, base), sources);
    assert_eq!(found, expected(row, &path, base), "{name}");
    match row.get("output") {
        Some(output) => {
            let output = placed(&string(output).to_string(), &path, base);
            let text = string(
                row.get("written")
                    .expect("a row with an output holds its file"),
            );
            let file = std::fs::read_to_string(&output).expect("the output reads");
            assert_eq!(file, placed(&text.to_string(), &path, base), "{name}");
        }
        None => assert!(!inputs.0.0.join("out.json").exists(), "{name}"),
    }
    found
}

/// `Starts` is the start log of a case's own wrappers: the Cargo command of a tree's `Sources` and
/// the `git` first on its `PATH` each append their name to `log`, then run the program they wrap by
/// its whole path.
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
    let cargo = wrapper("cargo", Path::new(plain.cargo()));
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
    .with_cargo(cargo.into_os_string());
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
fn the_usage_and_help_texts_are_the_recorded_ones_under_the_edit_of_the_program_s_name() {
    let texts = members(recorded("texts"));
    for (key, entry) in [
        ("usage", usage(HELP)),
        ("help", HELP),
        ("check usage", usage(CHECK_HELP)),
        ("check help", CHECK_HELP),
        ("floors usage", usage(FLOORS_HELP)),
        ("floors help", FLOORS_HELP),
        ("report usage", usage(REPORT_HELP)),
        ("report help", REPORT_HELP),
        ("ticket usage", usage(TICKET_HELP)),
        ("ticket help", TICKET_HELP),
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
fn an_absent_or_unknown_command_word_is_a_usage_fault() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    replayed("no command", &mut sources, "");
    replayed("another word", &mut sources, "");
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
    let minus = replayed(
        "a negative count of an Arabic-Indic digit",
        &mut sources,
        "",
    );
    assert_eq!(
        (minus.exit, minus.err.as_str()),
        (2, "measurement-frame: refused: --requests is negative\n")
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

/// The `statistics.rs` reply witnesses the `request_tail` hardware-source lookup. The
/// `judgment.rs` reply witnesses the `hit_latency` hardware-source lookup. One decoded `path`
/// among the sources of the frame's fields, stages and calibration terms names each file, so the
/// replay of `check` reads both replies through those two lookups.
///
/// A check that resolves neither field's source leaves both unread; it passes each case that asks
/// for no unread reply where a third field anchors the same file.
///
/// A second citation of the same path fails the uniqueness check even when the JSON whitespace
/// differs. The case requires byte-for-byte equality between the frame texts of this command file
/// and the worksheet's.
#[test]
fn check_reads_the_reply_of_each_file_that_request_tail_or_hit_latency_alone_anchors() {
    let text = input("frame");
    assert!(
        worksheet_input("frame") == text,
        "the worksheet's command file holds this frame's text"
    );
    let frame = json::parse_unique(&text).expect("the recorded frame is JSON");
    let cited: Vec<&Text> = ["fields", "stages", "calibration"]
        .into_iter()
        .flat_map(|section| members(at(&frame, section)).iter())
        .flat_map(|(_, term)| members(at(term, "sources")).iter())
        .filter_map(|(_, source)| members(source).get("path").map(string))
        .collect();
    let tree = tree(&[]);
    let replies: Vec<String> = [
        (
            "request_tail",
            "crates/kestrike-tools/src/hit_gate/statistics.rs",
            "pub fn latency_us",
        ),
        (
            "hit_latency",
            "crates/kestrike-tools/src/hit_gate/judgment.rs",
            "pub fn judge",
        ),
    ]
    .into_iter()
    .map(|(field, path, symbol)| {
        let source = at(at(at(at(&frame, "fields"), field), "sources"), "hardware");
        assert_eq!(
            (at(source, "path"), at(source, "symbol")),
            (&word(path), &word(symbol)),
            "{field}"
        );
        let citing = cited.iter().filter(|cited| ***cited == path).count();
        assert_eq!(citing, 1, "the sources that cite {path}");
        hexdigest(&std::fs::read(tree.root().join(path)).expect("the anchor's file reads"))
    })
    .collect();
    let unread = tree.unread();
    assert!(
        replies.iter().all(|reply| unread.contains(reply)),
        "{replies:?}"
    );
    replayed("check", &mut tree.sources(), "");
    let unread = tree.unread();
    assert_eq!(
        replies
            .iter()
            .filter(|reply| unread.contains(reply))
            .collect::<Vec<_>>(),
        Vec::<&String>::new()
    );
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

/// The row `a base with the log` holds in its member `committed` the earlier log that its recorder
/// gave the script for the base: the recorder made no commit and put a stand-in in the place of
/// the script's lookup of the base's log, which returned the member. The case commits the member's
/// text at a base and replays the row over it, so the check reads the member through Git. A member
/// that kept a digest the inputs' log no longer holds, as one that a change of the frame's bytes
/// left behind, is an earlier log whose entry the records rewrite: the check refuses it, where the
/// row records exit 0. The case of the three bases commits the inputs' log for this row and reads
/// the member of the rewritten row alone, so it passes such a member.
///
/// The byte comparison with the inputs' log rejects a member that dropped its last frame entry.
/// The `a base with a rewritten log` fixture isolates changes to `statistics`.
#[test]
fn the_row_of_a_base_with_the_log_checks_over_the_log_its_member_holds() {
    let name = "a base with the log";
    let member = |name: &str| match row(name).get("committed") {
        Some(Value::String(committed)) => committed.to_string(),
        other => panic!("the row holds its committed log, not {other:?}"),
    };
    let committed = member(name);
    assert_eq!(committed, input("log"));
    let tree = tree(&[(LOG, committed.as_bytes())]);
    let base = commit(tree.root(), name);
    let mut sources = tree.sources();
    replayed(name, &mut sources, &base);
    let parsed = |text: &str| json::parse_unique(text).expect("a log is JSON");
    let rewritten = parsed(&member("a base with a rewritten log"));
    let log = parsed(&input("log"));
    let (rewritten, log) = (members(&rewritten), members(&log));
    assert_eq!(rewritten.without("statistics"), log.without("statistics"));
    assert_ne!(rewritten.get("statistics"), log.get("statistics"));
}

/// `check --base` reads the log of the commit its base names: a commit's id, a branch, `HEAD`, and
/// a tag's name or id where the tag ends at a commit. Each tree's first commit holds one log and
/// carries an annotated tag and a branch; `HEAD` is a second commit, which holds the other log.
/// The recorded row of the first commit's log stands at the tag's id, at the tag's name and at the
/// branch, and the recorded row of the other log at `HEAD`, byte for byte, for a first commit with
/// the log and for one with a rewritten log in turn. That rejects a base held to a commit's own
/// id, as a campaign's revision is, which would refuse the tag's id; a base whose log goes unread,
/// which would pass the rewritten log; and a read that takes `HEAD` for every name.
#[test]
fn check_reads_its_base_s_log_at_a_tag_s_id_its_name_a_branch_and_head() {
    use crate::measurement_frame::tracked_tree::{annotated, git};
    let log = input("log");
    let rewritten = match row("a base with a rewritten log").get("committed") {
        Some(Value::String(rewritten)) => rewritten.to_string(),
        other => panic!("the row holds its committed log, not {other:?}"),
    };
    let rows = [
        ("a base with the log", &log),
        ("a base with a rewritten log", &rewritten),
    ];
    for (tagged, later) in [(0, 1), (1, 0)] {
        let (at_base, base_log) = rows[tagged];
        let (at_head, head_log) = rows[later];
        let tree = tree(&[(LOG, base_log.as_bytes())]);
        let root = tree.root();
        let base = commit(root, at_base);
        let id = annotated(root, "tagged", &base, &base);
        git(root, &["branch", "side", &base]);
        let head = root.join(LOG);
        std::fs::remove_file(&head).expect("the committed log is removed");
        written(&head, head_log.as_bytes());
        assert_ne!(commit(root, at_head), base);
        let mut sources = tree.sources();
        for named in [id.as_str(), "tagged", "side"] {
            replayed(at_base, &mut sources, named);
        }
        replayed(at_head, &mut sources, "HEAD");
    }
}

/// `check --base` refuses a base that names a path in a commit and a base that opens with `:/`,
/// and reads the log of a base that names a commit by its message behind `HEAD`. The tree's
/// first commit holds the rewritten log of the recorded
/// row `a base with a rewritten log` and the files `notes` and `notes^{commit}`, for which Git's
/// lookup of `HEAD:notes^{commit}` prints a blob's id; `HEAD` is a second commit, which holds
/// the inputs' log under a message that the searched text does not match. `check --base
/// HEAD:notes` exits 2 with the refusal of a revision that names no commit and prints no open
/// list, and so does `check --base` with `:/` and the first commit's message. `check --base`
/// with `HEAD^{/`, that message and `}` gives the recorded refusal of
/// the rewritten row, and `check --base HEAD` replays the recorded row of a base with the log.
/// That rejects a check that takes the printed id for the commit, reads no log at it and skips
/// its comparison, one that takes the commit Git finds for a name that opens with `:/`, one that
/// skips the comparison at a base found by a message, and one that
/// reads `HEAD` for such a base.
#[test]
fn check_refuses_a_base_that_names_a_path_in_a_commit() {
    let name = "a base with the log";
    let rewritten = match row("a base with a rewritten log").get("committed") {
        Some(Value::String(rewritten)) => rewritten.to_string(),
        other => panic!("the row holds its committed log, not {other:?}"),
    };
    let tree = tree(&[
        (LOG, rewritten.as_bytes()),
        ("notes", b"notes\n"),
        ("notes^{commit}", b"other\n"),
    ]);
    let found = "Hold a rewritten log";
    let base = commit(tree.root(), found);
    let head = tree.root().join(LOG);
    std::fs::remove_file(&head).expect("the committed log is removed");
    written(&head, input("log").as_bytes());
    assert_ne!(commit(tree.root(), name), base);
    let mut sources = tree.sources();
    let inputs = Inputs::of(row(name));
    let args = recorded_args(row(name), &inputs.path(), "HEAD:notes");
    assert_eq!(
        ran(&args, &mut sources),
        Ran {
            exit: 2,
            out: String::new(),
            err: "measurement-frame: refused: revision 'HEAD:notes' names no commit of this \
                  repository\n"
                .to_owned(),
        }
    );
    let searched = format!(":/{found}");
    let args = recorded_args(row(name), &inputs.path(), &searched);
    assert_eq!(
        ran(&args, &mut sources),
        Ran {
            exit: 2,
            out: String::new(),
            err: format!(
                "measurement-frame: refused: revision '{searched}' names no commit of this \
                 repository\n"
            ),
        }
    );
    replayed(
        "a base with a rewritten log",
        &mut sources,
        &format!("HEAD^{{/{found}}}"),
    );
    replayed(name, &mut sources, "HEAD");
}

/// `check --base` ends as a fault at a base that a search by a message finds past a damaged
/// commit. Two tips hold one message, a commit made above both names them as its parents, and
/// the newer tip's object file, in the case's own store, holds a tree's bytes: the fixture's own
/// Git ends the search from the commit above with exit 0, the older commit's
/// id and an error on its standard error. `check` exits 2 with the refusal line that holds that
/// status and those words, and prints no open list. That rejects a check that takes the id
/// beside the error and compares the older commit's log.
#[test]
fn check_ends_as_a_fault_at_a_base_found_by_a_message_past_a_damaged_commit() {
    use crate::measurement_frame::tracked_tree::{answer, damaged, environ, git, output};
    let row = row("a base with the log");
    let tree = tree(&[(LOG, input("log").as_bytes())]);
    let root = tree.root();
    let message = "One message of two tips";
    let older = commit(root, message);
    git(root, &["branch", "side"]);
    written(&root.join("newer"), b"newer\n");
    let newer = commit(root, message);
    assert_ne!(newer, older);
    let identity = ["-c", "user.name=case", "-c", "user.email=case@example.com"];
    let kept = answer(root, &["rev-parse", &format!("{older}^{{tree}}")]);
    let made = [
        "commit-tree",
        "-m",
        "Above both tips",
        "-p",
        newer.as_str(),
        "-p",
        older.as_str(),
        kept.as_str(),
    ];
    let above = answer(root, &[&identity[..], &made[..]].concat());
    damaged(root, &newer, &kept);
    let base = format!("{above}^{{/{message}}}");
    let peeled = format!("{base}^{{commit}}");
    let lookup = [
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        peeled.as_str(),
    ];
    let searched = output(root, &environ(), &lookup);
    assert!(
        searched.status.code() == Some(0)
            && String::from_utf8_lossy(&searched.stdout).trim() == older
            && !searched.stderr.is_empty(),
        "Git prints the older commit at exit 0 and reports an error: {searched:?}"
    );
    let mut sources = tree.sources();
    let inputs = Inputs::of(row);
    let found = ran(&recorded_args(row, &inputs.path(), &base), &mut sources);
    assert_eq!(
        found,
        Ran {
            exit: 2,
            out: String::new(),
            err: format!(
                "measurement-frame: refused: git rev-parse of '{peeled}' exited 0: {}\n",
                String::from_utf8_lossy(&searched.stderr).trim()
            ),
        }
    );
}

/// `check --base` ends as a fault at a base below which Git cannot read a tree. The tree's first
/// commit holds the log; the bases are a commit whose root tree names a tree the store lacks as
/// `verification` and a commit object whose root tree the store lacks. The fixture's own Git ends
/// its listing of the log's path with a failure at each, and `check` exits 2 with the refusal
/// line that holds that status and those words, and prints no open list. That rejects a check
/// that reads such a base as one with no log and skips its comparison.
#[test]
fn check_ends_as_a_fault_at_a_base_whose_tree_git_cannot_read() {
    use crate::measurement_frame::tracked_tree::{environ, output, unread};
    let row = row("a base with the log");
    let tree = tree(&[(LOG, input("log").as_bytes())]);
    commit(tree.root(), "a base with the log");
    let mut sources = tree.sources();
    for base in unread(tree.root()) {
        let spec = format!(":(literal){LOG}");
        let listing = output(
            tree.root(),
            &environ(),
            &["ls-tree", "-z", "--full-tree", &base, "--", &spec],
        );
        assert!(!listing.status.success(), "{listing:?}");
        let inputs = Inputs::of(row);
        let found = ran(&recorded_args(row, &inputs.path(), &base), &mut sources);
        assert_eq!(
            found,
            Ran {
                exit: 2,
                out: String::new(),
                err: format!(
                    "measurement-frame: refused: git ls-tree of '{base}:{LOG}' exited {}: {}\n",
                    crate::python::returncode(listing.status),
                    String::from_utf8_lossy(&listing.stderr).trim()
                ),
            }
        );
    }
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
    let (records, _) = committed();
    let mut campaign = Campaign::new(records);
    campaign.cell("hit_latency", "hardware", "h1", None, &[]);
    let scratch = Scratch::new("command-report");
    let (path, output) = (
        scratch.0.join("campaign.json"),
        scratch.0.join("receipt.json"),
    );
    written(&path, json::line(&campaign.value).as_bytes());
    let tree = Tree::committed(&[], &[]);
    let args = [
        OsString::from("report"),
        "--campaign".into(),
        path.clone().into(),
        "--output".into(),
        output.clone().into(),
    ];
    let found = ran(&args, &mut tree.sources());
    assert_eq!(
        (found.exit, found.out.as_str(), found.err.as_str()),
        (1, "", "")
    );
    let data = std::fs::read(&output).expect("the receipt reads");
    let receipt = json::parse(std::str::from_utf8(&data).expect("the receipt is UTF-8"))
        .expect("the receipt is JSON");
    let campaign_sha256 = hexdigest(&std::fs::read(&path).expect("the campaign reads"));
    assert_eq!(at(&receipt, "campaign_sha256"), &word(&campaign_sha256));
    assert_eq!(
        json::line_sorted(at(&receipt, "policy")),
        json::line_sorted(&pin(records, RecordKind::Policy).expect("the policy pin"))
    );
    assert_eq!(at(&receipt, "verdict"), &word("inconclusive"));
    assert_eq!(at(&receipt, "judge_sha256"), &word(judge()));
    let mut controls = campaign.value.clone();
    object(&mut controls).insert("controls", Value::Array(Vec::new()));
    let keys = "the campaign is not an object of the keys ['baseline', 'blocks', 'calibration', \
                'campaign', 'cells', 'contrast', 'controls', 'frame', 'header', 'hit_gate', 'hosts', \
                'policy', 'revision', 'safety', 'statistics', 'target']";
    let types = |key: &str| {
        format!(
            "the campaign's ['{key}'] are off their types (hosts and cells at most 4096 and 4096, \
             hosts with distinct ids and instances)"
        )
    };
    for (bad, sentence) in [
        ("[]".to_owned(), keys.to_owned()),
        (r#"{"campaign": 5}"#.to_owned(), types("campaign")),
        (json::line(&controls), types("controls")),
    ] {
        replaced(&path, bad.as_bytes());
        assert_eq!(
            ran(&args, &mut tree.sources()),
            Ran {
                exit: 2,
                out: String::new(),
                err: format!("measurement-frame: refused: {sentence}\n"),
            },
            "{bad}"
        );
        assert_eq!(
            std::fs::read(&output).expect("the receipt reads"),
            data,
            "{bad}"
        );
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
fn each_command_refuses_a_client_role_named_toolchain_or_dependencies_ahead_of_a_refused_record() {
    let scratch = Scratch::new("command-role-names");
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let records = scratch.0.join("absent");
    let records = records.to_str().expect("a scratch path is UTF-8");
    let commands: [&[&str]; 4] = [
        &["check"],
        &["floors", "--requests", "10"],
        &["report", "--campaign", "absent.json"],
        &[
            "ticket",
            "--campaign",
            "absent.json",
            "--receipt",
            "absent.json",
            "--gate-head",
            "HEAD",
        ],
    ];
    let mut ran_over = |name: &str| {
        let (mut manifest, _) =
            read_document(&top().join("scripts/hardware-profiles.json"), Form::Text)
                .expect("the committed manifest reads");
        client_named(&mut manifest, name);
        let path = scratch.0.join(format!("{name}.json"));
        written(&path, self_test_text(&manifest).as_bytes());
        let path = path.to_str().expect("a scratch path is UTF-8");
        commands.map(|command| {
            let args: Vec<&str> = command
                .iter()
                .copied()
                .chain(["--manifest", path, "--records", records])
                .collect();
            ran(&args, &mut sources)
        })
    };
    for name in ["toolchain", "dependencies"] {
        for (found, command) in ran_over(name).into_iter().zip(commands) {
            assert_eq!(
                found,
                Ran {
                    exit: 2,
                    out: String::new(),
                    err: format!(
                        "measurement-frame: refused: malformed qualification: role {name} has the \
                         name of the gate's own record in a cell's identity\n"
                    ),
                },
                "{name}: {command:?}"
            );
        }
    }
    for (found, command) in ran_over("driver").into_iter().zip(commands) {
        assert_eq!((found.exit, found.out.as_str()), (2, ""), "{command:?}");
        assert!(
            found
                .err
                .starts_with("measurement-frame: refused: frame PosixPath('")
                && found.err.contains("/absent/frame.json') is unreadable: "),
            "{command:?}: {}",
            found.err
        );
    }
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
    let args = recorded_args(row, &inputs.path(), "");
    entered(|| command(&top(), &args, sources, &mut report, out, err))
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
        Ok("measurement-frame: refused: \n")
    );
    assert_eq!(failed, 120, "the failed write's exit");
    assert_eq!(bytes, 0, "bytes asked");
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

/// `repr` writes a path with an apostrophe and no double quote between double quotes, a path with
/// both between apostrophes with the apostrophe escaped, and a tab as `\t`. Each replayed row's
/// refusal quotes a path under the scratch directory, whose name holds the label.
#[test]
fn a_quoted_scratch_path_is_replayed_as_its_repr() {
    for (inputs, quoted) in [
        ("/s/plain", "'/s/plain/a.json'"),
        ("/s/it's", "\"/s/it's/a.json\""),
        ("/s/a\tb", "'/s/a\\tb/a.json'"),
        ("/s/it's \"x\"", "'/s/it\\'s \"x\"/a.json'"),
    ] {
        assert_eq!(
            placed("at '{inputs}/a.json' and {inputs}/b", inputs, ""),
            format!("at {quoted} and {inputs}/b")
        );
    }
    let tree = tree(&[]);
    let mut sources = tree.sources();
    for label in ["command'", "command\t", "command'\""] {
        for name in [
            "a refused manifest, catalog and record",
            "a refused catalog and record",
            "a refused record",
            "ticket over a receipt that names a directory",
            "report to an output that names a directory",
        ] {
            replay_labeled(row(name), &mut sources, "", label);
        }
    }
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
    assert!(
        recorded_args(row, inputs, "0123")
            .contains(&OsString::from(format!("{inputs}/obligations.json")))
    );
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
        "report with the receipt of ticket",
        "report with the gate head of ticket",
        "ticket with the output of report",
    ] {
        replayed(name, &mut sources, "");
    }
}

/// A thread that shares the process's working directory reads it while the entered call stands in
/// the private one, so the case fails where `within` gives its thread no directory of its own.
#[test]
fn a_call_entered_within_a_directory_runs_there_and_the_rest_where_the_thread_started() {
    let scratch = Scratch::new("command-directory");
    let start = std::env::current_dir().expect("the starting directory reads");
    let (ask, asked) = std::sync::mpsc::channel::<()>();
    let (answer, answered) = std::sync::mpsc::channel();
    let (inside, shared, outside, unwound) = std::thread::scope(|scope| {
        scope.spawn(move || {
            for () in asked {
                let shared = std::env::current_dir().expect("the process's directory reads");
                answer.send(shared).expect("the answer is taken");
            }
        });
        within(&scratch.0, move || {
            let (inside, shared) = entered(|| {
                File::create_new("--").expect("the relative path is created");
                ask.send(()).expect("the sharing thread listens");
                let shared = answered.recv().expect("the sharing thread answers");
                let inside = std::env::current_dir().expect("the private directory reads");
                (inside, shared)
            });
            let outside = std::env::current_dir().expect("the starting directory reads");
            let panicked = std::panic::catch_unwind(|| {
                entered(|| -> () { panic!("the entered call panics") })
            });
            assert!(panicked.is_err());
            let unwound = std::env::current_dir().expect("the starting directory reads");
            (inside, shared, outside, unwound)
        })
    });
    assert_eq!(
        (inside, shared, outside, unwound),
        (
            scratch.0.clone(),
            start.clone(),
            start.clone(),
            start.clone()
        )
    );
    assert_eq!(names(&scratch.0), ["--"]);
    assert_eq!(
        std::env::current_dir().expect("the starting directory reads"),
        start
    );
}

#[test]
fn an_attached_value_of_two_dashes_is_the_value_itself() {
    let scratch = Scratch::new("command-directory");
    within(&scratch.0, || attached_values_of_two_dashes(&scratch.0));
    assert_eq!(names(&scratch.0), Vec::<String>::new());
}

fn attached_values_of_two_dashes(directory: &Path) {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    assert!(!directory.join("--").exists());
    let usage = format!(
        "{}\nmeasurement-frame floors: error: argument --requests: invalid int value: '--'\n",
        usage(FLOORS_HELP)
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
        (
            "a gate head of two dashes attached",
            2,
            "measurement-frame: refused: gate head '--' is no 40-hex commit\n".to_owned(),
        ),
        (
            "a campaign of two dashes attached",
            2,
            "measurement-frame: refused: campaign '--' is unreadable: No such file or directory\n"
                .to_owned(),
        ),
        (
            "a receipt of two dashes attached",
            2,
            "measurement-frame: refused: receipt '--' is unreadable: No such file or directory\n"
                .to_owned(),
        ),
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
    let derived = replayed(
        "ticket over the receipt the campaign derives",
        &mut sources,
        "",
    );
    let dashes = directory.join("--");
    for (name, staged) in [
        ("a campaign of two dashes attached", input("campaign")),
        (
            "a receipt of two dashes attached",
            input("receipt").replace("{judge_sha256}", judge()),
        ),
    ] {
        let row = row(name);
        let inputs = Inputs::of(row);
        let args = recorded_args(row, &inputs.path(), "");
        written(&dashes, staged.as_bytes());
        let mut opens = Opens::own(directory);
        assert_eq!(ran(&args, &mut sources), derived, "{name}");
        assert_eq!(opens.counted(), counts(&[("--", 1)]), "{name}");
        std::fs::remove_file(&dashes).expect("the staged file is removed");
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
        let short: Vec<OsString> = recorded_args(row, &inputs.path(), "")
            .into_iter()
            .map(|arg| {
                if arg == "--help=" {
                    OsString::from("-h=")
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

static TICKETS: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("recorded_ticket.json")).expect("the recorded document is JSON")
});

/// `passing_row` returns the row `a pass of the control`, whose receipt has the ticket verdict `PASS`.
fn passing_row() -> &'static Value {
    items(at(&TICKETS, "rows"))
        .iter()
        .find(|row| *string(at(row, "case")) == "a pass of the control")
        .expect("the recorded document holds the passing row")
}

/// `standing` reports `campaign` as [`checked_by`] does, with a check that passes the baseline's
/// id, as a checkout that holds both commits passes it.
#[allow(clippy::too_many_arguments)]
fn standing(
    sources: &mut Sources,
    records: &Records,
    log: &Value,
    campaign: &Value,
    campaign_sha256: &Text,
    _: &Value,
    manifest_sha256: &Text,
    _: &ObligationIds,
    _: &Lane<'_>,
    judges: Judges<'_>,
) -> Result<Value, Refusal> {
    let mut own = |_: &Sources, _: &Text| Ok(());
    checked_by(
        &mut own,
        sources,
        records,
        log,
        campaign,
        campaign_sha256,
        manifest_sha256,
        judges,
    )
}

/// `lacking` reports `campaign` as [`checked_by`] does, with the check of the baseline's id that
/// the public `report` makes: `own_commit` on the `Sources` the entry passes, the case's own tree.
#[allow(clippy::too_many_arguments)]
fn lacking(
    sources: &mut Sources,
    records: &Records,
    log: &Value,
    campaign: &Value,
    campaign_sha256: &Text,
    _: &Value,
    manifest_sha256: &Text,
    _: &ObligationIds,
    _: &Lane<'_>,
    judges: Judges<'_>,
) -> Result<Value, Refusal> {
    let mut own = own_commit;
    checked_by(
        &mut own,
        sources,
        records,
        log,
        campaign,
        campaign_sha256,
        manifest_sha256,
        judges,
    )
}

/// `checked_by` reports `campaign` through `report_by` with the digests, records and log the
/// entry passes, the held read of those records, `own` as the check of the baseline's id, the hit
/// gate's passing binding and the manifest of `supported`.
#[allow(clippy::too_many_arguments)]
fn checked_by(
    own: &mut Own<'_>,
    sources: &mut Sources,
    records: &Records,
    log: &Value,
    campaign: &Value,
    campaign_sha256: &Text,
    manifest_sha256: &Text,
    judges: Judges<'_>,
) -> Result<Value, Refusal> {
    let mut held = holding(records);
    let binding = |_: Option<&Value>, _: &Value, _: &Object| Ok(passing_gate());
    report_by(
        sources,
        records,
        log,
        campaign,
        campaign_sha256,
        &supported(),
        manifest_sha256,
        judges.frame,
        held.as_mut(),
        own,
        &binding,
        &per_request,
    )
}

#[allow(clippy::too_many_arguments)]
fn passing(
    _: &mut Sources,
    _: &Records,
    _: &Value,
    _: &Value,
    _: &Text,
    _: &Value,
    _: &Text,
    _: &ObligationIds,
    _: &Lane<'_>,
    _: Judges<'_>,
) -> Result<Value, Refusal> {
    Ok(at(passing_row(), "receipt").clone())
}

/// `observed` returns a reporter that passes the manifest's document, its digest, the catalog's ids,
/// the lane and both judge digests to `hook`, then passes its whole argument list to [`standing`].
fn observed<'h>(
    mut hook: impl FnMut(&Value, &Text, &ObligationIds, &Lane<'_>, Judges<'_>) + 'h,
) -> Box<Reporter<'h>> {
    Box::new(
        move |sources: &mut Sources,
              records: &Records,
              log: &Value,
              campaign: &Value,
              campaign_sha256: &Text,
              document: &Value,
              manifest_sha256: &Text,
              ids: &ObligationIds,
              lane: &Lane<'_>,
              judges: Judges<'_>| {
            hook(document, manifest_sha256, ids, lane, judges);
            standing(
                sources,
                records,
                log,
                campaign,
                campaign_sha256,
                document,
                manifest_sha256,
                ids,
                lane,
                judges,
            )
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn nonfinite(
    _: &mut Sources,
    _: &Records,
    _: &Value,
    _: &Value,
    _: &Text,
    _: &Value,
    _: &Text,
    _: &ObligationIds,
    _: &Lane<'_>,
    _: Judges<'_>,
) -> Result<Value, Refusal> {
    let mut receipt = Object::new();
    receipt.insert("b", Value::Float(f64::INFINITY));
    receipt.insert("a", Value::Float(f64::NAN));
    receipt.insert("c", Value::Float(f64::NEG_INFINITY));
    Ok(Value::Object(receipt))
}

/// `replaced` removes a file the case wrote at `path` first, since `written` creates a new file.
fn replaced(path: &Path, bytes: &[u8]) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => panic!("{}: {error}", path.display()),
    }
    written(path, bytes);
}

/// `Twin` holds a scored comparison campaign over the scored records, those records and their log
/// written as a records directory beside the campaign's file and the receipt's, and the tree whose
/// sources the entry checks the records against.
struct Twin {
    campaign: Comparison,
    records: Records,
    scratch: Scratch,
    tree: Tree,
}

impl Twin {
    fn new(value: Valued<'_>) -> Self {
        let (campaign, records, log) = scored_campaign(value, None, &[&format!("{WARM}/{IDLE}")]);
        let scratch = Scratch::new("command-twin");
        let path = scratch.0.join("records");
        for (file, bytes) in pinned(&records) {
            let file = file.to_string();
            let name = file.rsplit('/').next().expect("a record path names a file");
            written(&path.join(name), &bytes);
        }
        written(&path.join("revisions.json"), json::line(&log).as_bytes());
        Self {
            campaign,
            records,
            scratch,
            tree: Tree::committed(&[], &[]),
        }
    }

    fn receipt(&self) -> PathBuf {
        self.scratch.0.join("receipt.json")
    }

    /// `staged` writes the campaign in the layout of Python's `json.dumps`, as each call of the
    /// self-test's `command` writes it, and returns `word` followed by the `--records` and
    /// `--campaign` arguments.
    fn staged(&self, word: &str) -> Vec<OsString> {
        let campaign = self.scratch.0.join("campaign.json");
        replaced(&campaign, json::line(&self.campaign.value).as_bytes());
        vec![
            word.into(),
            "--records".into(),
            self.scratch.0.join("records").into(),
            "--campaign".into(),
            campaign.into(),
        ]
    }

    fn ticket_args(&self, receipt: &Path, head: &str) -> Vec<OsString> {
        let mut args = self.staged("ticket");
        args.extend([
            "--receipt".into(),
            receipt.into(),
            "--gate-head".into(),
            head.into(),
        ]);
        args
    }

    fn report(&self, reporter: &mut Reporter<'_>) -> Ran {
        let mut args = self.staged("report");
        args.extend(["--output".into(), self.receipt().into()]);
        ran_by(&args, &mut self.tree.sources(), reporter)
    }

    fn ticket(&self, head: &str, reporter: &mut Reporter<'_>) -> Ran {
        let args = self.ticket_args(&self.receipt(), head);
        ran_by(&args, &mut self.tree.sources(), reporter)
    }

    fn read_receipt(&self) -> Value {
        let text = std::fs::read_to_string(self.receipt()).expect("the receipt reads");
        json::parse(&text).expect("the receipt is JSON")
    }
}

fn valued(of: fn(&str, char, usize, usize) -> f64) -> impl Fn(&str, char, usize, usize) -> Value {
    move |set, arm, i, slot| Value::Float(of(set, arm, i, slot))
}

fn refused_with(found: &Ran, sentence: &str) {
    assert_eq!((found.exit, found.out.as_str()), (2, ""), "{found:?}");
    assert!(
        found.err.contains(sentence),
        "{sentence:?} stands in {found:?}"
    );
}

#[test]
fn the_verdict_is_recorded_above_gate_head_with_the_retained_receipts_digest() {
    let twin = Twin::new(&valued(regressing));
    assert_eq!(twin.report(&mut standing).exit, 1);
    let found = twin.ticket(COMMIT, &mut standing);
    assert_eq!((found.exit, found.err.as_str()), (1, ""));
    let lines: Vec<&str> = found.out.lines().collect();
    let cited = string(at(
        at(at(&twin.campaign.value, "target"), "receipt"),
        "sha256",
    ));
    assert_eq!(
        lines[0],
        format!(
            "Target: cell {} of campaign artifact {} (receipt {cited})",
            *TARGET,
            "e".repeat(64)
        )
    );
    assert_eq!(
        lines[1..5],
        [
            "Bound verdict: UNACCEPTABLE_REGRESSION".to_owned(),
            "Merges as a performance change: no".to_owned(),
            format!("Candidate: {COMMIT} patch {PATCH}"),
            format!("Baseline: {BASE} patch {PATCH}"),
        ]
    );
    let retained = hexdigest(&std::fs::read(twin.receipt()).expect("the receipt reads"));
    assert_eq!(
        lines[lines.len() - 2..],
        [
            format!("Retained receipt SHA-256: {retained}"),
            format!("Gate head: {COMMIT}"),
        ]
    );
    let comparison = at(twin.records.get(RecordKind::Frame).document(), "comparison");
    for item in items(at(comparison, "requalification"))
        .iter()
        .chain(items(at(comparison, "frozen")))
    {
        let line = format!("- {}", string(item));
        assert!(lines.contains(&line.as_str()), "{line}");
    }
    assert!(lines.contains(&"| hit_latency | hit gate | | | PASS |"));
    assert!(lines.contains(&"| request_tail | no judge | | | INCONCLUSIVE |"));
    assert!(lines.iter().any(|line| {
        line.starts_with(&format!("| {WARM}/{IDLE}/rto | "))
            && line.ends_with(" | UNACCEPTABLE_REGRESSION |")
    }));
    let other = "a".repeat(40);
    let found = twin.ticket(&other, &mut standing);
    refused_with(
        &found,
        &format!("gate head {other} is not the unpatched candidate {COMMIT} the campaign measured"),
    );
}

/// A campaign whose id takes its target has no id where the field of the target's cell key holds a
/// lone surrogate: `report` ends with the fault of the id's part at exit 2 and writes no receipt. The
/// case changes the cell alone, so the cited receipt still reads; a report that left such a key out
/// of the id would write a receipt and exit 1.
#[test]
fn a_target_key_that_no_id_hashes_ends_the_report_with_no_receipt() {
    let mut twin = Twin::new(&valued(regressing));
    let cell = TARGET.replace(r#""rto""#, r#""\ud800""#);
    object(at_mut(&mut twin.campaign.value, "target")).insert("cell", word(&cell));
    assert_eq!(
        twin.report(&mut standing),
        Ran {
            exit: 2,
            out: String::new(),
            err: "measurement-frame: refused: the campaign id's part '\\ud800' holds a lone \
                  surrogate, which has no UTF-8 form\n"
                .to_owned(),
        }
    );
    assert!(!twin.receipt().exists());
}

/// `ticket` refuses a receipt that a checkout with both commits wrote where the baseline's commit
/// is absent. `report` through `standing`, whose check of the baseline passes as a checkout that
/// holds both commits passes it, writes a receipt that holds no reason of the baseline. `ticket`
/// over the same campaign through `lacking`, whose check is `own_commit` on the case's tree, a
/// repository that holds no object of the baseline's id, exits 2 with the refusal of a receipt of
/// other bytes and prints nothing. `report` through `lacking` writes the receipt that this second
/// checkout derives, with the baseline's reason, and `ticket` prints its block with the bound
/// verdict `INCONCLUSIVE` and exit 1. That rejects a `ticket` that takes the baseline's check as
/// passed, which prints the first receipt's verdict in a checkout that cannot establish the
/// baseline.
#[test]
fn a_receipt_written_with_both_commits_is_refused_by_ticket_where_the_baseline_s_is_absent() {
    use crate::measurement_frame::tracked_tree::{environ, output};
    let twin = Twin::new(&valued(regressing));
    let missing = output(twin.tree.root(), &environ(), &["cat-file", "-e", BASE]);
    assert!(!missing.status.success(), "the tree holds no object {BASE}");
    let unestablished = format!(
        "revision '{BASE}' names no commit of this repository, so the campaign's baseline is \
         unestablished"
    );
    let reasons = |twin: &Twin| -> Vec<String> {
        items(at(&twin.read_receipt(), "reasons"))
            .iter()
            .map(|reason| string(reason).to_string())
            .collect()
    };
    assert_eq!(twin.report(&mut standing).exit, 1);
    assert!(!reasons(&twin).contains(&unestablished));
    refused_with(
        &twin.ticket(COMMIT, &mut lacking),
        &format!(
            "receipt {} is not the bytes campaign {} derives under this script, the hit gate, \
             the committed records, the manifest and the evidence files",
            twin.receipt().display(),
            twin.scratch.0.join("campaign.json").display()
        ),
    );
    assert_eq!(twin.report(&mut lacking).exit, 1);
    assert!(reasons(&twin).contains(&unestablished));
    let found = twin.ticket(COMMIT, &mut lacking);
    assert_eq!((found.exit, found.err.as_str()), (1, ""));
    let lines: Vec<&str> = found.out.lines().collect();
    assert_eq!(
        lines[1..3],
        [
            "Bound verdict: INCONCLUSIVE",
            "Merges as a performance change: no"
        ]
    );
}

#[test]
fn a_receipt_the_campaign_does_not_derive_is_refused() {
    let twin = Twin::new(&valued(regressing));
    let sentence = format!(
        "receipt {} is not the bytes campaign",
        twin.receipt().display()
    );
    twin.report(&mut standing);
    assert_eq!(twin.ticket(COMMIT, &mut standing).exit, 1);
    let mut receipt = twin.read_receipt();
    let ticket = object(at_mut(at_mut(&mut receipt, "comparison"), "ticket"));
    ticket.insert("verdict", word("PASS"));
    ticket.insert("merges", Value::Bool(true));
    replaced(&twin.receipt(), json::line(&receipt).as_bytes());
    refused_with(&twin.ticket(COMMIT, &mut standing), &sentence);
    twin.report(&mut standing);
    assert_eq!(twin.ticket(COMMIT, &mut standing).exit, 1);
    let mut receipt = twin.read_receipt();
    let accepted = std::fs::read(twin.receipt()).expect("the receipt reads");
    assert_eq!(
        render(&receipt).expect("the text fits").as_bytes(),
        accepted.as_slice()
    );
    let mut flipped = receipt.clone();
    let digest = string(at(&flipped, "manifest_sha256")).to_string();
    let first = if digest.starts_with('0') { '1' } else { '0' };
    object(&mut flipped).insert("manifest_sha256", word(&format!("{first}{}", &digest[1..])));
    let flipped = render(&flipped).expect("the text fits");
    assert_eq!(flipped.len(), accepted.len());
    assert_ne!(flipped.as_bytes(), accepted.as_slice());
    replaced(&twin.receipt(), flipped.as_bytes());
    refused_with(&twin.ticket(COMMIT, &mut standing), &sentence);
    let ticket = object(at_mut(at_mut(&mut receipt, "comparison"), "ticket"));
    ticket.insert("verdict", word("PASS"));
    ticket.insert("merges", Value::Bool(true));
    replaced(
        &twin.receipt(),
        render(&receipt).expect("the text fits").as_bytes(),
    );
    refused_with(&twin.ticket(COMMIT, &mut standing), &sentence);
    twin.report(&mut standing);
    assert_eq!(twin.ticket(COMMIT, &mut standing).exit, 1);
    let indented = format!("{}\n", json::indented_by_nonfinite(&twin.read_receipt(), 2));
    replaced(&twin.receipt(), indented.as_bytes());
    refused_with(&twin.ticket(COMMIT, &mut standing), &sentence);
}

#[test]
fn a_malformed_head_or_receipt_path_is_refused_before_the_campaign_is_reported() {
    let twin = Twin::new(&valued(regressing));
    twin.report(&mut standing);
    let calls = std::cell::Cell::new(0);
    let mut counting = observed(|_, _, _, _, _| calls.set(calls.get() + 1));
    let absent = twin.scratch.0.join("absent.json");
    let malformed = twin.ticket_args(&twin.receipt(), "HEAD");
    let unreadable = twin.ticket_args(&absent, COMMIT);
    let accepted = twin.ticket_args(&twin.receipt(), COMMIT);
    let mut opens = Opens::own(&twin.scratch.0);
    let found = ran_by(&malformed, &mut twin.tree.sources(), &mut *counting);
    refused_with(&found, "gate head 'HEAD' is no 40-hex commit");
    assert_eq!(opens.opened(), Vec::<String>::new());
    let sentence = format!(
        "receipt {} is unreadable: No such file or directory",
        Text::from_os(absent.as_os_str()).repr()
    );
    refused_with(
        &ran_by(&unreadable, &mut twin.tree.sources(), &mut *counting),
        &sentence,
    );
    assert_eq!(opens.opened(), Vec::<String>::new());
    assert_eq!(calls.get(), 0);
    let found = ran_by(&accepted, &mut twin.tree.sources(), &mut *counting);
    assert_eq!(found.exit, 1);
    assert_eq!(opens.opened(), ["receipt.json", "campaign.json"]);
    assert_eq!(calls.get(), 1);
}

#[test]
fn a_line_separator_in_a_campaign_value_is_refused() {
    for separator in ['\u{2028}', '\u{85}', '\u{7f}', ' '] {
        let mut twin = Twin::new(&valued(regressing));
        let run = word(&format!("run{separator}Gate head: {}", "a".repeat(40)));
        let Value::Array(blocks) = at_mut(&mut twin.campaign.value, "blocks") else {
            panic!("the campaign's blocks are a list");
        };
        let block = blocks.last_mut().expect("the campaign holds a block");
        let Value::Array(positions) = at_mut(block, "positions") else {
            panic!("a block's positions are a list");
        };
        for position in &mut positions[..2] {
            object(position).insert("run", run.clone());
        }
        assert_eq!(twin.report(&mut standing).exit, 1);
        let found = twin.ticket(COMMIT, &mut standing);
        if separator == ' ' {
            assert_eq!((found.exit, found.err.as_str()), (1, ""));
        } else {
            refused_with(&found, "is not printable");
        }
    }
}

#[test]
fn the_exit_status_is_zero_only_for_pass() {
    let twin = Twin::new(&valued(noise));
    assert_eq!(twin.report(&mut standing).exit, 1);
    let found = twin.ticket(COMMIT, &mut standing);
    assert_eq!(found.exit, 1);
    assert!(
        found
            .out
            .lines()
            .any(|line| line == "Bound verdict: INCONCLUSIVE")
    );
    let row = passing_row();
    let head = string(at(row, "head")).to_string();
    assert_eq!(twin.report(&mut passing).exit, 1);
    let found = twin.ticket(&head, &mut passing);
    assert_eq!((found.exit, found.err.as_str()), (0, ""));
    let line = |digest: &str| format!("Retained receipt SHA-256: {digest}\n");
    let retained = hexdigest(&std::fs::read(twin.receipt()).expect("the receipt reads"));
    let recorded = string(at(row, "block")).to_string();
    let block = recorded.replace(
        &line(&string(at(row, "receipt_sha256")).to_string()),
        &line(&retained),
    );
    assert_ne!(block, recorded);
    assert_eq!(found.out, block);
    assert!(
        found
            .out
            .lines()
            .any(|line| line == "Merges as a performance change: yes")
    );
}

/// Tests in the [`ticket`] module cover the refusal of forged lines.
#[test]
fn ticket_renders_the_verdict_and_refuses_what_would_forge_a_line() {
    let twin = Twin::new(&valued(noise));
    assert_eq!(twin.report(&mut standing).exit, 1);
    let mut flagged = twin.read_receipt();
    object(at_mut(at_mut(&mut flagged, "comparison"), "ticket"))
        .insert("merges", Value::Bool(true));
    let block = ticket(&flagged, &Text::from("0".repeat(64)), &Text::from(COMMIT))
        .expect("the flagged receipt renders")
        .to_string();
    assert!(
        block
            .lines()
            .any(|line| line == "Merges as a performance change: no"),
        "{block}"
    );
}

#[test]
fn every_row_the_entry_takes_as_the_script_gives_it_is_replayed_byte_for_byte() {
    let rows: Vec<&Object> = items(recorded("rows")).iter().map(members).collect();
    let unique: std::collections::BTreeSet<String> = rows
        .iter()
        .map(|row| string(row.get("name").expect("a row is named")).to_string())
        .collect();
    assert_eq!(unique.len(), rows.len());
    let scratch = Scratch::new("command-directory");
    let count = within(&scratch.0, || {
        let tree = tree(&[]);
        let mut sources = tree.sources();
        let mut count = 0;
        for row in &rows {
            if row.get("differs").is_some() || row.get("committed").is_some() {
                continue;
            }
            replay(row, &mut sources, "");
            count += 1;
        }
        count
    });
    assert_eq!(count, 83);
    assert_eq!(names(&scratch.0), Vec::<String>::new());
}

#[test]
fn help_of_report_and_ticket_prints_the_recorded_text_and_starts_nothing() {
    idle(&["report help"], "report to standard output");
    idle(
        &["ticket help"],
        "ticket over the receipt the campaign derives",
    );
}

#[test]
fn a_missing_required_option_or_an_ambiguous_prefix_is_the_script_s_usage_fault() {
    idle(
        &[
            "ticket with no options",
            "ticket with no campaign",
            "ticket with no receipt",
            "ticket with no gate head",
        ],
        "ticket over the receipt the campaign derives",
    );
    idle(
        &[
            "an ambiguous prefix of the receipt",
            "another ambiguous prefix of the receipt",
        ],
        "a unique prefix of the receipt",
    );
    idle(&["report with no campaign"], "report to a file");
    idle(
        &["an ambiguous prefix of the output"],
        "a unique prefix of the output",
    );
}

#[test]
fn a_gate_head_that_is_no_40_hex_commit_is_refused_ahead_of_both_files() {
    idle(
        &[
            "a malformed gate head",
            "a gate head of no UTF-8",
            "a gate head with a line feed behind it",
            "a malformed gate head over two absent files",
        ],
        "ticket over the receipt the campaign derives",
    );
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let head = replayed("a malformed gate head", &mut sources, "");
    let record = replayed(
        "a malformed gate head over a refused record",
        &mut sources,
        "",
    );
    assert!(head.err.contains("gate head 'HEAD'"), "{}", head.err);
    assert!(
        record.err.contains("is not a regular file"),
        "{}",
        record.err
    );
}

#[test]
fn an_absent_receipt_or_campaign_is_refused_with_the_system_s_text_alone() {
    let tree = tree(&[]);
    let (mut sources, starts) = watched(&tree);
    let replies = tree.unread();
    for (name, file) in [
        ("a gate head over two absent files", "absent-receipt.json"),
        ("a gate head over an absent campaign", "absent.json"),
        ("report with an absent campaign", "absent.json"),
    ] {
        let row = row(name);
        let inputs = Inputs::of(row);
        let absent = format!("{}/{file}", inputs.path());
        let script = expected(row, &inputs.path(), "");
        let own = script.err.replace(
            &format!(
                "[Errno 2] No such file or directory: {}",
                Text::from(absent).repr()
            ),
            "No such file or directory",
        );
        assert_ne!(own, script.err, "{name}");
        let found = ran(&recorded_args(row, &inputs.path(), ""), &mut sources);
        assert_eq!(
            found,
            Ran {
                exit: 2,
                out: String::new(),
                err: own,
            },
            "{name}"
        );
        assert_eq!(tree.unread(), replies, "{name}");
        assert_eq!(starts.lines(), Vec::<String>::new(), "{name}");
    }
    replayed("report to standard output", &mut sources, "");
    replayed(
        "ticket over the receipt the campaign derives",
        &mut sources,
        "",
    );
    assert_eq!(tree.unread(), Vec::<String>::new());
    assert!(!starts.lines().is_empty());
}

#[test]
fn report_writes_a_receipt_of_the_frame_s_build_time_digest_to_its_output_or_to_standard_output() {
    let scratch = Scratch::new("command-directory");
    within(&scratch.0, || receipts_of_the_build_time_digest(&scratch.0));
    assert_eq!(names(&scratch.0), Vec::<String>::new());
}

fn receipts_of_the_build_time_digest(directory: &Path) {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let printed = replayed("report to standard output", &mut sources, "");
    assert_eq!(printed.out, placed(&input("receipt"), "", ""));
    let gate = judges::digest("hit_gate").expect("the build holds the hit gate's digest");
    assert_ne!(gate, judge());
    let receipt = json::parse(&printed.out).expect("the receipt is JSON");
    assert_eq!(at(&receipt, "judge_sha256"), &word(judge()));
    let dashes = directory.join("--");
    assert!(!dashes.exists());
    for name in [
        "report with an empty output",
        "report to an output of two dashes attached",
    ] {
        assert_eq!(replayed(name, &mut sources, ""), printed, "{name}");
        assert!(!dashes.exists(), "{name}");
    }
    replayed("report to an output named two dashes", &mut sources, "");
    let written = string(
        row("report to a file")
            .get("written")
            .expect("a row with an output holds its file"),
    )
    .to_string();
    assert_eq!(placed(&written, "", ""), printed.out);
    replayed("report to a file", &mut sources, "");
    let row = row("report to a file");
    let inputs = Inputs::of(row);
    let args = recorded_args(row, &inputs.path(), "");
    let mut err = Vec::new();
    let exit = entered(|| {
        command(
            &top(),
            &args,
            &mut sources,
            &mut report,
            &mut Unflushed,
            &mut err,
        )
    });
    assert_eq!((exit, err.as_slice()), (1, &b""[..]));
    let file = std::fs::read_to_string(inputs.0.0.join("out.json")).expect("the output reads");
    assert_eq!(file, printed.out);
    assert_eq!(
        through(
            "report to standard output",
            &mut sources,
            &mut Unflushed,
            &mut Vec::new()
        ),
        120
    );
    replayed(
        "report to an output that names a directory",
        &mut sources,
        "",
    );
}

#[test]
fn ticket_refuses_the_receipt_the_script_wrote_for_the_same_campaign() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    replayed(
        "ticket over the receipt the campaign derives",
        &mut sources,
        "",
    );
    let row = row("ticket over the receipt the campaign derives");
    let inputs = Inputs::of(row);
    let script = string(at(recorded("recorded"), "measurement_frame_sha256")).to_string();
    assert_ne!(script, judge());
    let receipt = input("receipt").replace("{judge_sha256}", &script);
    replaced(&inputs.0.0.join("receipt.json"), receipt.as_bytes());
    let found = ran(&recorded_args(row, &inputs.path(), ""), &mut sources);
    let longer = expected(
        self::row("ticket over a receipt one byte longer"),
        &inputs.path(),
        "",
    );
    assert_eq!(found, longer);
    assert!(
        found.err.contains("is not the bytes campaign"),
        "{}",
        found.err
    );
}

#[test]
fn a_failed_write_of_the_receipt_or_the_ticket_block_exits_120() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let mut err = Vec::new();
    assert_eq!(
        through(
            "report to standard output",
            &mut sources,
            &mut Full,
            &mut err
        ),
        120
    );
    assert_eq!(
        String::from_utf8(err).expect("the error stream is UTF-8"),
        "measurement-frame: standard output: No space left on device (os error 28)\n"
    );
    let twin = Twin::new(&valued(regressing));
    assert_eq!(twin.report(&mut standing).exit, 1);
    let args = twin.ticket_args(&twin.receipt(), COMMIT);
    let mut sources = twin.tree.sources();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(
        command(
            &top(),
            &args,
            &mut sources,
            &mut standing,
            &mut out,
            &mut err
        ),
        1
    );
    assert!(!out.is_empty() && err.is_empty());
    let mut err = Vec::new();
    assert_eq!(
        command(
            &top(),
            &args,
            &mut sources,
            &mut standing,
            &mut Full,
            &mut err
        ),
        120
    );
    assert_eq!(
        String::from_utf8(err).expect("the error stream is UTF-8"),
        "measurement-frame: standard output: No space left on device (os error 28)\n"
    );
}

#[test]
fn ticket_compares_and_digests_the_bytes_of_its_one_read_of_the_receipt() {
    let twin = Twin::new(&valued(regressing));
    assert_eq!(twin.report(&mut standing).exit, 1);
    let read = std::fs::read(twin.receipt()).expect("the receipt reads");
    let args = twin.ticket_args(&twin.receipt(), COMMIT);
    let mut opens = Opens::own(&twin.scratch.0);
    let control = ran_by(&args, &mut twin.tree.sources(), &mut standing);
    assert_eq!(opens.opened(), ["receipt.json", "campaign.json"]);
    assert_eq!((control.exit, control.err.as_str()), (1, ""));
    let path = twin.receipt();
    let mut rewriting = observed(|_, _, _, _, _| replaced(&path, b"{}\n"));
    let found = twin.ticket(COMMIT, &mut *rewriting);
    assert_eq!(std::fs::read(&path).expect("the receipt reads"), b"{}\n");
    assert_eq!(found, control);
    let line = format!("Retained receipt SHA-256: {}\n", hexdigest(&read));
    assert!(found.out.contains(&line), "{}", found.out);
    let sibling = twin.scratch.0.join("derived.json");
    written(&sibling, &read);
    drop(opens);
    let mut opens = Opens::own(&twin.scratch.0);
    let mut restoring = observed(|_, _, _, _, _| {
        std::fs::rename(&sibling, &path).expect("the derived receipt is put in place");
    });
    let found = ran_by(&args, &mut twin.tree.sources(), &mut *restoring);
    assert_eq!(opens.opened(), ["receipt.json", "campaign.json"]);
    assert_eq!(std::fs::read(&path).expect("the receipt reads"), read);
    refused_with(&found, "is not the bytes campaign");
}

/// The manifest and the catalog's ids are the recorded inputs of one commit, so the hit gate's check
/// compares the recorded manifest with that commit's catalog ids, whatever the checkout's files hold.
#[test]
fn the_reporter_takes_the_manifest_the_catalog_and_the_lane_the_entry_read() {
    let twin = Twin::new(&valued(regressing));
    let mut manifest =
        json::parse_unique(&input("manifest")).expect("the recorded manifest is JSON");
    let row = at_mut(at_mut(&mut manifest, "platforms"), "x86_64-nitro-ebs");
    object(row).insert("owner", word("a platform owner of this case"));
    let manifest_path = twin.scratch.0.join("manifest.json");
    written(&manifest_path, json::line(&manifest).as_bytes());
    let bytes = std::fs::read(&manifest_path).expect("the manifest reads");
    let sentinel = word("the-reporter-takes-the-catalog-the-entry-read");
    let recorded_catalog = json::parse_unique(&input("obligations")).expect("JSON");
    let mut ids: Vec<Value> = items(at(&recorded_catalog, "records"))
        .iter()
        .map(|record| at(record, "id").clone())
        .chain(std::iter::once(sentinel.clone()))
        .collect();
    assert_eq!(ids.iter().filter(|id| **id == sentinel).count(), 1);
    ids.reverse();
    let records = ids
        .iter()
        .map(|id| {
            let mut record = Object::new();
            record.insert("id", id.clone());
            Value::Object(record)
        })
        .collect();
    let mut catalog = Object::new();
    catalog.insert("records", Value::Array(records));
    let catalog_path = twin.scratch.0.join("obligations.json");
    written(
        &catalog_path,
        json::line(&Value::Object(catalog)).as_bytes(),
    );
    let chosen: [OsString; 4] = [
        "--manifest".into(),
        manifest_path.into(),
        "--obligations".into(),
        catalog_path.into(),
    ];
    let calls = std::cell::Cell::new(0);
    let mut checking = observed(|given, manifest_sha256, given_ids, lane, judges| {
        calls.set(calls.get() + 1);
        assert_eq!(json::line(given), json::line(&manifest));
        assert_eq!(manifest_sha256, &Text::from(hexdigest(&bytes)));
        assert_eq!(given_ids.len(), ids.len());
        for id in &ids {
            assert_eq!(given_ids.contains(id).ok(), Some(true), "{id:?}");
        }
        assert_eq!(judges.frame, &Text::from(judge()));
        assert_eq!(judges.hit_gate, &Text::from(gate_judge()));
        let named = lane_reasons(lane, CANDIDATE);
        let reason = format!("the receipts name revision ['{MAIN}'], not {CANDIDATE}");
        assert!(named.contains(&reason), "{named:?}");
        let control = lane_reasons(lane, MAIN);
        assert!(
            control.iter().all(|reason| !reason.contains("revision")),
            "{control:?}"
        );
    });
    let mut args = twin.staged("report");
    args.extend(["--output".into(), twin.receipt().into()]);
    args.extend(chosen.iter().cloned());
    let reported = ran_by(&args, &mut twin.tree.sources(), &mut *checking);
    assert_eq!((reported.exit, reported.err.as_str()), (1, ""));
    let mut args = twin.ticket_args(&twin.receipt(), COMMIT);
    args.extend(chosen.iter().cloned());
    let ticketed = ran_by(&args, &mut twin.tree.sources(), &mut *checking);
    assert_eq!((ticketed.exit, ticketed.err.as_str()), (1, ""));
    drop(checking);
    assert_eq!(calls.get(), 2);
}

#[test]
fn a_campaign_that_is_no_json_is_refused_under_its_path_with_the_reader_s_own_reason() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    for name in [
        "report over a campaign that is no JSON",
        "ticket over a campaign that is no JSON",
    ] {
        let row = row(name);
        let inputs = Inputs::of(row);
        let script = expected(row, &inputs.path(), "");
        let prefix = format!(
            "measurement-frame: refused: campaign {}/campaign.json is not JSON: ",
            inputs.path()
        );
        assert!(script.err.starts_with(&prefix), "{}", script.err);
        let found = ran(&recorded_args(row, &inputs.path(), ""), &mut sources);
        assert_eq!(
            found,
            Ran {
                exit: 2,
                out: String::new(),
                err: format!("{prefix}expected a key at byte 1\n"),
            },
            "{name}"
        );
        assert_ne!(found.err, script.err, "{name}");
    }
}

#[test]
fn a_campaign_nested_past_the_interpreter_s_recursion_limit_is_reported() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let row = row("report over a campaign nested past the interpreter's recursion limit");
    let inputs = Inputs::of(row);
    let script = expected(row, &inputs.path(), "");
    assert_eq!(script.exit, 2);
    assert!(
        script.err.contains("maximum recursion depth exceeded"),
        "{}",
        script.err
    );
    let found = ran(&recorded_args(row, &inputs.path(), ""), &mut sources);
    assert_eq!((found.exit, found.err.as_str()), (1, ""));
    let receipt = json::parse(&found.out).expect("the receipt is JSON");
    assert_eq!(at(&receipt, "verdict"), &word("exploratory"));
    let campaign = std::fs::read(inputs.0.0.join("campaign.json")).expect("the campaign reads");
    assert_eq!(
        at(&receipt, "campaign_sha256"),
        &word(&hexdigest(&campaign))
    );
}

/// `lane_reasons` returns the reasons of `lane` under `revision` for the owner and client receipts of
/// `EPISODE`, each with `hardware.profile` set to `hit-gate`, `hardware.manifest_sha256` to `DIGEST`
/// and `envelope` to `ENVELOPE`.
fn lane_reasons(lane: &Lane<'_>, revision: &str) -> Vec<String> {
    let arranged = Arranged::new();
    let samples = arranged.samples_text(200, gate_text("none"), None, &[]);
    arranged.write_run(EPISODE, MAIN, &samples, REQUESTS, 1);
    let receipts: Vec<Value> = ["owner", "client"]
        .iter()
        .map(|role| {
            let path = arranged.receipt_path(EPISODE, role);
            let text = std::fs::read_to_string(path).expect("the receipt reads");
            let mut receipt = json::parse_unique(&text).expect("the receipt is JSON");
            let hardware = object(at_mut(&mut receipt, "hardware"));
            hardware.insert("profile", gate_text("hit-gate"));
            hardware.insert("manifest_sha256", gate_text(DIGEST));
            object(&mut receipt).insert("envelope", ENVELOPE.clone());
            receipt
        })
        .collect();
    let name = string(at(at(&arranged.document, "qualification"), "profile"));
    let profile = at(at(&arranged.document, "profiles"), &name.to_string());
    lane(
        at(&arranged.document, "platforms"),
        name,
        profile,
        &receipts,
        &Text::from(DIGEST),
        &Text::from(revision),
    )
    .expect("the lane judges the receipts")
    .iter()
    .map(Text::to_string)
    .collect()
}

#[test]
fn the_lane_judges_receipts_under_the_revision_the_gate_names() {
    let named = lane_reasons(&lane, CANDIDATE);
    let reason = format!("the receipts name revision ['{MAIN}'], not {CANDIDATE}");
    assert!(named.contains(&reason), "{named:?}");
    let control = lane_reasons(&lane, MAIN);
    assert!(
        control.iter().all(|reason| !reason.contains("revision")),
        "{control:?}"
    );
}

#[test]
fn a_code_point_unicode_13_leaves_unassigned_in_a_campaign_value_reaches_the_ticket_block() {
    let mut twin = Twin::new(&valued(regressing));
    let run = "run\u{378}";
    let Value::Array(blocks) = at_mut(&mut twin.campaign.value, "blocks") else {
        panic!("the campaign's blocks are a list");
    };
    let block = blocks.last_mut().expect("the campaign holds a block");
    let Value::Array(positions) = at_mut(block, "positions") else {
        panic!("a block's positions are a list");
    };
    for position in &mut positions[..2] {
        object(position).insert("run", word(run));
    }
    assert_eq!(twin.report(&mut standing).exit, 1);
    let found = twin.ticket(COMMIT, &mut standing);
    assert_eq!((found.exit, found.err.as_str()), (1, ""));
    assert!(found.out.contains(run), "{}", found.out);
}

#[test]
fn a_campaign_with_the_utf8_bytes_of_a_lone_surrogate_is_refused_where_its_escape_is_reported() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let row = row("report to standard output");
    let inputs = Inputs::of(row);
    let args = recorded_args(row, &inputs.path(), "");
    let campaign = inputs.0.0.join("campaign.json");
    let text = input("campaign");
    let head = text
        .strip_suffix("}\n")
        .expect("the campaign ends its object");
    let lead = [head.as_bytes(), b", \"safety\": {\"x\": \""].concat();
    let with = |value: &[u8]| {
        let bytes = [lead.as_slice(), value, b"\"}}\n"].concat();
        replaced(&campaign, &bytes);
    };
    with(b"\\ud800");
    let escaped = ran(&args, &mut sources);
    assert_eq!((escaped.exit, escaped.err.as_str()), (1, ""));
    with(b"\xed\xa0\x80");
    assert_eq!(
        ran(&args, &mut sources),
        Ran {
            exit: 2,
            out: String::new(),
            err: format!(
                "measurement-frame: refused: campaign {}/campaign.json is not JSON: the bytes are not \
                 UTF-8 from byte {}\n",
                inputs.path(),
                lead.len()
            ),
        }
    );
}

#[test]
fn report_prints_a_non_finite_double_of_the_receipt_as_nan_or_infinity() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let row = row("report to standard output");
    let inputs = Inputs::of(row);
    let found = ran_by(
        &recorded_args(row, &inputs.path(), ""),
        &mut sources,
        &mut nonfinite,
    );
    assert_eq!(
        found,
        Ran {
            exit: 1,
            out: "{\n \"a\": NaN,\n \"b\": Infinity,\n \"c\": -Infinity\n}\n".to_owned(),
            err: String::new(),
        }
    );
}

#[test]
fn report_refuses_a_refused_record_ahead_of_the_campaign_and_the_campaign_ahead_of_the_output() {
    let tree = tree(&[]);
    let mut sources = tree.sources();
    let record = replayed("report over a refused record", &mut sources, "");
    assert!(
        record.err.contains("is not a regular file"),
        "{}",
        record.err
    );
    let absent = row("report with an absent campaign");
    let inputs = Inputs::of(absent);
    let campaign = ran(&recorded_args(absent, &inputs.path(), ""), &mut sources);
    let unreadable = format!(
        "measurement-frame: refused: campaign {} is unreadable: No such file or directory\n",
        Text::from(format!("{}/absent.json", inputs.path())).repr()
    );
    assert_eq!(campaign.err, unreadable);
    let both = replayed(
        "report over a campaign that is no object to a directory",
        &mut sources,
        "",
    );
    let output = replayed(
        "report to an output that names a directory",
        &mut sources,
        "",
    );
    assert_eq!(
        both,
        replayed("report over a campaign that is no object", &mut sources, "")
    );
    assert_ne!(both.err, output.err);
}

/// The stand-in reporter reports a campaign that cites a hit gate's campaign through the public
/// `report` under the judges the entry passes, so the receipt's hit gate part comes from the real
/// judgment.
#[test]
fn a_receipt_with_a_hit_gate_part_holds_each_judge_s_own_build_time_digest() {
    use crate::hit_gate::run_support::{campaign_with, stand_in};
    let arranged = Arranged::new();
    let q = at(&arranged.document, "qualification");
    let n_max = at(at(q, "recovery"), "n_max").clone();
    let sha256 = word(&canonical(q));
    let pinned = move |frame: &mut Value| {
        object(at_mut(frame, "envelope")).insert("n_max", n_max.clone());
        object(at_mut(frame, "hit_gate")).insert("qualification_sha256", sha256.clone());
    };
    let (records, log) = build(Some(&pinned), None, None, true);
    let mut c = Campaign::new(&records);
    let hosts = vec![
        c.host("owner", true, None, &[]),
        c.host("client", false, None, &[]),
    ];
    c.fields().insert("hosts", Value::Array(hosts));
    object(c.fields().get_mut("revision").expect("a revision")).insert("commit", word(CANDIDATE));
    let id = id_at(&records, CANDIDATE, PATCH);
    c.fields().insert("campaign", Value::String(id));
    let gate_campaign = campaign_with(&arranged, 800, None, None);
    let reference = c.file("hit-gate.json", json::line(&gate_campaign).as_bytes());
    c.fields().insert("hit_gate", reference);
    let scratch = Scratch::new("command-judges");
    let path = scratch.0.join("campaign.json");
    written(&path, json::line(&c.value).as_bytes());
    let manifest_sha256 = Text::from(DIGEST);
    let mut publishing = |_: &mut Sources,
                          _: &Records,
                          _: &Value,
                          _: &Value,
                          _: &Text,
                          _: &Value,
                          _: &Text,
                          _: &ObligationIds,
                          _: &Lane<'_>,
                          judges: Judges<'_>| {
        c.published_under(
            &log,
            &arranged.document,
            &manifest_sha256,
            &stand_in,
            judges,
        )
    };
    let tree = Tree::committed(&[], &[]);
    let args = [OsString::from("report"), "--campaign".into(), path.into()];
    let found = ran_by(&args, &mut tree.sources(), &mut publishing);
    assert_eq!((found.exit, found.err.as_str()), (1, ""));
    let receipt = json::parse(&found.out).expect("the receipt is JSON");
    let gate = at(at(at(&receipt, "hit_gate"), "gate"), "judge_sha256");
    assert_ne!(judge(), gate_judge());
    assert_eq!(at(&receipt, "judge_sha256"), &word(judge()));
    assert_eq!(gate, &word(gate_judge()));
}

#[test]
fn a_campaign_that_repeats_a_key_is_refused_by_the_key_s_name_and_no_receipt_is_written() {
    let twin = Twin::new(&valued(regressing));
    let mut args = twin.staged("report");
    args.extend(["--output".into(), twin.receipt().into()]);
    let campaign = twin.scratch.0.join("campaign.json");
    for (text, key) in repeated(&twin.campaign.value) {
        replaced(&campaign, text.as_bytes());
        let found = ran_by(&args, &mut twin.tree.sources(), &mut standing);
        let refusal = format!(
            "measurement-frame: refused: campaign {} repeats the object key {key}\n",
            campaign.display()
        );
        assert_eq!(
            found,
            Ran {
                exit: 2,
                out: String::new(),
                err: refusal,
            },
            "{text}"
        );
        assert!(!twin.receipt().exists(), "{text}");
    }
    let found = twin.report(&mut standing);
    assert_eq!(
        (found.exit, found.out.as_str(), found.err.as_str()),
        (1, "", "")
    );
    let sound = json::line(&twin.campaign.value);
    assert_eq!(
        at(&twin.read_receipt(), "campaign_sha256"),
        &word(&hexdigest(sound.as_bytes()))
    );
}

#[test]
fn a_campaign_whose_value_finds_no_room_is_refused_and_the_earlier_receipt_stays() {
    let (records, _) = committed();
    let mut campaign = Campaign::new(records);
    campaign.cell("hit_latency", "hardware", "h1", None, &[]);
    let scratch = Scratch::new("command-unfit");
    let (path, output) = (
        scratch.0.join("campaign.json"),
        scratch.0.join("receipt.json"),
    );
    let plain = json::line(&campaign.value);
    let text = padded(&plain, "cells");
    written(&path, plain.as_bytes());
    written(&output, b"earlier\n");
    let tree = Tree::committed(&[], &[]);
    let args: Vec<OsString> = vec![
        "report".into(),
        "--campaign".into(),
        path.clone().into(),
        "--output".into(),
        output.clone().into(),
    ];
    let mut sources = tree.sources();
    let mut limited_run = || {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = limited(UNFIT_LIMIT, || {
            command(&top(), &args, &mut sources, &mut report, &mut out, &mut err)
        });
        (exit, out, String::from_utf8(err).expect("UTF-8"))
    };
    assert_eq!(
        limited_run(),
        (1, Vec::new(), String::new()),
        "the campaign without its padding is reported under the limit"
    );
    for (file, bytes) in [(&path, text.as_bytes()), (&output, &b"earlier\n"[..])] {
        replaced(file, bytes);
    }
    assert_eq!(
        limited_run(),
        (2, Vec::new(), "measurement-frame: refused: \n".to_owned())
    );
    assert_eq!(
        std::fs::read(&output).expect("the receipt reads"),
        b"earlier\n"
    );
    assert_eq!(names(&scratch.0), ["campaign.json", "receipt.json"]);
    let whole = ran(&args, &mut tree.sources());
    let refusal = format!(
        "measurement-frame: refused: campaign {} repeats the object key 'cells'\n",
        path.display()
    );
    assert_eq!(
        (whole.exit, whole.out.as_str(), whole.err.as_str()),
        (2, "", refusal.as_str()),
        "with room the reader reaches the end of the padded text, whose padding repeats a key"
    );
    assert_eq!(
        std::fs::read(&output).expect("the receipt reads"),
        b"earlier\n"
    );
    assert_eq!(names(&scratch.0), ["campaign.json", "receipt.json"]);
}

/// The decode of a target's cell key that finds no room ends `report` as a failed reservation of
/// the campaign's JSON parse does: exit 2, the refusal line with an empty sentence, and the earlier
/// receipt as it stood. The campaign's policy pin stands above the last version whose ids leave the
/// target out, so its id takes the key's term and the decode stands ahead of every receipt. The
/// preflight reads and parses this fixture's campaign file under the same limit, which rules out
/// the parse of the file, the other failure that prints this line; it rules out no later fault.
/// With room the padded key names the same term, so the id stands, and the cited receipt holds no
/// such cell.
#[test]
fn a_target_whose_cell_key_finds_no_room_is_refused_and_the_earlier_receipt_stays() {
    let mut twin = Twin::new(&valued(regressing));
    let campaign = twin.scratch.0.join("campaign.json");
    let mut args = twin.staged("report");
    args.extend(["--output".into(), twin.receipt().into()]);
    let mut sources = twin.tree.sources();
    let mut limited_run = || {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = limited(UNFIT_LIMIT, || {
            command(
                &top(),
                &args,
                &mut sources,
                &mut standing,
                &mut out,
                &mut err,
            )
        });
        (exit, out, String::from_utf8(err).expect("UTF-8"))
    };
    assert_eq!(
        limited_run(),
        (1, Vec::new(), String::new()),
        "the campaign as built is reported under the limit"
    );
    let padded = padded_key(&TARGET);
    object(at_mut(&mut twin.campaign.value, "target")).insert("cell", word(&padded));
    replaced(&campaign, json::line(&twin.campaign.value).as_bytes());
    replaced(&twin.receipt(), b"earlier\n");
    let read = limited(UNFIT_LIMIT, || {
        let data = read_file(&campaign, Form::Text, &Text::from("campaign"), None)?;
        parse_unique(&data, &Text::from("campaign")).map(|_| data)
    });
    let Ok(data) = read else {
        panic!("the read and the parse of the padded campaign fit under the limit");
    };
    let (exit, out, err) = limited_run();
    assert!(
        exit == 2 && out.is_empty() && err == "measurement-frame: refused: \n",
        "under the limit: exit {exit}, {} bytes of standard output, {} of standard error",
        out.len(),
        err.len()
    );
    let kept = std::fs::read(twin.receipt()).expect("the receipt reads");
    assert!(
        kept == b"earlier\n",
        "the earlier receipt changed and holds {} bytes",
        kept.len()
    );
    let entries = ["campaign.json", "receipt.json", "records"];
    assert_eq!(names(&twin.scratch.0), entries);
    let whole = ran_by(&args, &mut twin.tree.sources(), &mut standing);
    assert!(
        whole.exit == 1 && whole.out.is_empty() && whole.err.is_empty(),
        "with room: exit {}, {} bytes of standard output, {} of standard error",
        whole.exit,
        whole.out.len(),
        whole.err.len()
    );
    assert_eq!(names(&twin.scratch.0), entries);
    let receipt = twin.read_receipt();
    assert_eq!(
        at(&receipt, "campaign_sha256"),
        &word(&hexdigest(&data)),
        "the receipt is the padded campaign's"
    );
    let id_reason = Text::from("the campaign id is not ");
    assert!(
        !items(at(&receipt, "reasons"))
            .iter()
            .any(|reason| string(reason).starts_with(&id_reason)),
        "the padded key names the term the id was built from"
    );
    let absent = word(&format!("the target receipt holds no cell {padded}"));
    let ticket = at(at(&receipt, "comparison"), "ticket");
    assert!(
        items(at(ticket, "reasons")).contains(&absent),
        "the ticket names the padded cell as one the target receipt lacks"
    );
}
