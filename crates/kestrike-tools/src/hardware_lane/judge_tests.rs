//! The cases hold [`judge`] and [`judge_launch`] to the rows of `judge_recorded.json`, which the
//! lane script gave over the receipts of its own runs. The document's first member names the commit,
//! the interpreter's release, the machine, the recording command, the blob ID of each file the recorder
//! lays in its scratch tree and the recorder's program text. Each case writes the row's manifest and
//! receipts into a scratch directory and uses the registry answer the document records for that
//! manifest.
//!
//! [`judge`] credits a receipt only beside the files of its run, which the script never read. Each
//! writer of a receipt here therefore plants them with [`planted`]: the two transcripts of each
//! recorded case beside the receipt, and the exit event the case records under `end` and the role's
//! `end` event of the status 0, which names the last of those exit events, in the
//! observer's log beside the receipt's directory. The stopped owner's receipt was recorded from a
//! run with no observer directory and records no exit event; a case that asks a credit of it writes
//! it with the events [`ended`] gives. No row of `judge` records a credit, since the script credited
//! receipts that stood alone; the cases of a credit and of each refusal over a run's files are this
//! file's own. The planted files are those of a lane that wrote no word of a run: no event
//! holds an `invocation`, no run directory holds the file, and a role's `end` event holds no
//! ordinal of its own. A case of a run's word lays the word itself.
//!
//! A change that departs by intent from a rule these rows decide retires those rows in the same pull
//! request and names them there with the reason. The retired rows stay in the repository's history.

use std::cell::{Cell, RefCell};
use std::error::Error as _;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::{LaunchError, judge, judge_launch};
use crate::args::Kind;
use crate::hardware_lane::recorded::{exception_words, fault_words, provenance};
use crate::hardware_lane::{Error, artifact_name};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::python::{hexdigest, repr};
use crate::text::Text;

const RECORDED: &str = include_str!("judge_recorded.json");

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| match json::parse_unique(RECORDED) {
    Ok(Value::Object(document)) => document,
    other => panic!("the recorded document is an object: {other:?}"),
});

fn member<'v>(object: &'v Object, key: &str) -> &'v Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the document holds {key}"))
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn string(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("the document's text is UTF-8"),
        other => panic!("a string, not {other:?}"),
    }
}

fn rows(key: &str) -> Vec<&'static Object> {
    array(member(&DOCUMENT, key)).iter().map(object).collect()
}

fn manifest_text(name: &str) -> &'static str {
    string(member(object(member(&DOCUMENT, "manifests")), name))
}

/// `case` with the lane's word, in the exit event it records, for a mappings file that both of
/// the lane's reads found at one digest: the member `mappings_unchanged` with the digest the
/// entry records ahead of the case and behind it. A case that records no exit event, no digest
/// or two that differ stays as it is.
fn unchanged(case: &mut Object) {
    let before = match case.get("mappings") {
        Some(Value::Object(facts)) => facts.get("sha256").cloned(),
        _ => None,
    };
    let read = match (before, case.get("mappings_after")) {
        (Some(before @ Value::String(_)), Some(after)) if before == *after => before,
        _ => return,
    };
    if let Some(Value::Object(end)) = case.get_mut("end") {
        end.insert("mappings_unchanged", read);
    }
}

/// The recorded receipts as a lane of this tree leaves them. The recording's lane wrote no
/// outcome of its read of the mappings file behind a case into the case's exit event, so each
/// exit event a recorded case holds gains the member [`unchanged`] gives it.
static RECEIPTS: LazyLock<Object> = LazyLock::new(|| {
    let mut receipts = Object::new();
    for (name, receipt) in object(member(&DOCUMENT, "receipts")).iter() {
        let mut receipt = receipt.clone();
        if matches!(object(&receipt).get("hardware"), Some(Value::Object(_))) {
            for case in cases_mut(&mut receipt) {
                if let Value::Object(case) = case {
                    unchanged(case);
                }
            }
        }
        receipts.insert(name.clone(), receipt);
    }
    receipts
});

fn receipt(name: &str) -> &'static Value {
    member(&RECEIPTS, name)
}

/// The recorded answer of the registry's child for the manifest `name`: `None` where it admits the
/// profiles, else the refusal's sentence.
fn registry_answer(name: &str) -> Option<&'static str> {
    match member(object(member(&DOCUMENT, "registry")), name) {
        Value::Null => None,
        refused => Some(string(refused)),
    }
}

/// What a case's run printed, as far as its receipt records it: on standard output each line of
/// the case's `summary`, and on standard error the line `observe: <name> <detail>` of each
/// observation it records, in the order of their ordinals, as the lane relays those lines into
/// the log in the order it reads them, and then each witness of its `witness_counts` on a line
/// of its own, as often as the count recorded for it less the times the observations' lines
/// hold it.
fn printed(case: &Object) -> [String; 2] {
    let mut out = String::new();
    if let Some(Value::Array(lines)) = case.get("summary") {
        for line in lines.iter().map(string) {
            out.push_str(&format!("{line}\n"));
        }
    }
    let mut observed: Vec<&Object> = match case.get("observed") {
        Some(Value::Array(events)) => {
            let events = events.iter().filter_map(|event| match event {
                Value::Object(event) => Some(event),
                _ => None,
            });
            events.collect()
        }
        _ => Vec::new(),
    };
    let ordinal = |event: &&Object| {
        let digits = event.get("ordinal").map(json::text);
        digits.and_then(|digits| digits.parse::<i128>().ok())
    };
    observed.sort_by_key(ordinal);
    let mut relayed = String::new();
    for event in observed {
        if let (Some(Value::String(name)), Some(Value::String(detail))) =
            (event.get("name"), event.get("detail"))
        {
            relayed.push_str(&format!("observe: {name} {detail}\n"));
        }
    }
    let mut err = relayed.clone();
    if let Some(Value::Object(counts)) = case.get("witness_counts") {
        for (witness, count) in counts.iter() {
            let count: usize = json::text(count).parse().unwrap_or(0);
            let held = relayed.matches(&witness.to_string()).count();
            err.push_str(&format!("{witness}\n").repeat(count.saturating_sub(held)));
        }
    }
    [out, err]
}

/// `transcripts` lays the two transcripts of each recorded case of `receipt` in the directory
/// `run`, under the case's stem, with what [`printed`] gives for the case.
fn transcripts(run: &Path, receipt: &Value) {
    let section = object(member(object(receipt), "hardware"));
    for case in array(member(section, "cases")).iter().map(object) {
        let Some(Value::String(id)) = case.get("id") else {
            continue;
        };
        for (extension, text) in ["stdout", "stderr"].into_iter().zip(printed(case)) {
            let transcript = run.join(format!("{}.{extension}", artifact_name(id)));
            fs::write(transcript, text).expect("the transcript is written");
        }
    }
}

/// The place [`planted`] gives a line of a log among the others: an event's by its `ordinal`,
/// and that of a role's `end` event, to which the fixture gives no ordinal, behind the exit event
/// its `last_exit` names. A line that holds neither stands behind every line that holds one.
fn line_place(line: &str) -> (i128, u8) {
    let Ok(Value::Object(event)) = json::parse(line) else {
        return (i128::MAX, 1);
    };
    let count = |key: &str| {
        let held = event.get(key).map(json::text);
        held.and_then(|digits| digits.parse::<i128>().ok())
    };
    match (count("ordinal"), count("last_exit")) {
        (Some(ordinal), _) => (ordinal, 0),
        (None, Some(last)) => (last, 1),
        (None, None) => (i128::MAX, 1),
    }
}

/// `planted` lays, for each recorded case of `receipt`, what the lane's run leaves beside a receipt
/// in the directory `run`: the two transcripts [`transcripts`] lays, and, in
/// `observer/<episode>.jsonl` of the directory that holds `run`, each event the case records, its
/// `ack`, its `start`, its `ready`, its `killed`, each of its `observed` and, under `end`, its
/// exit event, where it records one, and behind them the role's `end` event, of the section's
/// `episode`, `profile` and `role`, with the status 0 and, as `last_exit`, the `ordinal` of the
/// exit event the last case records, where that event holds one. The log's lines, those it held
/// among them, then stand in the order of their ordinals, by [`line_place`], as the lane's
/// observer numbers the events it appends, and lines of one place keep their order. A receipt
/// with no object
/// `hardware`, no array `cases` or no text `episode` gets no file.
fn planted(run: &Path, receipt: &Value) {
    let Value::Object(top) = receipt else { return };
    let Some(Value::Object(section)) = top.get("hardware") else {
        return;
    };
    let (Some(Value::Array(cases)), Some(Value::String(episode))) =
        (section.get("cases"), section.get("episode"))
    else {
        return;
    };
    transcripts(run, receipt);
    let mut events = Vec::new();
    for case in cases.iter().map(object) {
        let observed: &[Value] = match case.get("observed") {
            Some(Value::Array(observed)) => observed,
            _ => &[],
        };
        let marked = ["ack", "start", "ready", "killed", "end"];
        let marked = marked.into_iter().filter_map(|key| case.get(key));
        for event in marked.chain(observed) {
            if matches!(event, Value::Object(_)) {
                events.push(json::line_sorted(event));
            }
        }
    }
    let mut end = Object::new();
    end.insert("kind", Value::String(Text::from("end")));
    for key in ["episode", "profile", "role"] {
        end.insert(key, section.get(key).cloned().unwrap_or(Value::Null));
    }
    end.insert("status", Value::Integer(0_u64.into()));
    let last = cases.last().and_then(|case| object(case).get("end"));
    if let Some(Value::Object(exit)) = last
        && let Some(ordinal) = exit.get("ordinal")
    {
        end.insert("last_exit", ordinal.clone());
    }
    events.push(json::line_sorted(&Value::Object(end)));
    let observer = run.parent().expect("a run directory has a parent");
    let observer = observer.join("observer");
    fs::create_dir_all(&observer).expect("the observer directory is made");
    let log = observer.join(format!("{episode}.jsonl"));
    let held = fs::read_to_string(&log).unwrap_or_default();
    let mut lines: Vec<String> = held.lines().map(str::to_owned).chain(events).collect();
    lines.sort_by_key(|line| line_place(line));
    let lines: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(&log, lines).expect("the events are written");
}

/// The recorded cases of `receipt`, to change.
fn cases_mut(receipt: &mut Value) -> &mut Vec<Value> {
    let Value::Object(top) = receipt else {
        panic!("the receipt is an object");
    };
    let Some(Value::Object(section)) = top.get_mut("hardware") else {
        panic!("the receipt holds its section");
    };
    let Some(Value::Array(cases)) = section.get_mut("cases") else {
        panic!("the section holds its cases");
    };
    cases
}

/// `ended` returns `receipt` with a start event under `start` and an exit event under `end` in
/// each recorded case that records no exit event: the events the lane's observer appends ahead
/// of a case and behind it, of kind `start` and of kind `exit` with the section's
/// `episode`, `profile` and `role` and the case's `id`, the exit event with the case's `exit` as
/// its status, numbered in the receipt's order from 1 on, a case's start event one below its
/// exit event. The stopped owner's receipt was recorded from a run with no observer
/// directory, so its cases record a null `end`, and the judge credits no such receipt.
fn ended(receipt: &Value) -> Value {
    let section = object(member(object(receipt), "hardware")).clone();
    let mut ended = receipt.clone();
    for (at, case) in cases_mut(&mut ended).iter_mut().enumerate() {
        let Value::Object(case) = case else { continue };
        if matches!(case.get("end"), Some(Value::Object(_))) {
            continue;
        }
        let ordinal = u64::try_from(2 * at + 1).expect("a case's place is small");
        let mut event = Object::new();
        event.insert("kind", Value::String(Text::from("start")));
        for key in ["episode", "profile", "role"] {
            event.insert(key, section.get(key).cloned().unwrap_or(Value::Null));
        }
        event.insert("case", case.get("id").cloned().unwrap_or(Value::Null));
        event.insert("ordinal", Value::Integer(ordinal.into()));
        case.insert("start", Value::Object(event.clone()));
        event.insert("kind", Value::String(Text::from("exit")));
        event.insert("status", case.get("exit").cloned().unwrap_or(Value::Null));
        event.insert("ordinal", Value::Integer((ordinal + 1).into()));
        case.insert("end", Value::Object(event));
        unchanged(case);
    }
    ended
}

/// `laid` writes `receipt` as the file `name` of the directory `run`, plants its run's files with
/// [`planted`] and returns the receipt's path.
fn laid(run: &Path, name: &str, receipt: &Value) -> PathBuf {
    let path = run.join(name);
    fs::write(&path, json::text(receipt)).expect("the receipt is written");
    planted(run, receipt);
    path
}

/// `Written` owns one row's scratch directory and the name of the last manifest token it wrote.
/// `scratch` is the directory the row's files are written into, a run directory of its own under
/// `holder`, which holds the observer directory beside it and each run directory of an `@run` token.
struct Written {
    scratch: Scratch,
    manifest: Option<&'static str>,
    holder: Scratch,
}

impl Written {
    fn new() -> Self {
        Self::within(Scratch::new("hardware-lane-judge"))
    }

    fn under(parent: &Path) -> Self {
        Self::within(Scratch::under(parent, "hardware-lane-judge"))
    }

    fn within(holder: Scratch) -> Self {
        Self {
            scratch: Scratch::under(&holder.0, "run"),
            manifest: None,
            holder,
        }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.scratch.0.join(name)
    }

    /// `token` writes a scratch file for `@manifest`, `@manifest-line`, `@receipt`, `@run` and
    /// `@bytes` and returns its path; a receipt is written with [`laid`], for `@run` as `receipt.json`
    /// of a run directory of its own, named for the receipt, under the holder. For `@absent` it
    /// returns the scratch path `absent.json` and writes nothing; any other token it returns as it
    /// stands.
    fn token(&mut self, token: &'static str) -> OsString {
        let (kind, name) = token.split_once(':').unwrap_or((token, ""));
        let path = match kind {
            "@manifest" | "@manifest-line" => {
                let mut text = manifest_text(name).to_owned();
                if kind == "@manifest-line" {
                    text.push('\n');
                }
                self.manifest = Some(name);
                let path = self.at(&format!("manifest-{name}-{}.json", text.len()));
                fs::write(&path, text).expect("the manifest is written");
                path
            }
            "@receipt" => laid(
                &self.scratch.0,
                &format!("receipt-{name}.json"),
                receipt(name),
            ),
            "@run" => {
                let run = self.holder.0.join(name);
                fs::create_dir(&run).expect("the run directory is made");
                laid(&run, "receipt.json", receipt(name))
            }
            "@bytes" => {
                let path = self.at("receipt-bytes.json");
                fs::write(&path, name).expect("the bytes are written");
                path
            }
            "@absent" => self.at("absent.json"),
            _ => return OsString::from(token),
        };
        path.into_os_string()
    }
}

fn profiles_of(manifest: &str) -> Value {
    let parsed = json::parse(manifest_text(manifest)).expect("the manifest is JSON");
    member(object(&parsed), "profiles").clone()
}

fn answered<'c>(
    manifest: &'static str,
    calls: &'c RefCell<Vec<Value>>,
) -> impl FnOnce(&Value) -> Result<(), Error> + 'c {
    move |profiles| {
        calls.borrow_mut().push(profiles.clone());
        match registry_answer(manifest) {
            None => Ok(()),
            Some(refused) => Err(Error::Refused(Text::from(refused))),
        }
    }
}

fn ran(calls: &[Value], manifest: &str, name: &str) {
    assert_eq!(calls.len(), 1, "{name}");
    assert!(
        crate::python::equal(&calls[0], &profiles_of(manifest)),
        "{name}"
    );
}

struct Run {
    code: u8,
    out: String,
    err: String,
}

fn run_judge(
    args: &[OsString],
    registry: impl FnOnce(&Value) -> Result<(), Error>,
    stderr: &str,
    revisions: &Cell<usize>,
) -> Run {
    let top = Path::new("/recorded/top");
    run_judge_at(top, args, registry, Err(stderr), revisions)
}

fn run_judge_at(
    top: &Path,
    args: &[OsString],
    registry: impl FnOnce(&Value) -> Result<(), Error>,
    answer: Result<&str, &str>,
    revisions: &Cell<usize>,
) -> Run {
    let revision = || {
        revisions.set(revisions.get() + 1);
        match answer {
            Ok(revision) => Ok(revision.to_owned()),
            Err(stderr) => Err(format!("git rev-parse HEAD exited 128: {stderr}")),
        }
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = judge(top, args, registry, revision, &mut out, &mut err).expect("the writes pass");
    let utf8 = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the stream is UTF-8");
    Run {
        code,
        out: utf8(out),
        err: utf8(err),
    }
}

/// The library's line or usage error for a row that states a difference, with each scratch path
/// written as `/recorded/judged`.
fn differing(name: &str) -> &'static str {
    match name {
        "a manifest path that names no file" => {
            "rejected input: the hardware manifest '/recorded/judged/absent.json' cannot be read: No such file or directory (os error 2)\n"
        }
        "a receipt path that names no file"
        | "a receipt path that names no file with no revision" => {
            "rejected input: the receipt '/recorded/judged/absent.json' cannot be read: No such file or directory (os error 2)\n"
        }
        "a receipt that is no JSON" => {
            "rejected input: the receipt '/recorded/judged/receipt-bytes.json' is no JSON document: expected a key at byte 1\n"
        }
        "a receipt behind -- that opens with a dash" => {
            "rejected input: the receipt '--x' cannot be read: No such file or directory (os error 2)\n"
        }
        "a receipt of null" => {
            "rejected input: a receipt: null stands where an object is read by key\n"
        }
        "a receipt behind a later option"
        | "a receipt ahead of the options and one behind them" => {
            "unrecognized arguments: /recorded/judged/receipt-paired-client.json"
        }
        "an unknown option" => "unrecognized arguments: --bogus",
        other => panic!("no library sentence for {other}"),
    }
}

/// The script's usage of `judge`: the recorded standard error of the row that names no profile, up to
/// its error line.
fn usage() -> &'static str {
    let stderr = string(member(judge_row("no profile"), "stderr"));
    let (usage, said) = stderr
        .split_once("\nhardware-lane.py judge: error: ")
        .expect("the row's standard error holds the usage and an error line");
    assert_eq!(said, "the following arguments are required: --profile\n");
    assert!(usage.starts_with("usage: hardware-lane.py judge [-h] "));
    usage
}

fn refusal(said: &str) -> String {
    format!("{}\nhardware-lane.py judge: error: {said}\n", usage())
}

/// `tied` holds the recorded streams of a row that states a difference to `library`, the library's
/// line or usage message for it with each scratch path written as `/recorded/judged`. Where the
/// script's top parser refuses an argument, its error line names the argument the library's message
/// names. Where the script prints a system error, the library's line names the same path and error.
/// Where it prints a JSON error, the library's line names the same position. Where it prints another
/// exception, the library's line ends with the words [`exception_words`] gives for the class and
/// message.
fn tied(name: &str, stdout: &str, stderr: &str, library: &str) {
    if stdout.is_empty() {
        let said = format!("\nhardware-lane.py: error: {library}\n");
        assert!(
            stderr.starts_with("usage: hardware-lane.py [-h] "),
            "{name}"
        );
        assert!(stderr.ends_with(&said), "{name}: {stderr}");
        return;
    }
    assert_eq!(stderr, "", "{name}");
    let printed = stdout
        .strip_prefix("rejected input: ")
        .and_then(|printed| printed.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("{name} records a rejection, not {stdout}"));
    let (class, message) = printed.split_once(": ").expect("a class and a message");
    let words = match class {
        "FileNotFoundError" => {
            let path = message
                .strip_prefix("[Errno 2] No such file or directory: ")
                .unwrap_or_else(|| panic!("{name} records a missing file, not {message}"));
            format!(" {path} cannot be read: No such file or directory (os error 2)")
        }
        "JSONDecodeError" => {
            let position = message
                .strip_prefix("Expecting property name enclosed in double quotes: line 1 column ")
                .and_then(|position| position.strip_suffix(')'))
                .and_then(|position| position.split_once(" (char "))
                .unwrap_or_else(|| panic!("{name} records a position, not {message}"));
            format!(
                " is no JSON document: expected a key at byte {}",
                position.1
            )
        }
        class => exception_words(class, message, None),
    };
    let line = library.strip_suffix('\n').expect("the library's line ends");
    assert!(line.ends_with(&words), "{name}: {library} against {words}");
}

/// `at_scratch` writes each `/recorded/judged/<name>` of `line` as the path `scratch` joined with
/// `<name>`, by [`Text::repr`] where the line quotes it between apostrophes and by `Text`'s
/// `Display` elsewhere, as the entry writes a path.
fn at_scratch(line: &str, scratch: &Path) -> String {
    const MARK: &str = "/recorded/judged/";
    let (mut placed, mut rest) = (String::new(), line);
    while let Some(at) = rest.find(MARK) {
        let tail = &rest[at + MARK.len()..];
        let end = tail.find(['\'', ' ', '\n']).unwrap_or(tail.len());
        let path = Text::from_os(scratch.join(&tail[..end]).as_os_str());
        if rest[..at].ends_with('\'') {
            placed.push_str(&rest[..at - 1]);
            placed.push_str(&path.repr());
            rest = &tail[end + 1..];
        } else {
            placed.push_str(&rest[..at]);
            placed.push_str(&path.to_string());
            rest = &tail[end..];
        }
    }
    placed.push_str(rest);
    placed
}

/// `isolated` runs `call` on a thread whose working directory is a fresh empty scratch directory,
/// from which a relative receipt path resolves. `call` makes its scratch files under the directory it
/// is given, which `isolated` resolves before the thread changes its working directory.
#[cfg(target_os = "linux")]
fn isolated(call: impl FnOnce(&Path) + Send) {
    let root = Scratch::new("hardware-lane-judge-root");
    let empty = Scratch::under(&root.0, "cwd");
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds
                // its own working directory.
                let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
                assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
                std::env::set_current_dir(&empty.0).expect("the thread enters its directory");
                call(&root.0);
            })
            .join()
            .expect("the thread's call returns");
    });
}

/// `isolated` runs `call` in the test process's working directory once that directory holds
/// neither `--x` nor `--`, the relative paths the callers pass.
#[cfg(not(target_os = "linux"))]
fn isolated(call: impl FnOnce(&Path) + Send) {
    for name in ["--x", "--"] {
        match fs::symlink_metadata(name) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            other => panic!("the working directory holds {name}, which the case reads: {other:?}"),
        }
    }
    let root = Scratch::new("hardware-lane-judge-root");
    call(&root.0);
}

#[test]
fn each_judge_row_gives_the_script_s_exit_and_line() {
    isolated(each_judge_row);
}

#[test]
fn each_judge_row_holds_under_a_scratch_path_that_needs_quoting() {
    isolated(|root| {
        let mut name = OsString::from("it's a \\ ");
        name.push(std::ffi::OsStr::from_bytes(b"\xff"));
        let quoted = root.join(name);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&quoted)
            .expect("the directory is made");
        each_judge_row(&quoted);
    });
}

#[cfg(target_os = "linux")]
#[test]
fn an_isolated_call_runs_in_an_empty_directory_of_its_own() {
    let caller = std::env::current_dir().expect("the working directory reads");
    let (tell, heard) = std::sync::mpsc::channel::<()>();
    let (answer, answered) = std::sync::mpsc::channel::<PathBuf>();
    let sampler = std::thread::spawn(move || {
        heard.recv().expect("the call is inside its directory");
        let here = std::env::current_dir().expect("the working directory reads");
        answer.send(here).expect("the call waits for the reading");
    });
    let outside = caller.clone();
    isolated(move |root| {
        let here = std::env::current_dir().expect("the working directory reads");
        assert_ne!(here, outside);
        assert!(here.starts_with(root), "{}", here.display());
        let entries = fs::read_dir(&here).expect("the directory lists").count();
        assert_eq!(entries, 0);
        tell.send(()).expect("the sampler waits");
        assert_eq!(answered.recv().expect("the sampler reads"), outside);
    });
    sampler.join().expect("the sampler returns");
    let after = std::env::current_dir().expect("the working directory reads");
    assert_eq!(after, caller);
}

fn each_judge_row(root: &Path) {
    let mut counts = [0_usize; 4];
    for row in rows("judge") {
        let name = string(member(row, "name"));
        let line = string(member(row, "stdout"));
        let stderr_of_script = string(member(row, "stderr"));
        let mut written = Written::under(root);
        let recorded: Vec<&str> = array(member(row, "args")).iter().map(string).collect();
        let args: Vec<OsString> = recorded.iter().map(|token| written.token(token)).collect();
        let manifest = written.manifest.unwrap_or("plain");
        let calls = RefCell::new(Vec::new());
        let revisions = Cell::new(0);
        let stderr = line
            .strip_prefix("rejected input: git rev-parse HEAD exited 128: ")
            .map_or("", str::trim_end);
        let judged = run_judge(&args, answered(manifest, &calls), stderr, &revisions);
        let code = json::text(member(row, "exit"));
        assert_eq!(judged.code.to_string(), code, "{name}");
        let usage = judged.err.starts_with("usage: hardware-lane.py judge [-h]");
        let placed = |line: &str| at_scratch(line, &written.scratch.0);
        match row.get("differs") {
            None => {
                assert_eq!(
                    (judged.out.as_str(), judged.err.as_str()),
                    (line, stderr_of_script),
                    "{name}"
                );
                counts[usize::from(judged.code)] += 1;
            }
            Some(_) if usage => {
                assert_eq!((judged.out.as_str(), line), ("", ""), "{name}");
                tied(name, line, stderr_of_script, differing(name));
                let refused = placed(&refusal(differing(name)));
                assert_eq!(judged.err, refused, "{name}");
                counts[3] += 1;
            }
            Some(_) => {
                tied(name, line, stderr_of_script, differing(name));
                assert_eq!(
                    (judged.out.as_str(), judged.err.as_str()),
                    (placed(differing(name)).as_str(), ""),
                    "{name}"
                );
                counts[3] += 1;
            }
        }
        let unread = recorded
            .windows(2)
            .any(|pair| pair == ["--manifest", "@absent"]);
        if usage || unread || manifest == "malformed" {
            assert!(calls.borrow().is_empty(), "{name}");
        } else {
            ran(&calls.borrow(), manifest, name);
        }
        let given = recorded
            .iter()
            .position(|word| *word == "--revision")
            .is_some_and(|at| !recorded[at + 1].is_empty());
        let read = judged.code < 2 || line.contains("git rev-parse HEAD");
        assert_eq!(revisions.get(), usize::from(read && !given), "{name}");
    }
    assert_eq!(counts, [0, 6, 7, 9]);
}

#[test]
fn the_recorded_file_names_the_commit_and_the_blobs_of_its_recording() {
    for local in ["/home/", "/data/", "amzn2023"] {
        assert_eq!(
            RECORDED.find(local),
            None,
            "the byte offset of {local} in the recording"
        );
    }
    let read = [
        "scripts/test-inventory.json",
        "scripts/test-registry.json",
        "verification/obligations.json",
    ];
    assert_eq!(provenance(&DOCUMENT, "judge_recorded.json", &read), Ok(()));
}

fn launch_row(name: &str) -> &'static Object {
    rows("judge_launch")
        .into_iter()
        .find(|row| string(member(row, "name")) == name)
        .unwrap_or_else(|| panic!("no launch row {name}"))
}

fn row_receipt(row: &'static Object) -> &'static Value {
    match row.get("receipt_of") {
        Some(name) => receipt(string(name)),
        None => member(row, "receipt"),
    }
}

type Launched = Result<Vec<Text>, LaunchError<Error>>;

/// `launch` runs [`judge_launch`] over the row's manifest, receipt and identity, and returns the
/// judgment beside the profiles of each registry check it ran.
fn launch(row: &'static Object) -> (Launched, Vec<Value>) {
    let manifest = row.get("manifest").map_or("plain", string);
    let scratch = Scratch::new("hardware-lane-launch");
    let path = scratch.0.join(format!("{manifest}.json"));
    if manifest != "@absent" {
        fs::write(&path, manifest_text(manifest)).expect("the manifest is written");
    }
    let calls = RefCell::new(Vec::new());
    let registry = answered(manifest, &calls);
    let judged = judge_launch(&path, row_receipt(row), member(row, "expected"), registry);
    (judged, calls.into_inner())
}

fn fault_of(name: &str) -> &'static str {
    match name {
        "a receipt that is null" => "a receipt: null stands where an object is read by key",
        "a receipt that is an array" => "a receipt: an array stands where an object is read by key",
        "a receipt that is a string" => "a receipt: a string stands where an object is read by key",
        "a receipt whose hardware is an array" => {
            "a receipt's `hardware`: an array stands where an object is read by key"
        }
        "cases of zero" | "cases of five" => {
            "the receipt's `cases`: an integer stands where items are read"
        }
        "cases of false" => "the receipt's `cases`: a boolean stands where items are read",
        "cases of a string" | "cases of an object" => {
            "a recorded case: a string stands where an object is read by key"
        }
        "an expected of null" => {
            "the launched identity: null stands where an object is read by key"
        }
        "an expected that is an array" => {
            "the launched identity: an array stands where an object is read by key"
        }
        "an expected without mappings" => "the launched identity holds no `mappings`",
        "an expected without profile" => "the launched identity holds no `profile`",
        "an expected profile that is an array" => {
            "the launched `profile`: an array stands where a key or a set member is read"
        }
        "an expected profile that is an object" => {
            "the launched `profile`: an object stands where a key or a set member is read"
        }
        other => panic!("no fault for {other}"),
    }
}

fn texts(value: &Value) -> Vec<Text> {
    array(value)
        .iter()
        .map(|said| Text::from(string(said)))
        .collect()
}

/// A row that records `raised` records the exception's `message`; its fault is the sentence
/// `fault_of` names, which ends with the words [`fault_words`] gives for the class and message. The
/// count of rows of each outcome is pinned, so a removed row fails the test.
#[test]
fn each_launch_row_gives_the_script_s_reasons_refusal_or_fault() {
    let mut counts = [0_usize; 3];
    for row in rows("judge_launch") {
        let name = string(member(row, "name"));
        let (judged, calls) = launch(row);
        let manifest = row.get("manifest").map_or("plain", string);
        if ["malformed", "@absent"].contains(&manifest) {
            assert!(calls.is_empty(), "{name}");
        } else {
            ran(&calls, manifest, name);
        }
        match (
            judged,
            row.get("reasons"),
            row.get("refused"),
            row.get("raised"),
        ) {
            (Ok(reasons), Some(recorded), None, None) => {
                assert_eq!(reasons, texts(recorded), "{name}");
                counts[0] += 1;
            }
            (
                Err(
                    LaunchError::Manifest(Error::Refused(said))
                    | LaunchError::Registry(Error::Refused(said)),
                ),
                None,
                Some(refused),
                None,
            ) => {
                assert_eq!(said, Text::from(string(refused)), "{name}");
                counts[1] += 1;
            }
            (Err(LaunchError::Manifest(Error::System(error))), None, None, Some(raised)) => {
                assert_eq!(string(raised), "FileNotFoundError", "{name}");
                let absent = "[Errno 2] No such file or directory: '/recorded/judged/@absent.json'";
                assert_eq!(string(member(row, "message")), absent, "{name}");
                assert_eq!(error.raw_os_error(), Some(libc::ENOENT), "{name}");
                counts[2] += 1;
            }
            (Err(LaunchError::Fault(fault)), None, None, Some(_)) => {
                assert_eq!(fault, Text::from(fault_of(name)), "{name}");
                assert!(fault_of(name).ends_with(&fault_words(row)), "{name}");
                counts[2] += 1;
            }
            (other, ..) => panic!("{name}: {other:?}"),
        }
    }
    assert_eq!(counts, [17, 2, 16]);
}

fn reasons_of(name: &str) -> Vec<String> {
    match launch(launch_row(name)).0 {
        Ok(reasons) => reasons.iter().map(Text::to_string).collect(),
        other => panic!("{name}: {other:?}"),
    }
}

#[test]
fn a_launched_role_credits_only_under_the_identity_its_caller_supplied() {
    let identity = object(member(launch_row("the launched identity"), "expected"));
    assert_eq!(reasons_of("the launched identity"), Vec::<String>::new());
    for name in ["profile", "role", "episode", "revision", "mappings"] {
        let row = format!("another {name}");
        let value = member(object(member(launch_row(&row), "expected")), name);
        let reasons = reasons_of(&row);
        let launched = format!("not the launched {}", repr(value));
        assert!(
            reasons
                .first()
                .is_some_and(|first| first.contains(&launched)),
            "{row}: {reasons:?}"
        );
    }
    assert!(
        reasons_of("no witnesses")
            .join(" ")
            .contains("lacks witnesses"),
        "the launched identity alone earns nothing: the evidence is judged as `judge` judges it"
    );
    let forged = object(member(
        object(row_receipt(launch_row("a case without mappings"))),
        "hardware",
    ));
    let second = member(object(&array(member(forged, "cases"))[1]), "mappings");
    let unmapped = format!(
        "records mappings [None, {}], not the launched",
        repr(second)
    );
    assert!(reasons_of("a case without mappings")[0].contains(&unmapped));
    for name in ["profile", "role", "episode", "revision"] {
        let named = format!(
            "names {name} None, not the launched {}",
            repr(member(identity, name))
        );
        assert!(
            reasons_of(&format!("no {name}"))[0].contains(&named),
            "no {name}"
        );
    }
    match launch(launch_row("a manifest the registry does not cover")).0 {
        Err(LaunchError::Registry(Error::Refused(said))) => {
            assert!(
                said.to_string()
                    .contains("hardware-privileged registry rows differ")
            );
        }
        other => panic!("the registry refuses the manifest: {other:?}"),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Interrupted;

impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the check was interrupted")
    }
}

#[test]
fn each_call_runs_its_check_and_a_check_s_own_error_passes_through() {
    let row = launch_row("the launched identity");
    let scratch = Scratch::new("hardware-lane-check");
    let path = scratch.0.join("plain.json");
    fs::write(&path, manifest_text("plain")).expect("the manifest is written");
    let (receipt, expected) = (row_receipt(row), member(row, "expected"));
    let calls = Cell::new(0);
    for _ in 0..3 {
        let admits = |_: &Value| {
            calls.set(calls.get() + 1);
            Ok::<(), Interrupted>(())
        };
        assert_eq!(
            judge_launch(&path, receipt, expected, admits).map_err(|error| error.to_string()),
            Ok(Vec::new())
        );
    }
    assert_eq!(calls.get(), 3);
    match judge_launch(&path, receipt, expected, |_: &Value| Err(Interrupted)) {
        Err(LaunchError::Registry(Interrupted)) => {}
        other => panic!("the check's error, not {other:?}"),
    }
}

#[test]
fn the_registry_check_runs_before_any_receipt_is_read() {
    let mut written = Written::new();
    let head = ["--profile", "host-pair", "--manifest", "@manifest:plain"];
    let args = |written: &mut Written, last: &'static str| -> Vec<OsString> {
        let words = head.into_iter().chain(["@receipt:paired-owner", last]);
        words.map(|token| written.token(token)).collect()
    };
    let (absent, present) = (
        args(&mut written, "@absent"),
        args(&mut written, "@receipt:paired-client"),
    );
    let paired = paired_revision();
    let revisions = Cell::new(0);
    let refusing = || |_: &Value| Err(Error::Refused(Text::from("the rows differ")));
    let top = Path::new("/recorded/top");
    for args in [&absent, &present] {
        let judged = run_judge_at(top, args, refusing(), Ok(paired), &revisions);
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (2, "rejected input: the rows differ\n", "")
        );
    }
    let failing = |_: &Value| {
        Err(Error::System(io::Error::other(
            "the registry's child stops",
        )))
    };
    let judged = run_judge_at(top, &absent, failing, Ok(paired), &revisions);
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (2, "rejected input: the registry's child stops\n", "")
    );
    let judged = run_judge_at(top, &absent, |_: &Value| Ok(()), Ok(paired), &revisions);
    let line = at_scratch(
        differing("a receipt path that names no file"),
        &written.scratch.0,
    );
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (2, line.as_str(), "")
    );
    assert_eq!(revisions.get(), 0);
    let (owner, client) = (
        written.at("late-owner.json"),
        written.at("late-client.json"),
    );
    let mut late: Vec<OsString> = head.into_iter().map(|token| written.token(token)).collect();
    late.extend([owner.into_os_string(), client.into_os_string()]);
    let run = &written.scratch.0;
    let writes = |_: &Value| {
        laid(run, "late-owner.json", receipt("paired-owner"));
        laid(run, "late-client.json", receipt("paired-client"));
        Ok(())
    };
    let judged = run_judge_at(top, &late, writes, Ok(paired), &revisions);
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (
            0,
            "host-pair: credited on platform row x86_64-nitro-ebs\n",
            ""
        )
    );
    assert_eq!(revisions.get(), 1);
}

/// With an unknown profile and a receipt file that is missing or holds no JSON, the receipt's read
/// fails first, with no revision read.
#[test]
fn the_receipts_are_read_before_the_profile_is_looked_up() {
    for (last, row) in [
        ("@absent", "a receipt path that names no file"),
        ("@bytes:{", "a receipt that is no JSON"),
    ] {
        let mut written = Written::new();
        let words = [
            "--profile",
            "no-such-profile",
            "--manifest",
            "@manifest:plain",
        ];
        let words = words.into_iter().chain(["@receipt:paired-owner", last]);
        let args: Vec<OsString> = words.map(|token| written.token(token)).collect();
        let revisions = Cell::new(0);
        let top = Path::new("/recorded/top");
        let judged = run_judge_at(top, &args, |_: &Value| Ok(()), Ok("f"), &revisions);
        let line = at_scratch(differing(row), &written.scratch.0);
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (2, line.as_str(), ""),
            "{last}"
        );
        assert_eq!(revisions.get(), 0);
    }
}

/// The judge uses the reader's revision when `--revision` is absent or empty: the paired profile's
/// own revision credits, and another revision gives the script's line for the same explicit
/// revision. Both take the row's arguments, which differ from a credit's in the revision alone.
#[test]
fn the_reader_s_revision_judges_the_receipts_without_a_given_revision() {
    let paired = paired_revision();
    let other = "f".repeat(40);
    let row = judge_row("host-pair: another revision");
    let refused = (
        json::text(member(row, "exit")),
        string(member(row, "stdout")),
    );
    for (revision, (code, line)) in [
        (paired, ("0".to_owned(), CREDITED)),
        (other.as_str(), refused),
    ] {
        let recorded: Vec<&str> = array(member(row, "args")).iter().map(string).collect();
        let at = recorded
            .iter()
            .position(|word| *word == "--revision")
            .expect("a revision");
        for given in [None, Some("")] {
            let mut words = recorded.clone();
            match given {
                None => drop(words.drain(at..at + 2)),
                Some(empty) => words[at + 1] = empty,
            }
            let mut written = Written::new();
            let args: Vec<OsString> = words.iter().map(|token| written.token(token)).collect();
            let revisions = Cell::new(0);
            let top = Path::new("/recorded/top");
            let judged = run_judge_at(top, &args, |_: &Value| Ok(()), Ok(revision), &revisions);
            assert_eq!(judged.code.to_string(), code, "{given:?}");
            assert_eq!(
                (judged.out.as_str(), judged.err.as_str()),
                (line, ""),
                "{given:?}"
            );
            assert_eq!(revisions.get(), 1);
        }
    }
}

/// With `--manifest` omitted, the entry reads `scripts/hardware-profiles.json` under `top`. If the
/// file is missing, the entry reports its path in the read error.
#[test]
fn the_manifest_defaults_to_the_profiles_file_under_the_top() {
    let mut written = Written::new();
    let paired = paired_revision();
    let words = ["--profile", "host-pair", "--revision", paired];
    let words = words
        .into_iter()
        .chain(["@receipt:paired-owner", "@receipt:paired-client"]);
    let args: Vec<OsString> = words.map(|token| written.token(token)).collect();
    let top = written.at("top");
    fs::create_dir(&top).expect("the top is made");
    let judged = run_judge_at(&top, &args, |_: &Value| Ok(()), Err(""), &Cell::new(0));
    let default = Text::from_os(top.join("scripts/hardware-profiles.json").as_os_str());
    let line = format!(
        "rejected input: the hardware manifest {} cannot be read: No such file or directory (os error 2)\n",
        default.repr()
    );
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (2, line.as_str(), "")
    );
    fs::create_dir(top.join("scripts")).expect("the scripts directory is made");
    fs::write(
        top.join("scripts/hardware-profiles.json"),
        manifest_text("plain"),
    )
    .expect("the manifest is written");
    let judged = run_judge_at(&top, &args, |_: &Value| Ok(()), Err(""), &Cell::new(0));
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (
            0,
            "host-pair: credited on platform row x86_64-nitro-ebs\n",
            ""
        )
    );
}

struct Refusing;

impl Write for Refusing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from(io::ErrorKind::BrokenPipe))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The script's help of `judge`, as its parser writes it under Python 3.9.
const HELP: &str = concat!(
    "usage: hardware-lane.py judge [-h] [--manifest MANIFEST] --profile PROFILE\n",
    "                              [--revision REVISION]\n",
    "                              receipts [receipts ...]\n\n",
    "positional arguments:\n",
    "  receipts\n\n",
    "optional arguments:\n",
    "  -h, --help           show this help message and exit\n",
    "  --manifest MANIFEST\n",
    "  --profile PROFILE\n",
    "  --revision REVISION\n",
);

#[test]
fn the_entry_writes_its_help_and_returns_a_failed_write_of_its_line() {
    let revisions = Cell::new(0);
    let help = run_judge(&[OsString::from("-h")], |_: &Value| Ok(()), "", &revisions);
    assert_eq!(
        (help.code, help.out.as_str(), help.err.as_str()),
        (0, HELP, "")
    );
    let mut written = Written::new();
    let args: Vec<OsString> = ["--profile", "host-pair", "--manifest", "@manifest:plain"]
        .into_iter()
        .chain(["--revision", "f", "@absent"])
        .map(|token| written.token(token))
        .collect();
    let mut err = Vec::new();
    let failed = judge(
        Path::new("/recorded/top"),
        &args,
        |_: &Value| Ok::<(), Error>(()),
        || Ok::<String, Error>(String::new()),
        &mut Refusing,
        &mut err,
    );
    assert_eq!(
        failed.map_err(|error| error.kind()),
        Err(io::ErrorKind::BrokenPipe)
    );
    assert!(err.is_empty());
    let mut out = Vec::new();
    let passed = judge(
        Path::new("/recorded/top"),
        &args,
        |_: &Value| Ok::<(), Error>(()),
        || Ok::<String, Error>(String::new()),
        &mut out,
        &mut err,
    );
    assert_eq!(passed.map_err(|error| error.kind()), Ok(2));
    let line = at_scratch(
        differing("a receipt path that names no file"),
        &written.scratch.0,
    );
    assert_eq!((out, err), (line.into_bytes(), Vec::new()));
}

#[test]
fn a_receipt_nested_past_the_reader_s_limit_or_marked_utf8_is_rejected_input() {
    let nested = format!(
        "{}{}",
        "[".repeat(json::MAX_DEPTH + 1),
        "]".repeat(json::MAX_DEPTH + 1)
    );
    let owner = json::text(receipt("paired-owner"));
    let end = owner.len();
    for (bytes, said) in [
        (
            nested.into_bytes(),
            "is no JSON document: nesting deeper than the reader takes at byte 1000".to_owned(),
        ),
        (
            format!("\u{feff}{owner}").into_bytes(),
            "is no JSON document: expected a value at byte 0".to_owned(),
        ),
        (
            format!("{owner}\u{0}").into_bytes(),
            format!("is no JSON document: text after the value at byte {end}"),
        ),
        (b"\xff".to_vec(), "is not UTF-8 from byte 0".to_owned()),
    ] {
        let mut written = Written::new();
        let path = written.at("marked.json");
        fs::write(&path, bytes).expect("the receipt is written");
        let mut args: Vec<OsString> = ["--profile", "host-pair", "--manifest", "@manifest:plain"]
            .into_iter()
            .chain(["--revision", "f"])
            .map(|token| written.token(token))
            .collect();
        let line = format!(
            "rejected input: the receipt {} {said}\n",
            Text::from_os(path.as_os_str()).repr()
        );
        args.push(path.into_os_string());
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (2, line.as_str(), "")
        );
    }
}

fn judge_row(name: &str) -> &'static Object {
    rows("judge")
        .into_iter()
        .find(|row| string(member(row, "name")) == name)
        .unwrap_or_else(|| panic!("no judge row {name}"))
}

fn paired_revision() -> &'static str {
    revision_of("paired-owner")
}

/// The judge's line for the credited paired profile.
const CREDITED: &str = "host-pair: credited on platform row x86_64-nitro-ebs\n";

/// `--revision=--` compares the literal `--` with the paired receipts' revision and skips reading
/// the checkout's revision.
#[test]
fn an_attached_double_dash_is_the_option_s_value() {
    let row = judge_row("host-pair: another revision");
    let line = string(member(row, "stdout")).replace(&"f".repeat(40), "--");
    let mut written = Written::new();
    let words = [
        "--profile",
        "host-pair",
        "--manifest",
        "@manifest:plain",
        "--revision=--",
    ];
    let words = words
        .into_iter()
        .chain(["@receipt:paired-owner", "@receipt:paired-client"]);
    let args: Vec<OsString> = words.map(|token| written.token(token)).collect();
    let revisions = Cell::new(0);
    let top = Path::new("/recorded/top");
    let judged = run_judge_at(top, &args, |_: &Value| Ok(()), Ok("f"), &revisions);
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (1, line.as_str(), "")
    );
    assert_eq!(revisions.get(), 0);
}

/// `--manifest=--` fails to read the relative path `--` in the working directory `isolated` gives, and
/// `--profile=--` finds no profile `--`; each gives exit 2 with no revision read.
#[test]
fn an_attached_double_dash_names_the_manifest_or_the_profile() {
    isolated(|root| {
        let receipts = ["@receipt:paired-owner", "@receipt:paired-client"];
        let cases = [
            (
                ["--profile", "host-pair", "--manifest=--"],
                "rejected input: the hardware manifest '--' cannot be read: No such file or directory (os error 2)\n",
            ),
            (
                ["--profile=--", "--manifest", "@manifest:plain"],
                "rejected input: KeyError: '--'\n",
            ),
        ];
        for (words, line) in cases {
            let mut written = Written::under(root);
            let words = words.into_iter().chain(receipts);
            let args: Vec<OsString> = words.map(|token| written.token(token)).collect();
            let revisions = Cell::new(0);
            let top = Path::new("/recorded/top");
            let judged = run_judge_at(top, &args, |_: &Value| Ok(()), Ok("f"), &revisions);
            assert_eq!(
                (judged.code, judged.out.as_str(), judged.err.as_str()),
                (2, line, "")
            );
            assert_eq!(revisions.get(), 0);
        }
    });
}

/// After options close the receipt run, the parser reports a trailing `--` as unrecognized, along
/// with each following argument, before checking the manifest or reading the revision. The same
/// arguments with an empty tail, the receipts ahead of the options, earn credit.
#[test]
fn a_double_dash_behind_a_closed_run_is_unrecognized() {
    let ahead = ["@receipt:paired-owner", "@receipt:paired-client"];
    let options = ["--profile", "host-pair", "--manifest", "@manifest:plain"];
    let revision = ["--revision", paired_revision()];
    let recorded: Vec<&'static str> = ahead.into_iter().chain(options).chain(revision).collect();
    let late = ["--", "@receipt:paired-client"];
    for (tail, words) in [(&[][..], ""), (&late[..1], "--"), (&late[..], "-- ")] {
        let mut written = Written::new();
        let mut args: Vec<OsString> = recorded.iter().map(|token| written.token(token)).collect();
        args.extend(tail.iter().map(|token| written.token(token)));
        let (calls, revisions) = (RefCell::new(Vec::new()), Cell::new(0));
        let judged = run_judge(&args, answered("plain", &calls), "", &revisions);
        if tail.is_empty() {
            assert_eq!(
                (judged.code, judged.out.as_str(), judged.err.as_str()),
                (0, CREDITED, "")
            );
            continue;
        }
        let client = Text::from_os(written.at("receipt-paired-client.json").as_os_str());
        let listed = if tail.len() == 2 {
            format!("{words}{client}")
        } else {
            words.to_owned()
        };
        let refused = refusal(&format!("unrecognized arguments: {listed}"));
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (2, "", refused.as_str())
        );
        assert!(calls.borrow().is_empty());
        assert_eq!(revisions.get(), 0);
    }
}

/// With attached option values, the receipt run starts at the argument following
/// `--revision=<revision>`, and the judge credits the paired receipts.
#[test]
fn attached_option_values_leave_the_receipts_to_the_run() {
    let mut written = Written::new();
    let mut manifest = OsString::from("--manifest=");
    manifest.push(written.token("@manifest:plain"));
    let mut args = vec![OsString::from("--profile=host-pair"), manifest];
    args.push(OsString::from(format!("--revision={}", paired_revision())));
    args.push(written.token("@receipt:paired-owner"));
    args.push(written.token("@receipt:paired-client"));
    let revisions = Cell::new(0);
    let judged = run_judge(&args, |_: &Value| Ok(()), "", &revisions);
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (
            0,
            "host-pair: credited on platform row x86_64-nitro-ebs\n",
            ""
        )
    );
    assert_eq!(revisions.get(), 0);
}

#[test]
fn each_option_of_the_entry_takes_one_value() {
    for option in &super::OPTIONS {
        assert!(
            matches!(
                option.kind,
                Kind::Help | Kind::Value { .. } | Kind::Repeated { .. } | Kind::Positional
            ),
            "{:?}",
            option.names
        );
    }
}

/// `written_receipt` writes `text` as the receipt `name` of the scratch directory and, where the
/// text is a JSON document, plants its run's files with [`planted`].
fn written_receipt(written: &Written, name: &str, text: &str) -> OsString {
    let path = written.at(name);
    fs::write(&path, text).expect("the receipt is written");
    if let Ok(receipt) = json::parse(text) {
        planted(&written.scratch.0, &receipt);
    }
    path.into_os_string()
}

fn credited_args(written: &mut Written, owner: OsString) -> Vec<OsString> {
    let words = [
        "--profile",
        "host-pair",
        "--manifest",
        "@manifest:plain",
        "--revision",
    ];
    let mut args: Vec<OsString> = words
        .into_iter()
        .map(|token| written.token(token))
        .collect();
    args.extend([OsString::from(paired_revision()), owner]);
    args.push(written.token("@receipt:paired-client"));
    args
}

/// The judge credits the pair when an unused field brings the owner receipt's depth to
/// `json::MAX_DEPTH`; at `json::MAX_DEPTH + 1`, the judge rejects the input.
#[test]
fn a_receipt_nested_to_the_reader_s_limit_is_judged() {
    let owner = json::text(receipt("paired-owner"));
    let inner = owner.strip_prefix('{').expect("the receipt is an object");
    for (depth, code) in [(json::MAX_DEPTH, 0), (json::MAX_DEPTH + 1, 2)] {
        let arrays = depth - 1;
        let text = format!(
            "{{\"deep\":{}{},{inner}",
            "[".repeat(arrays),
            "]".repeat(arrays)
        );
        let mut written = Written::new();
        let path = written_receipt(&written, "deep.json", &text);
        let line = match code {
            0 => "host-pair: credited on platform row x86_64-nitro-ebs\n".to_owned(),
            _ => format!(
                "rejected input: the receipt {} is no JSON document: nesting deeper than the reader takes at byte 1007\n",
                Text::from_os(&path).repr()
            ),
        };
        let args = credited_args(&mut written, path);
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (code, line.as_str(), ""),
            "{depth}"
        );
    }
}

/// When the owner's `first_failure` puts a lone surrogate in the judgment line, the judge rejects
/// the input and exits with code 2. For `x`, the judge reports `role owner uncredited: x` and exits
/// with code 1.
#[test]
fn a_line_that_holds_a_lone_surrogate_is_rejected_input() {
    let surrogate = Text::from_code_points([0xd800]).expect("a code point");
    for (failure, code, said) in [
        (
            surrogate,
            2,
            "rejected input: the judgment's line holds a lone surrogate\n",
        ),
        (
            Text::from("x"),
            1,
            "host-pair: not credited: role owner uncredited: x\n",
        ),
        (
            Text::from("\u{e9}"),
            1,
            "host-pair: not credited: role owner uncredited: \u{e9}\n",
        ),
    ] {
        let owner = with_section("paired-owner", "first_failure", Value::String(failure));
        let mut written = Written::new();
        let path = written_receipt(&written, "failed.json", &json::text(&owner));
        let args = credited_args(&mut written, path);
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (code, said, "")
        );
    }
}

/// The judge's answer is one line whatever a name or a text in it holds: a line feed stands in it
/// as `\n`, a backslash and an `n`. The rows are the manifest's name of a role, a receipt's name of
/// a role the manifest does not declare, and the text of a revision read that failed, which is
/// git's own two lines for a directory outside a repository. The first row's line is the recorded
/// row of a missing role with the role's name replaced; the second follows the order of the
/// profile's reasons. A judge that writes its line as it stands ends the first row's line at
/// `role cli`, one that drops the line feed writes `client`, and one that quotes the manifest's
/// names alone splits the second row's line.
#[test]
fn a_name_that_holds_a_line_feed_leaves_the_judgment_on_one_line() {
    let one_line = |args: &[OsString], stderr: &str, code: u8, line: &str| {
        let judged = run_judge(args, |_: &Value| Ok(()), stderr, &Cell::new(0));
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (code, line, "")
        );
    };
    let mut manifest = json::parse(manifest_text("plain")).expect("the manifest is JSON");
    let Value::Object(top) = &mut manifest else {
        panic!("the manifest is an object");
    };
    let Some(Value::Object(profiles)) = top.get_mut("profiles") else {
        panic!("the manifest holds its profiles");
    };
    let Some(Value::Object(profile)) = profiles.get_mut("host-pair") else {
        panic!("the manifest declares the paired profile");
    };
    let entries = ["cli\nent:pressure", "cli\nent:healed"].map(|entry| Value::String(entry.into()));
    let chains = Value::Array(vec![Value::Array(entries.into())]);
    profile.insert("conjunction", chains);
    let Some(Value::Object(roles)) = profile.get_mut("roles") else {
        panic!("the paired profile holds its roles");
    };
    let client = roles.remove("client").expect("the paired profile's client");
    roles.insert("cli\nent", client);
    let text = json::text(&manifest);
    let digest = Value::String(Text::from(hexdigest(text.as_bytes())));
    let owner = with_section("paired-owner", "manifest_sha256", digest);
    let written = Written::new();
    let renamed = written.at("renamed.json");
    fs::write(&renamed, &text).expect("the manifest is written");
    let owner = written_receipt(&written, "renamed-owner.json", &json::text(&owner));
    let args = [
        OsString::from("--profile"),
        OsString::from("host-pair"),
        OsString::from("--manifest"),
        renamed.into_os_string(),
        OsString::from("--revision"),
        OsString::from(paired_revision()),
        owner,
    ];
    let missing = string(member(judge_row("host-pair: a missing role"), "stdout"));
    one_line(&args, "", 1, &missing.replace("client", "cli\\nent"));

    let mut written = Written::new();
    let words = [
        "--revision",
        "0000",
        "--profile",
        "host-pair",
        "--manifest",
        "@manifest:plain",
    ];
    let mut args: Vec<OsString> = words
        .into_iter()
        .map(|token| written.token(token))
        .collect();
    let undeclared = concat!(
        r#"{"envelope": {"version": 1, "section": "hardware"}, "#,
        r#""hardware": {"profile": "host-pair", "role": "x\ny"}}"#,
    );
    args.push(written_receipt(&written, "undeclared.json", undeclared));
    one_line(
        &args,
        "",
        1,
        concat!(
            "host-pair: not credited: role x\\ny is not declared; role owner has 0 receipts; role ",
            "client has 0 receipts; the episode lacks client:pressure after the conjunction's ",
            "earlier entries; the receipts name revision ['None'], not 0000\n",
        ),
    );
    one_line(
        &args[2..],
        concat!(
            "fatal: not a git repository (or any parent up to mount point /)\n",
            "Stopping at filesystem boundary (GIT_DISCOVERY_ACROSS_FILESYSTEM not set).",
        ),
        2,
        concat!(
            "rejected input: git rev-parse HEAD exited 128: fatal: not a git repository (or any ",
            "parent up to mount point /)\\nStopping at filesystem boundary ",
            "(GIT_DISCOVERY_ACROSS_FILESYSTEM not set).\n",
        ),
    );
}

/// The lane reads the owner's mappings file by its path ahead of its case and again behind it; the
/// owner follows no role, so no wait for another role's readiness stands between the first read and
/// its case. Where the receipt's `mappings_after` is another digest than `mappings.sha256`, or
/// null, the second read found another digest or none, which leaves open which file the case ran
/// on, and the judge credits nothing. The unedited pair credits. A judge that reads no
/// `mappings_after` credits both edited receipts, and one that compares only a string credits the
/// null.
#[test]
fn a_mappings_file_with_another_digest_at_the_case_s_end_or_none_earns_no_credit() {
    let id = "net::host_pair_tests::the_owner_serves_the_volume";
    let refused = format!(
        "host-pair: not credited: role owner uncredited by its evidence: {id} names a mappings \
         file that has another digest at the case's end than before it, or none\n"
    );
    let credited = "host-pair: credited on platform row x86_64-nitro-ebs\n";
    let section = object(member(object(receipt("paired-owner")), "hardware"));
    let recorded = array(member(section, "cases"));
    let other = Value::String(Text::from("e".repeat(64)));
    for (after, code, line) in [
        (None, 0, credited),
        (Some(other), 1, refused.as_str()),
        (Some(Value::Null), 1, refused.as_str()),
    ] {
        let mut cases = recorded.to_vec();
        if let (Value::Object(case), Some(after)) = (&mut cases[0], after.clone()) {
            case.insert("mappings_after", after);
        }
        let owner = with_section("paired-owner", "cases", Value::Array(cases));
        let mut written = Written::new();
        let path = written_receipt(&written, "ended.json", &json::text(&owner));
        let args = credited_args(&mut written, path);
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (code, line, ""),
            "{after:?}"
        );
    }
}

const MAPPINGS: &str = "{'address': None, 'format': '4', 'functions': ['0000:00:00.0'], 'path': '/recorded/stopped/mappings', 'sha256': '7aa901e0e96aee4abd46330e72876b1f6121d84de5b9d323a619d3025e11194c', 'volume': None}";

/// The judge reads its manifest through the check the lane's start reads it through, so a case that
/// can receive both selectors of its mappings file is rejected input on replay too. The owner's case
/// of the pair names `KESTRIKE_MAPPINGS`; with `KESTRIKE_RELEASE_STATE_DIR` in the owner's `env` the
/// judge ends with exit 2 and the check's sentence, ahead of the registry's call and with no credit
/// line, where the plain manifest credits the same two receipts.
#[test]
fn a_manifest_whose_case_holds_both_selectors_of_its_mappings_file_is_rejected_on_replay() {
    let mut written = Written::new();
    let owner = written_receipt(&written, "owner.json", &json::text(receipt("paired-owner")));
    let plain = credited_args(&mut written, owner.clone());
    let judged = run_judge(&plain, |_: &Value| Ok(()), "", &Cell::new(0));
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (
            0,
            "host-pair: credited on platform row x86_64-nitro-ebs\n",
            ""
        )
    );

    let mut manifest = json::parse(manifest_text("plain")).expect("the manifest is JSON");
    let mut at = &mut manifest;
    for key in ["profiles", "host-pair", "roles", "owner"] {
        at = match at {
            Value::Object(members) => members.get_mut(key).expect("the member stands"),
            other => panic!("{key} stands in no object: {other:?}"),
        };
    }
    let Value::Object(role) = at else {
        panic!("the owner is an object")
    };
    let mut env = Object::new();
    let directory = Value::String(Text::from("/var/lib/kestrike"));
    env.insert("KESTRIKE_RELEASE_STATE_DIR", directory);
    role.insert("env", Value::Object(env));
    let path = written.at("selectors.json");
    fs::write(&path, json::text(&manifest)).expect("the manifest is written");
    let mut args = plain;
    args[3] = path.into_os_string();
    let calls = RefCell::new(Vec::new());
    let judged = run_judge(&args, answered("plain", &calls), "", &Cell::new(0));
    let refused = "rejected input: malformed hardware manifest: case \
                   net::host_pair_tests::the_owner_serves_the_volume names both KESTRIKE_MAPPINGS \
                   and KESTRIKE_RELEASE_STATE_DIR, two selectors of its mappings file\n";
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (2, refused, "")
    );
    assert_eq!(calls.borrow().len(), 0, "the registry is not asked");
}

fn with_section(name: &str, key: &str, value: Value) -> Value {
    let mut forged = receipt(name).clone();
    let Value::Object(top) = &mut forged else {
        panic!("the receipt is an object");
    };
    let Some(Value::Object(section)) = top.get_mut("hardware") else {
        panic!("the receipt holds its section");
    };
    section.insert(key, value);
    forged
}

fn identity_with(key: &str, value: Value) -> Value {
    let mut identity = object(member(launch_row("the launched identity"), "expected")).clone();
    identity.insert(key, value);
    Value::Object(identity)
}

fn parsed(text: &str) -> Value {
    json::parse(text).expect("the value is JSON")
}

fn launched_over(receipt: &Value, expected: &Value) -> Result<Vec<String>, String> {
    let scratch = Scratch::new("hardware-lane-launched");
    let path = scratch.0.join("plain.json");
    fs::write(&path, manifest_text("plain")).expect("the manifest is written");
    let admits = |_: &Value| Ok::<(), Error>(());
    match judge_launch(&path, receipt, expected, admits) {
        Ok(reasons) => Ok(reasons.iter().map(Text::to_string).collect()),
        Err(error) => Err(error.to_string()),
    }
}

/// The identity names a profile the manifest lacks: the reasons list the receipt's mismatches first
/// and the undeclared profile last, and `cases` of 5 is a fault.
#[test]
fn launch_reasons_under_an_undeclared_profile_are_the_script_s() {
    let undeclared = identity_with("profile", parsed("\"no-such-profile\""));
    let named = "the receipt names profile 'spdk-volume-stop', not the launched 'no-such-profile'";
    let lacks = "the manifest declares no profile 'no-such-profile'";
    let empty = format!("the receipt records mappings [], not the launched {MAPPINGS}");
    let unmapped =
        format!("the receipt records mappings [None, None], not the launched {MAPPINGS}");
    let mappings = member(
        object(member(launch_row("the launched identity"), "expected")),
        "mappings",
    );
    let keyed = format!(
        "{{\"first\": {{\"mappings\": {}}}, \"second\": null}}",
        json::text(mappings)
    );
    for (cases, mapped) in [
        ("0", &empty),
        ("false", &empty),
        ("null", &empty),
        ("\"ab\"", &unmapped),
        (keyed.as_str(), &unmapped),
    ] {
        let receipt = with_section("stopped-owner", "cases", parsed(cases));
        let reasons = vec![named.to_owned(), mapped.clone(), lacks.to_owned()];
        assert_eq!(launched_over(&receipt, &undeclared), Ok(reasons), "{cases}");
    }
    let five = with_section("stopped-owner", "cases", parsed("5"));
    let fault = "the receipt's `cases`: an integer stands where items are read";
    assert_eq!(launched_over(&five, &undeclared), Err(fault.to_owned()));
    let unnamed = [
        "the receipt names profile None, not the launched 'no-such-profile'",
        "the receipt names role None, not the launched 'owner'",
        "the receipt names episode None, not the launched 'local-411986-1796364929429003191'",
        "the receipt names revision None, not the launched 'e93c57af7cd082aa70f1589e95668d214d488a9d'",
    ];
    let mut reasons: Vec<String> = unnamed.into_iter().map(str::to_owned).collect();
    reasons.extend([empty, lacks.to_owned()]);
    let listed = Value::Array(vec![receipt("stopped-owner").clone()]);
    for receipt in [Value::Null, listed, parsed("\"stopped\"")] {
        let judged = launched_over(&receipt, &undeclared);
        assert_eq!(judged, Ok(reasons.clone()), "{receipt:?}");
    }
}

/// The receipt's first case holds the launched mappings and its second case another digest, which
/// makes `judge_launch` report the mappings mismatch and withhold credit from role `owner` because
/// its cases disagree on `mappings`.
#[test]
fn a_later_case_with_other_mappings_earns_no_launch_credit() {
    let mut later = receipt("stopped-owner").clone();
    let cases = match &mut later {
        Value::Object(top) => top.get_mut("hardware"),
        _ => None,
    };
    let Some(Value::Object(section)) = cases else {
        panic!("the receipt holds its section");
    };
    let Some(Value::Array(cases)) = section.get_mut("cases") else {
        panic!("the section holds its cases");
    };
    let Value::Object(second) = &mut cases[1] else {
        panic!("the second case is an object");
    };
    let Some(Value::Object(mappings)) = second.get_mut("mappings") else {
        panic!("the second case holds its mappings");
    };
    mappings.insert("sha256", Value::String(Text::from("1".repeat(64))));
    let other = MAPPINGS.replace(
        "7aa901e0e96aee4abd46330e72876b1f6121d84de5b9d323a619d3025e11194c",
        &"1".repeat(64),
    );
    let reasons = vec![
        format!("the receipt records mappings [{MAPPINGS}, {other}], not the launched {MAPPINGS}"),
        "role owner uncredited by its evidence: the role's cases record different values for ['mappings']".to_owned(),
    ];
    let expected = member(launch_row("the launched identity"), "expected");
    assert_eq!(launched_over(&later, expected), Ok(reasons));
}

/// An integer `revision` or `episode` that the receipt and the identity both hold compares equal
/// under Python's `!=` check, so `judge_launch` returns no reason.
#[test]
fn the_same_integer_on_both_sides_gives_no_identity_reason() {
    for name in ["revision", "episode"] {
        let receipt = with_section("stopped-owner", name, parsed("1"));
        let expected = identity_with(name, parsed("1"));
        assert_eq!(launched_over(&receipt, &expected), Ok(Vec::new()), "{name}");
    }
}

/// U+0378, unassigned in Unicode 13.0, stands as itself in the reasons where the script's lines
/// write `\u0378`.
#[test]
fn an_unassigned_code_point_is_written_as_itself() {
    let script = [
        "the receipt names profile 'spdk-volume-stop', not the launched '\\u0378'",
        "the manifest declares no profile '\\u0378'",
    ];
    let expected = identity_with("profile", Value::String(Text::from("\u{378}")));
    let reasons = script.map(|line| line.replace("\\u0378", "\u{378}"));
    assert_eq!(
        launched_over(receipt("stopped-owner"), &expected),
        Ok(reasons.to_vec())
    );
}

fn identity_without(name: &str) -> Value {
    let mut identity = object(member(launch_row("the launched identity"), "expected")).clone();
    identity.remove(name);
    Value::Object(identity)
}

#[test]
fn the_first_of_two_launch_faults_is_the_script_s() {
    let receipt = with_section("stopped-owner", "cases", parsed("5"));
    let walked = "the receipt's `cases`: an integer stands where items are read";
    for (expected, fault) in [
        (identity_without("mappings"), walked),
        (
            identity_with("profile", parsed("[\"spdk-volume-stop\"]")),
            walked,
        ),
        (
            identity_without("role"),
            "the launched identity holds no `role`",
        ),
    ] {
        assert_eq!(launched_over(&receipt, &expected), Err(fault.to_owned()));
    }
}

#[derive(Debug)]
struct Caused(Error);

impl std::fmt::Display for Caused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a caused error")
    }
}

impl std::error::Error for Caused {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

#[test]
fn a_launch_error_gives_the_source_of_the_error_it_holds() {
    let caused = || Error::System(io::Error::other(Caused(Error::NoNumber)));
    for error in [
        LaunchError::Manifest(caused()),
        LaunchError::Registry(caused()),
    ] {
        assert_eq!(error.to_string(), "a caused error");
        let source = error.source().map(ToString::to_string);
        assert_eq!(source.as_deref(), Some("the text is no number"));
    }
    let refused = LaunchError::<Error>::Manifest(Error::Refused(Text::from("refused")));
    assert!(refused.source().is_none());
    let fault = LaunchError::<Error>::Fault(Text::from("a fault"));
    assert!(fault.source().is_none());
}

#[test]
fn a_short_help_with_a_value_is_a_usage_fault() {
    let (calls, revisions) = (RefCell::new(Vec::new()), Cell::new(0));
    let judged = run_judge(
        &[OsString::from("-h=")],
        answered("plain", &calls),
        "",
        &revisions,
    );
    let refused = refusal("argument -h/--help: ignored explicit argument ''");
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (2, "", refused.as_str())
    );
    assert!(calls.borrow().is_empty());
    assert_eq!(revisions.get(), 0);
}

#[test]
fn abbreviated_options_credit_and_an_unknown_option_ends_the_receipts() {
    let mut written = Written::new();
    let manifest = written.token("@manifest:plain");
    let (owner, client) = (
        written.token("@receipt:paired-owner"),
        written.token("@receipt:paired-client"),
    );
    let words = |words: [&str; 3]| words.map(OsString::from);
    let [profile, manifest_option, revision] = words(["--prof", "--man", "--rev"]);
    let abbreviated = [
        profile,
        OsString::from("host-pair"),
        manifest_option,
        manifest.clone(),
        revision,
        OsString::from(paired_revision()),
        owner.clone(),
        client.clone(),
    ];
    let revisions = Cell::new(0);
    let judged = run_judge(&abbreviated, |_: &Value| Ok(()), "", &revisions);
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (
            0,
            "host-pair: credited on platform row x86_64-nitro-ebs\n",
            ""
        )
    );
    let [profile, manifest_option, revision] = words(["--profile", "--manifest", "--revision"]);
    let unknown = [
        profile,
        OsString::from("host-pair"),
        manifest_option,
        manifest,
        revision,
        OsString::from(paired_revision()),
        owner,
        OsString::from("--bogus"),
        client.clone(),
    ];
    let calls = RefCell::new(Vec::new());
    let judged = run_judge(&unknown, answered("plain", &calls), "", &revisions);
    let listed = format!("unrecognized arguments: --bogus {}", Text::from_os(&client));
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (2, "", refusal(&listed).as_str())
    );
    assert!(calls.borrow().is_empty());
    assert_eq!(revisions.get(), 0);
}

fn renamed(from: &str, to: &str) -> String {
    let (from, to) = (format!("\"{from}\": {{"), format!("\"{to}\": {{"));
    let text = manifest_text("plain");
    assert_eq!(text.matches(&from).count(), 1, "{from}");
    text.replacen(&from, &to, 1)
}

#[test]
fn a_judgment_reads_the_manifest_the_check_admitted() {
    let scratch = Scratch::new("hardware-lane-swap");
    let path = scratch.0.join("plain.json");
    let row = launch_row("the launched identity");
    let (receipt, expected) = (row_receipt(row), member(row, "expected"));
    let calls = RefCell::new(Vec::new());
    let swaps = |gone: String| {
        let (path, calls) = (&path, &calls);
        move |profiles: &Value| {
            calls.borrow_mut().push(profiles.clone());
            fs::write(path, gone).expect("the manifest is replaced");
            Ok::<(), Error>(())
        }
    };
    fs::write(&path, manifest_text("plain")).expect("the manifest is written");
    let swapped = swaps(renamed("spdk-volume-stop", "spdk-volume-gone"));
    let judged = judge_launch(&path, receipt, expected, swapped);
    assert_eq!(judged.map_err(|error| error.to_string()), Ok(Vec::new()));
    ran(&calls.borrow(), "plain", "judge_launch");
    let admits = |_: &Value| Ok::<(), Error>(());
    let judged = judge_launch(&path, receipt, expected, admits).map_err(|error| error.to_string());
    let lacks = Text::from("the manifest declares no profile 'spdk-volume-stop'");
    assert_eq!(
        judged.map(|reasons| reasons.last().cloned()),
        Ok(Some(lacks))
    );
    calls.borrow_mut().clear();
    let mut written = Written::new();
    let words = ["--profile", "host-pair", "--manifest", "@manifest:plain"];
    let mut args: Vec<OsString> = words.map(|token| written.token(token)).to_vec();
    args.extend([
        OsString::from("--revision"),
        OsString::from(paired_revision()),
    ]);
    args.extend(
        ["@receipt:paired-owner", "@receipt:paired-client"].map(|token| written.token(token)),
    );
    let manifest = PathBuf::from(&args[3]);
    let gone = renamed("host-pair", "host-pair-gone");
    let recorded = &calls;
    let swapped = move |profiles: &Value| {
        recorded.borrow_mut().push(profiles.clone());
        fs::write(&manifest, gone).expect("the manifest is replaced");
        Ok(())
    };
    let judged = run_judge(&args, swapped, "", &Cell::new(0));
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (
            0,
            "host-pair: credited on platform row x86_64-nitro-ebs\n",
            ""
        )
    );
    ran(&calls.borrow(), "plain", "judge");
    let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (2, "rejected input: KeyError: 'host-pair'\n", "")
    );
}

fn deep_manifest(depth: usize) -> String {
    let arrays = depth - 2;
    let top = "\"packages\": {\"interface\"";
    let deep = format!(
        "\"packages\": {{\"deep\": {}{}, \"interface\"",
        "[".repeat(arrays),
        "]".repeat(arrays)
    );
    let text = manifest_text("plain");
    assert_eq!(text.matches(top).count(), 1);
    text.replacen(top, &deep, 1)
}

#[test]
fn a_manifest_nested_to_the_reader_s_limit_is_judged() {
    for (depth, judged_at) in [(json::MAX_DEPTH, true), (json::MAX_DEPTH + 1, false)] {
        let text = deep_manifest(depth);
        let digest = Value::String(Text::from(hexdigest(text.as_bytes())));
        let written = Written::new();
        let manifest = written.at("deep.json");
        fs::write(&manifest, &text).expect("the manifest is written");
        let mut args = vec![
            OsString::from("--profile"),
            OsString::from("host-pair"),
            OsString::from("--manifest"),
            manifest.clone().into_os_string(),
            OsString::from("--revision"),
            OsString::from(paired_revision()),
        ];
        for role in ["paired-owner", "paired-client"] {
            let forged = with_section(role, "manifest_sha256", digest.clone());
            let name = format!("{role}.json");
            args.push(written_receipt(&written, &name, &json::text(&forged)));
        }
        let calls = RefCell::new(Vec::new());
        let judged = run_judge(&args, answered("plain", &calls), "", &Cell::new(0));
        let refused = "malformed hardware manifest: the bytes are no JSON document: nesting deeper than the reader takes at byte 34142";
        let line = if judged_at {
            "host-pair: credited on platform row x86_64-nitro-ebs\n".to_owned()
        } else {
            format!("rejected input: {refused}\n")
        };
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (if judged_at { 0 } else { 2 }, line.as_str(), ""),
            "{depth}"
        );
        assert_eq!(calls.borrow().len(), usize::from(judged_at), "{depth}");
        let stopped = with_section("stopped-owner", "manifest_sha256", digest);
        let expected = member(launch_row("the launched identity"), "expected");
        let calls = RefCell::new(Vec::new());
        let launched = judge_launch(&manifest, &stopped, expected, answered("plain", &calls));
        let launched = launched.map_err(|error| error.to_string());
        let want = if judged_at {
            Ok(Vec::new())
        } else {
            Err(refused.to_owned())
        };
        assert_eq!(launched, want, "{depth}");
        assert_eq!(calls.borrow().len(), usize::from(judged_at), "{depth}");
    }
}

#[test]
fn a_receipt_integer_of_the_reader_s_digit_limit_is_judged() {
    let owner = json::text(receipt("paired-owner"));
    let inner = owner.strip_prefix('{').expect("the receipt is an object");
    for (digits, code) in [
        (json::MAX_INTEGER_DIGITS, 0),
        (json::MAX_INTEGER_DIGITS + 1, 2),
    ] {
        let text = format!("{{\"big\":{},{inner}", "1".repeat(digits));
        let mut written = Written::new();
        let path = written_receipt(&written, "big.json", &text);
        let line = match code {
            0 => "host-pair: credited on platform row x86_64-nitro-ebs\n".to_owned(),
            _ => format!(
                "rejected input: the receipt {} is no JSON document: an integer of more digits than the reader takes at byte 7\n",
                Text::from_os(&path).repr()
            ),
        };
        let args = credited_args(&mut written, path);
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (code, line.as_str(), ""),
            "{digits}"
        );
    }
}

#[test]
fn a_credited_line_that_holds_a_lone_surrogate_is_rejected_input() {
    let mut byte = OsString::from("spdk-volume-");
    byte.push(OsStr::from_bytes(b"\xff"));
    for (profile, escaped, code, line) in [
        (
            OsString::from("spdk-volume-gone"),
            "spdk-volume-gone",
            0,
            "spdk-volume-gone: credited on platform row x86_64-nitro-ebs\n",
        ),
        (
            byte,
            "spdk-volume-\\udcff",
            2,
            "rejected input: the judgment's line holds a lone surrogate\n",
        ),
    ] {
        let text = renamed("spdk-volume-stop", escaped);
        let digest = Value::String(Text::from(hexdigest(text.as_bytes())));
        let named = Value::String(Text::from_os(&profile));
        let mut forged = with_section("stopped-owner", "manifest_sha256", digest);
        let Value::Object(top) = &mut forged else {
            panic!("the receipt is an object");
        };
        let Some(Value::Object(section)) = top.get_mut("hardware") else {
            panic!("the receipt holds its section");
        };
        section.insert("profile", named);
        let revision = string(member(section, "revision")).to_owned();
        let written = Written::new();
        let manifest = written.at("renamed.json");
        fs::write(&manifest, &text).expect("the manifest is written");
        let receipt = written_receipt(&written, "renamed-owner.json", &json::text(&ended(&forged)));
        let args = [
            OsString::from("--profile"),
            profile,
            OsString::from("--manifest"),
            manifest.into_os_string(),
            OsString::from("--revision"),
            OsString::from(revision),
            receipt,
        ];
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (code, line, ""),
            "{escaped}"
        );
    }
    let surrogate = Text::from_code_points([0xd800]).expect("a code point");
    let refusing = |_: &Value| Err(Error::Refused(surrogate));
    let mut written = Written::new();
    let args = credited_args(&mut written, OsString::from("unread.json"));
    let judged = run_judge(&args, refusing, "", &Cell::new(0));
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (2, "rejected input: \\ud800\n", "")
    );
}

fn revision_of(name: &str) -> &'static str {
    string(member(
        object(member(object(receipt(name)), "hardware")),
        "revision",
    ))
}

/// The paired set, the killed set, whose first owner's exit event carries the status -9, and the
/// paired set behind `--` each credit once every receipt stands in a run directory of its own with
/// its run's files beside it, as the lane lays a role's run. The killed set's two owners record one
/// case id, so their transcripts carry one name in two run directories. With the first owner's exit
/// event retold as an exit of 0 the judge refuses that owner by both values, and with the second
/// owner's standard error transcript gone it refuses that owner by that path while the first owner
/// keeps the transcript of the same name. Laid in one directory, the three receipts of the killed
/// set stand beside one pair of transcripts for the two owners, the first owner's, with both
/// owners' recorded exit events in the log: the judge turns the second owner's claim of that pair
/// back. A judge that opens a pair for each receipt refuses the second owner as well, by the
/// recount of the first owner's transcripts, so the case tells that judge by its reason and by
/// no credit.
#[test]
fn a_whole_set_credits_with_the_files_of_each_run_beside_its_receipt() {
    let paired = ["@run:paired-owner", "@run:paired-client"];
    let killed = [
        "@run:killed-client-a",
        "@run:killed-owner-a",
        "@run:killed-owner-b",
    ];
    let pair = ("host-pair", "@manifest:plain", paired_revision());
    let kill = (
        "host-pair-two-owners-sigkill",
        "@manifest:killed",
        revision_of("killed-owner-a"),
    );
    type Set = (&'static str, &'static str, &'static str);
    let set =
        |written: &mut Written, of: Set, lead: Option<&'static str>, receipts: &[&'static str]| {
            let (profile, manifest, revision) = of;
            let options = ["--profile", profile, "--manifest", manifest];
            let words = options.into_iter().chain(["--revision", revision]);
            let words = words.chain(lead).chain(receipts.iter().copied());
            words
                .map(|token| written.token(token))
                .collect::<Vec<OsString>>()
        };
    let judged = |args: &[OsString]| run_judge(args, |_: &Value| Ok(()), "", &Cell::new(0));
    for (of, lead, receipts) in [
        (pair, None, &paired[..]),
        (kill, None, &killed[..]),
        (pair, Some("--"), &paired[..]),
    ] {
        let mut written = Written::new();
        let judged = judged(&set(&mut written, of, lead, receipts));
        let line = format!("{}: credited on platform row x86_64-nitro-ebs\n", of.0);
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (0, line.as_str(), ""),
            "{} behind {lead:?}",
            of.0
        );
    }
    let mut written = Written::new();
    let args = set(&mut written, kill, None, &killed);
    let holder = &resolved(&written.holder.0);
    let section = |name: &str| object(member(object(receipt(name)), "hardware"));
    let case = |name: &str| {
        string(member(
            object(&array(member(section(name), "cases"))[0]),
            "id",
        ))
    };
    let refused = |role: &str, defect: String| {
        let judged = judged(&args);
        let reason = uncredited(role, case("killed-owner-a"), &defect);
        let line = format!("host-pair-two-owners-sigkill: not credited: {reason}\n");
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (1, line.as_str(), ""),
            "{role}"
        );
    };
    assert_eq!(case("killed-owner-a"), case("killed-owner-b"));
    let episode = string(member(section("killed-owner-a"), "episode"));
    let log = holder.join("observer").join(format!("{episode}.jsonl"));
    let whole = planted_log(&log);
    let killed_exit =
        |line: &&str| line.contains(r#""role": "owner-a""#) && line.contains(r#""kind": "exit""#);
    let killed_exit = whole
        .lines()
        .find(killed_exit)
        .expect("the first owner's exit event");
    let survived = killed_exit.replacen(r#""status": -9"#, r#""status": 0"#, 1);
    assert_ne!(survived, killed_exit, "the planted event records -9");
    fs::write(&log, whole.replacen(killed_exit, &survived, 1)).expect("the log is written");
    refused(
        "owner-a",
        "exited -9 by its receipt and 0 by its exit event".to_owned(),
    );
    fs::write(&log, whole).expect("the log is written");
    let transcript = format!("{}.stderr", case("killed-owner-b").replace("::", "-"));
    let lost = holder.join("killed-owner-b").join(&transcript);
    fs::remove_file(&lost).expect("the planted transcript stood");
    assert!(holder.join("killed-owner-a").join(&transcript).is_file());
    let lost = shown(&lost);
    refused(
        "owner-b",
        format!("has no standard error transcript at {lost}: {GONE}"),
    );
    let mut flat = Written::new();
    let flattened = [
        "@receipt:killed-client-a",
        "@receipt:killed-owner-a",
        "@receipt:killed-owner-b",
    ];
    let args = set(&mut flat, kill, None, &flattened);
    transcripts(&flat.scratch.0, receipt("killed-owner-a"));
    let run = resolved(&flat.scratch.0);
    let log = planted_log(&run.join(format!("../observer/{episode}.jsonl")));
    for role in ["owner-a", "owner-b"] {
        let ended = format!(r#""role": "{role}""#);
        assert!(log.lines().any(|line| line.contains(&ended)), "{role}");
    }
    let stem = case("killed-owner-b").replace("::", "-");
    for extension in ["stdout", "stderr"] {
        assert!(run.join(format!("{stem}.{extension}")).is_file());
    }
    let judged = judged(&args);
    let at = shown(&run);
    let defect = format!(
        "has no transcripts of its own: a case judged ahead of it claims the stem '{stem}' in {at}"
    );
    let reason = uncredited("owner-b", case("killed-owner-b"), &defect);
    let line = format!("host-pair-two-owners-sigkill: not credited: {reason}\n");
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (1, line.as_str(), ""),
        "two owners beside one pair of transcripts"
    );
}

const OWNER_CASE: &str = "net::host_pair_tests::the_owner_serves_the_volume";
const CLIENT_CASE: &str = "net::host_pair_tests::the_client_fetches_the_volume";
const OWNER_STDOUT: &str = "net-host_pair_tests-the_owner_serves_the_volume.stdout";
const OWNER_STDERR: &str = "net-host_pair_tests-the_owner_serves_the_volume.stderr";
const GONE: &str = "No such file or directory (os error 2)";

fn uncredited(role: &str, case: &str, defect: &str) -> String {
    format!("role {role} uncredited by its run's files: {case} {defect}")
}

/// A path as the judge's line writes it: by [`Text::repr`], which chooses the quotes and escapes a
/// backslash and a byte that is no UTF-8.
fn shown(path: &Path) -> String {
    Text::from_os(path.as_os_str()).repr()
}

/// `path` behind every link, as the judge resolves the place of a receipt it reads: the judge's
/// line names a run's files from there, also where the scratch root itself stands behind a link.
fn resolved(path: &Path) -> PathBuf {
    fs::canonicalize(path).expect("the scratch path resolves")
}

/// The judge's line for the credited profile of the stopped owner.
const STOPPED_CREDITED: &str = "spdk-volume-stop: credited on platform row x86_64-nitro-ebs\n";

/// The judge's arguments for the stopped owner's profile over `receipt`, which is written with the
/// exit events [`ended`] gives its cases and with its run's files.
fn stopped_args(written: &mut Written, receipt: &Value) -> Vec<OsString> {
    let words = [
        "--profile",
        "spdk-volume-stop",
        "--manifest",
        "@manifest:plain",
    ];
    let revision = ["--revision", revision_of("stopped-owner")];
    let words = words.into_iter().chain(revision);
    let mut args: Vec<OsString> = words.map(|token| written.token(token)).collect();
    args.push(written_receipt(
        written,
        "owner.json",
        &json::text(&ended(receipt)),
    ));
    args
}

/// `rejudged` holds the judge to the line `credited` over `args`, applies `change` to the run
/// directory of `written` and to the observer's log of `episode` beside it, and judges the same
/// arguments again. It returns that judgment with both paths as the judge joins them.
fn rejudged(
    written: &Written,
    args: &[OsString],
    credited: &str,
    episode: &str,
    change: impl FnOnce(&Path, &Path),
) -> (Run, PathBuf, PathBuf) {
    let run = resolved(&written.scratch.0);
    let log = run.join(format!("../observer/{episode}.jsonl"));
    let judged = run_judge(args, |_: &Value| Ok(()), "", &Cell::new(0));
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (0, credited, "")
    );
    change(&run, &log);
    let judged = run_judge(args, |_: &Value| Ok(()), "", &Cell::new(0));
    (judged, run, log)
}

/// `paired` is [`rejudged`] over the paired receipts, written with their run's files.
fn paired(change: impl FnOnce(&Path, &Path)) -> (Run, PathBuf, PathBuf) {
    paired_in(Written::new(), change)
}

/// `paired_in` is [`paired`] in the scratch directory of `written`.
fn paired_in(mut written: Written, change: impl FnOnce(&Path, &Path)) -> (Run, PathBuf, PathBuf) {
    let owner = written.token("@receipt:paired-owner");
    let args = credited_args(&mut written, owner);
    rejudged(&written, &args, CREDITED, "e1", change)
}

/// `refuses` holds the judge's line behind `change`, by [`paired`], to `reasons`, which is given
/// the run directory and the log as the judge joins them. `what` names the change in a failure.
fn refuses(
    what: &str,
    change: impl FnOnce(&Path, &Path),
    reasons: impl FnOnce(&Path, &Path) -> Vec<String>,
) {
    let (judged, run, log) = paired(change);
    let reasons = reasons(&run, &log).join("; ");
    let line = format!("host-pair: not credited: {reasons}\n");
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (1, line.as_str(), ""),
        "{what}"
    );
}

fn planted_log(log: &Path) -> String {
    fs::read_to_string(log).expect("the planted log reads")
}

/// The first exit event of `events` that the owner's role wrote: its case's.
fn owner_exit(events: &str) -> &str {
    let owned =
        |line: &&str| line.contains(r#""role": "owner""#) && line.contains(r#""kind": "exit""#);
    events.lines().find(owned).expect("the owner's exit event")
}

/// The lines of `events` that the owner's role wrote, each with its line feed: its case's
/// events and the role's `end` event.
fn owner_lines(events: &str) -> String {
    let owned = |line: &&str| line.contains(r#""role": "owner""#);
    let lines = events.lines().filter(owned);
    lines.map(|line| format!("{line}\n")).collect()
}

/// Each change of one file behind the run leaves the paired profile uncredited with the first
/// defect of each receipt that reads the file. A transcript that is gone, is a FIFO or is a
/// directory names the owner's case and the transcript, ahead of the log where both are gone. A log
/// that is gone, is a directory, holds a line that is no JSON, holds two JSON documents on one line
/// with U+001C between them, which a split by Python's `splitlines` reads as two lines, holds an
/// event that states its status twice, whichever of the two the receipt records, or holds a byte
/// that is no UTF-8, which a lossy decoder reads as a string's character, names the first case of
/// both roles, which share the log. A log without the owner's exit event, one whose event of the
/// owner's case is of another kind, episode, profile or role, and one with a second exit event of
/// another status, ahead of the first or behind it, or of no status name the owner's case. So does
/// a receipt whose case records no exit event of its own beside a log that holds one of its status,
/// and a log whose event of the case and status is another run's, here one from another host. So
/// does a transcript that says otherwise than the receipt: one cut to nothing, whose summary the
/// receipt still records; one whose summary line reports a failure; one that lacks a witness the
/// manifest declares; one that holds a declared witness twice, which a judge that asks for each
/// witness once or oftener credits; one whose standard error prints a summary line behind the
/// recorded one, which a judge that reads the summary from standard output alone credits and one
/// that joins standard error first names in the other order; and, on Linux, one whose read fails,
/// laid as a link to the process's own memory file, which is a regular file by its status and
/// gives an error to a read at its start. A judge that opens a transcript and does not read it
/// credits each of these. A
/// transcript that stays a regular file and does not open names the open's error, where the
/// process is one that a file's mode holds off: the judge opens a transcript and does not read its
/// entry's kind alone. A line that is no JSON, and a second exit event of the owner's case with
/// another status, are each refused as well as the log's last line with no line feed behind it,
/// every planted line whole ahead of it, by the reason of the same line with one: a judge that
/// drops a last line that no line feed ends credits both.
#[test]
fn a_run_file_that_is_gone_or_says_otherwise_leaves_its_receipt_uncredited() {
    let owner = |defect: String| vec![uncredited("owner", OWNER_CASE, &defect)];
    let both = |defect: String| {
        let client = uncredited("client", CLIENT_CASE, &defect);
        vec![uncredited("owner", OWNER_CASE, &defect), client]
    };
    let absent = |log: &Path| {
        let log = shown(log);
        owner(format!("has no exit event in the observer's log {log}"))
    };
    let unread = |log: &Path, cause: &str| {
        let log = shown(log);
        format!("has no exit event: the observer's log {log} cannot be read: {cause}")
    };
    let no_transcript = |stream: &str, at: PathBuf, cause: &str| {
        let at = shown(&at);
        format!("has no standard {stream} transcript at {at}: {cause}")
    };
    let no_stdout =
        |run: &Path, cause: &str| no_transcript("output", run.join(OWNER_STDOUT), cause);
    let gone = |path: PathBuf| fs::remove_file(path).expect("the planted file stood");
    refuses(
        "the standard output transcript is gone",
        |run, _| gone(run.join(OWNER_STDOUT)),
        |run, _| owner(no_stdout(run, GONE)),
    );
    refuses(
        "a FIFO stands for the standard output transcript",
        |run, _| {
            gone(run.join(OWNER_STDOUT));
            crate::control_text::roots_tests::fifo(&run.join(OWNER_STDOUT));
        },
        |run, _| owner(no_stdout(run, "the entry is no regular file")),
    );
    refuses(
        "a directory stands for the standard error transcript",
        |run, _| {
            gone(run.join(OWNER_STDERR));
            fs::create_dir(run.join(OWNER_STDERR)).expect("a directory takes its place");
        },
        |run, _| {
            let at = run.join(OWNER_STDERR);
            owner(no_transcript("error", at, "the entry is no regular file"))
        },
    );
    refuses(
        "the standard output transcript and the log are gone",
        |run, log| {
            gone(run.join(OWNER_STDOUT));
            gone(log.to_owned());
        },
        |run, log| {
            let client = uncredited("client", CLIENT_CASE, &unread(log, GONE));
            vec![
                uncredited("owner", OWNER_CASE, &no_stdout(run, GONE)),
                client,
            ]
        },
    );
    refuses(
        "the log is gone",
        |_, log| gone(log.to_owned()),
        |_, log| both(unread(log, GONE)),
    );
    refuses(
        "the log holds a line that is no JSON",
        |_, log| fs::write(log, planted_log(log) + "{\n").expect("the log is written"),
        |_, log| both(unread(log, "expected a key at byte 1")),
    );
    refuses(
        "the log's last line is no JSON and no line feed ends it",
        |_, log| {
            let events = planted_log(log);
            assert!(events.ends_with('\n'), "a line feed ends each planted line");
            fs::write(log, events + "{").expect("the log is written");
        },
        |_, log| both(unread(log, "expected a key at byte 1")),
    );
    refuses(
        "the log holds two JSON documents on one line with U+001C between them",
        |_, log| fs::write(log, planted_log(log) + "{}\u{1c}{}\n").expect("the log is written"),
        |_, log| both(unread(log, "text after the value at byte 2")),
    );
    for (statuses, what) in [
        (r#""status": 1, "status": 0"#, "the receipt's status last"),
        (r#""status": 0, "status": 1"#, "the receipt's status first"),
    ] {
        refuses(
            &format!("the owner's event states its status twice, {what}"),
            |_, log| {
                let events = planted_log(log);
                let exit = owner_exit(&events);
                let twice = exit.replacen(r#""status": 0"#, statuses, 1);
                assert_ne!(twice, exit, "the planted event records the status 0");
                fs::write(log, events.replacen(exit, &twice, 1)).expect("the log is written");
            },
            |_, log| both(unread(log, "repeated member status")),
        );
    }
    let invalid = Cell::new(0);
    refuses(
        "the log holds a byte that is no UTF-8 inside a string of a line of its own",
        |_, log| {
            let mut bytes = fs::read(log).expect("the planted log reads");
            invalid.set(bytes.len() + r#"{"note": ""#.len());
            bytes.extend_from_slice(b"{\"note\": \"\xff\"}\n");
            fs::write(log, bytes).expect("the log is written");
        },
        |_, log| {
            let at = invalid.get();
            both(unread(
                log,
                &format!("invalid utf-8 sequence of 1 bytes from index {at}"),
            ))
        },
    );
    refuses(
        "a directory stands for the log",
        |_, log| {
            gone(log.to_owned());
            fs::create_dir(log).expect("a directory takes its place");
        },
        |_, log| both(unread(log, "the entry is no regular file")),
    );
    refuses(
        "the log lacks the owner's exit event",
        |_, log| {
            let events = planted_log(log);
            let exit = format!("{}\n", owner_exit(&events));
            fs::write(log, events.replacen(&exit, "", 1)).expect("the log is written");
        },
        |_, log| absent(log),
    );
    for (member, recorded, other) in [
        ("kind", "exit", "end"),
        ("episode", "e1", "e2"),
        ("profile", "host-pair", "host-pear"),
        ("role", "owner", "owner-b"),
    ] {
        refuses(
            &format!("the owner's event is of another {member}"),
            |_, log| {
                let from = format!(r#""{member}": "{recorded}""#);
                let events = planted_log(log);
                let exit = owner_exit(&events);
                let changed = exit.replacen(&from, &format!(r#""{member}": "{other}""#), 1);
                assert_ne!(changed, exit, "the planted event holds its {member}");
                fs::write(log, events.replacen(exit, &changed, 1)).expect("the log is written");
            },
            |_, log| absent(log),
        );
    }
    for ahead in [false, true] {
        refuses(
            &format!("a second exit event of another status, ahead of the first: {ahead}"),
            |_, log| {
                let events = planted_log(log);
                let second = owner_exit(&events).replacen(r#""status": 0"#, r#""status": 1"#, 1);
                assert_ne!(second, owner_exit(&events), "the planted event records 0");
                let both = match ahead {
                    true => format!("{second}\n{events}"),
                    false => format!("{events}{second}\n"),
                };
                fs::write(log, both).expect("the log is written");
            },
            |_, _| owner("exited 0 by its receipt and 1 by its exit event".to_owned()),
        );
    }
    refuses(
        "a second exit event of another status as the log's last line, with no line feed",
        |_, log| {
            let events = planted_log(log);
            let second = owner_exit(&events).replacen(r#""status": 0"#, r#""status": 1"#, 1);
            assert_ne!(second, owner_exit(&events), "the planted event records 0");
            assert!(events.ends_with('\n'), "a line feed ends each planted line");
            fs::write(log, format!("{events}{second}")).expect("the log is written");
        },
        |_, _| owner("exited 0 by its receipt and 1 by its exit event".to_owned()),
    );
    refuses(
        "a second exit event with no status",
        |_, log| {
            let events = planted_log(log);
            let second = owner_exit(&events).replacen(r#", "status": 0"#, "", 1);
            assert_ne!(
                second,
                owner_exit(&events),
                "the planted event ends with its status"
            );
            fs::write(log, format!("{events}{second}\n")).expect("the log is written");
        },
        |_, _| owner("exited 0 by its receipt and None by its exit event".to_owned()),
    );
    refuses(
        "the owner's receipt records no exit event, beside a log that holds one of its status",
        |run, _| {
            let mut unended = receipt("paired-owner").clone();
            for case in cases_mut(&mut unended) {
                let Value::Object(case) = case else { continue };
                case.insert("end", Value::Null);
            }
            let path = run.join("receipt-paired-owner.json");
            fs::write(path, json::text(&unended)).expect("the receipt is written");
        },
        |_, _| owner("records no exit event of its run: its end is None".to_owned()),
    );
    refuses(
        "the log holds an exit event of the owner's case and status from another host",
        |_, log| {
            let events = planted_log(log);
            let exit = owner_exit(&events);
            let other = exit.replacen(r#""host": "node.recorded""#, r#""host": "node.other""#, 1);
            assert_ne!(other, exit, "the recorded event names its host");
            fs::write(log, events.replacen(exit, &other, 1)).expect("the log is written");
        },
        |_, log| {
            let log = shown(log);
            owner(format!(
                "records an exit event that is not in the observer's log {log}"
            ))
        },
    );
    let section = object(member(object(receipt("paired-owner")), "hardware"));
    let recorded = object(&array(member(section, "cases"))[0]);
    let passed = string(&array(member(recorded, "summary"))[0]);
    assert!(passed.starts_with("test result: ok. 1 passed; 0 failed;"));
    refuses(
        "the standard output transcript is cut to nothing",
        |run, _| fs::write(run.join(OWNER_STDOUT), "").expect("the transcript is written"),
        |_, _| {
            owner(format!(
                "records the summary ['{passed}'] where its transcripts print []"
            ))
        },
    );
    let failed = passed.replacen("ok. 1 passed; 0 failed;", "FAILED. 0 passed; 1 failed;", 1);
    refuses(
        "the standard output transcript's summary line reports a failure",
        |run, _| {
            fs::write(run.join(OWNER_STDOUT), format!("{failed}\n"))
                .expect("the transcript is written");
        },
        |_, _| {
            owner(format!(
                "records the summary ['{passed}'] where its transcripts print ['{failed}']"
            ))
        },
    );
    let witness = "owner serving until";
    refuses(
        "the standard error transcript lacks one declared witness",
        |run, _| {
            let stderr = run.join(OWNER_STDERR);
            let whole = fs::read_to_string(&stderr).expect("the planted transcript reads");
            let without = whole.replacen(&format!("{witness}\n"), "", 1);
            assert_ne!(without, whole, "the planted transcript holds the witness");
            fs::write(stderr, without).expect("the transcript is written");
        },
        |_, _| {
            owner(format!(
                "records 1 of the witness '{witness}' where its transcripts hold 0"
            ))
        },
    );
    refuses(
        "the standard error transcript holds a declared witness twice",
        |run, _| {
            let stderr = run.join(OWNER_STDERR);
            let whole = fs::read_to_string(&stderr).expect("the planted transcript reads");
            assert!(whole.contains(&format!("{witness}\n")), "{whole}");
            fs::write(stderr, format!("{whole}{witness}\n")).expect("the transcript is written");
        },
        |_, _| {
            owner(format!(
                "records 1 of the witness '{witness}' where its transcripts hold 2"
            ))
        },
    );
    refuses(
        "the standard error transcript prints a summary line behind the recorded one",
        |run, _| {
            let stderr = run.join(OWNER_STDERR);
            let whole = fs::read_to_string(&stderr).expect("the planted transcript reads");
            fs::write(stderr, format!("{whole}{failed}\n")).expect("the transcript is written");
        },
        |_, _| {
            owner(format!(
                "records the summary ['{passed}'] where its transcripts print ['{passed}', \
                 '{failed}']"
            ))
        },
    );
    if cfg!(target_os = "linux") {
        refuses(
            "the standard error transcript opens as a regular file and its read fails",
            |run, _| {
                gone(run.join(OWNER_STDERR));
                std::os::unix::fs::symlink("/proc/self/mem", run.join(OWNER_STDERR))
                    .expect("the link is made");
            },
            |run, _| {
                let at = shown(&run.join(OWNER_STDERR));
                owner(format!(
                    "has a standard error transcript at {at} that cannot be read: Input/output \
                     error (os error 5)"
                ))
            },
        );
    }
    let mut opens = false;
    let (judged, run, _) = paired(|run, _| {
        let transcript = run.join(OWNER_STDOUT);
        fs::set_permissions(&transcript, fs::Permissions::from_mode(0o000))
            .expect("the mode is set");
        let kept = fs::metadata(&transcript).expect("the entry's status reads");
        assert!(kept.is_file(), "the transcript stays a regular file");
        opens = fs::File::open(&transcript).is_ok();
    });
    if !opens {
        let reasons = owner(no_stdout(&run, "Permission denied (os error 13)"));
        let line = format!("host-pair: not credited: {}\n", reasons.join("; "));
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (1, line.as_str(), ""),
            "the standard output transcript does not open"
        );
    }
}

/// `value` with every member `key` of every object in it replaced by what `told` gives for it.
fn retold(value: &Value, key: &str, told: &dyn Fn(&Value) -> Value) -> Value {
    match value {
        Value::Object(members) => {
            let mut retold_members = Object::new();
            for (name, member) in members.iter() {
                let member = match name.as_bytes() == key.as_bytes() {
                    true => told(member),
                    false => retold(member, key, told),
                };
                retold_members.insert(name.clone(), member);
            }
            Value::Object(retold_members)
        }
        Value::Array(items) => {
            let items = items.iter().map(|item| retold(item, key, told));
            Value::Array(items.collect())
        }
        other => other.clone(),
    }
}

/// `value` with every member `episode` of every object in it set to `episode`: a receipt retold
/// under another episode, in its section, in each event it records and in each case's exit event.
fn of_episode(value: &Value, episode: &str) -> Value {
    retold(value, "episode", &|_| Value::String(Text::from(episode)))
}

/// `value` with every member `monotonic_ns` of every object in it one second later: a receipt as
/// a second run of the same course leaves it, each event it records at another reading of the
/// clock and every other member as it was, the diagnostic wall reading among them, which the
/// fixture keeps.
fn a_second_later(value: &Value) -> Value {
    later_by(value, 1_000_000_000)
}

/// `value` with every member `monotonic_ns` of every object in it `nanoseconds` later.
fn later_by(value: &Value, nanoseconds: u64) -> Value {
    retold(value, "monotonic_ns", &|reading| {
        let reading: u64 = json::text(reading).parse().expect("a reading is a count");
        Value::Integer((reading + nanoseconds).into())
    })
}

/// Two runs of the owner under one artifacts directory, each receipt `receipt.json` of a run
/// directory of its own with its run's files: one of the episode `e1`, and one of the episode `e2`
/// beside the client's of `e2`. `linked_runs` returns the scratch, the judge's arguments ahead of
/// the receipts, and the three receipts' paths in that order, behind every link.
fn linked_runs() -> (Written, Vec<OsString>, [PathBuf; 3]) {
    let mut written = Written::new();
    let words = ["--profile", "host-pair", "--manifest", "@manifest:plain"];
    let mut head: Vec<OsString> = words
        .into_iter()
        .map(|token| written.token(token))
        .collect();
    head.extend([OsString::from("--revision"), paired_revision().into()]);
    let holder = resolved(&written.holder.0);
    let run = |name: &str, receipt: &Value| {
        let run = holder.join(name);
        fs::create_dir(&run).expect("the run directory is made");
        laid(&run, "receipt.json", receipt)
    };
    let receipts = [
        run("first-owner", receipt("paired-owner")),
        run("owner", &of_episode(receipt("paired-owner"), "e2")),
        run("client", &of_episode(receipt("paired-client"), "e2")),
    ];
    (written, head, receipts)
}

/// The judge's code, line and standard error over `head` and the receipt paths `receipts`.
fn judged_over<const N: usize>(head: &[OsString], receipts: [&Path; N]) -> (u8, String, String) {
    let receipts = receipts.map(|path| path.as_os_str().to_owned());
    let args: Vec<OsString> = head.iter().cloned().chain(receipts).collect();
    let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
    (judged.code, judged.out, judged.err)
}

fn link(at: PathBuf, to: &Path) -> PathBuf {
    std::os::unix::fs::symlink(to, &at).expect("the link is made");
    at
}

/// A directory of links to the receipts of whole runs holds no transcript and has no observer
/// directory beside it, and the judge credits the profile through it: each receipt's own directory
/// is the directory of its file behind the link. A judge that reads the files beside the link
/// refuses there.
#[test]
fn a_directory_of_links_to_the_receipts_of_whole_runs_credits() {
    let (_written, head, [_, owner, client]) = linked_runs();
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(judged_over(&head, [&owner, &client]), credited);
    let links = Scratch::new("hardware-lane-judge-links");
    let owner = link(links.0.join("owner.json"), &owner);
    let client = link(links.0.join("client.json"), &client);
    assert_eq!(judged_over(&head, [&owner, &client]), credited);
}

/// With the second owner's standard output transcript gone the judge refuses that owner by the
/// transcript's place in its own run directory, by the receipt's own path and alike by a link to it
/// in the first owner's run directory, where a transcript of the same name stands and the log of
/// the second episode is found from as well. A judge that reads the files beside the link credits
/// there.
#[test]
fn a_link_beside_another_run_s_files_is_held_to_the_receipt_s_own_run() {
    let (_written, head, [first, owner, client]) = linked_runs();
    let lost = owner.with_file_name(OWNER_STDOUT);
    fs::remove_file(&lost).expect("the planted transcript stood");
    let at = shown(&lost);
    let defect = format!("has no standard output transcript at {at}: {GONE}");
    let reason = uncredited("owner", OWNER_CASE, &defect);
    let refused = (
        1,
        format!("host-pair: not credited: {reason}\n"),
        String::new(),
    );
    assert_eq!(judged_over(&head, [&owner, &client]), refused);
    assert!(first.with_file_name(OWNER_STDOUT).is_file());
    let beside = link(first.with_file_name("linked.json"), &owner);
    assert_eq!(judged_over(&head, [&beside, &client]), refused);
}

/// The judge's arguments for the paired profile ahead of the receipts, with the manifest written
/// into the scratch of `written`.
fn paired_head(written: &mut Written) -> Vec<OsString> {
    let words = ["--profile", "host-pair", "--manifest", "@manifest:plain"];
    let mut head: Vec<OsString> = words
        .into_iter()
        .map(|token| written.token(token))
        .collect();
    head.extend([OsString::from("--revision"), paired_revision().into()]);
    head
}

/// `lay_run` lays `receipt` as `receipt.json` of the run directory `name` under the artifacts
/// directory of `written`, with its run's files, and returns the receipt's path behind every link.
fn lay_run(written: &Written, name: &str, receipt: &Value) -> PathBuf {
    let run = resolved(&written.holder.0).join(name);
    fs::create_dir(&run).expect("the run directory is made");
    laid(&run, "receipt.json", receipt)
}

/// The paired set as its recorded run left it: the owner's receipt and the client's.
fn pair() -> [Value; 2] {
    ["paired-owner", "paired-client"].map(|name| receipt(name).clone())
}

/// The exit event the recorded case `case` holds under `end`, to change.
fn end_mut(case: &mut Value) -> &mut Object {
    let Value::Object(case) = case else {
        panic!("a recorded case is an object")
    };
    let Some(Value::Object(end)) = case.get_mut("end") else {
        panic!("the case records its exit event")
    };
    end
}

/// The line the observer's log holds for the event the first recorded case of `receipt` holds
/// under `key`.
fn event_line(receipt: &Value, key: &str) -> String {
    let section = object(member(object(receipt), "hardware"));
    let case = object(&array(member(section, "cases"))[0]);
    json::line_sorted(member(case, key))
}

/// `laid_once` lays one pair, an owner's receipt and a client's, under one artifacts directory, as
/// a run of the profile under the episode `e1` leaves it: each receipt `receipt.json` of a run
/// directory of its own with its run's files, and both roles' exit events and `end` events in that
/// directory's log. It returns the scratch, the judge's arguments ahead of the receipts, and the
/// owner's and
/// the client's receipt paths, behind every link.
fn laid_once([owner, client]: &[Value; 2]) -> (Written, Vec<OsString>, [PathBuf; 2]) {
    let mut written = Written::new();
    let head = paired_head(&mut written);
    let receipts = [
        lay_run(&written, "owner", owner),
        lay_run(&written, "client", client),
    ];
    (written, head, receipts)
}

/// `laid_twice` lays two pairs, each an owner's receipt and a client's, under two artifacts
/// directories, each pair as [`laid_once`] lays one. It returns the two scratches, the judge's
/// arguments ahead of the receipts, and each directory's owner's and client's receipt paths,
/// behind every link.
fn laid_twice(pairs: [[Value; 2]; 2]) -> ([Written; 2], Vec<OsString>, [[PathBuf; 2]; 2]) {
    let [(first, head, one), (second, _, other)] = pairs.each_ref().map(laid_once);
    ([first, second], head, [one, other])
}

/// `value` with none of the members `stamps` in an event it records, where an object that holds
/// an `ordinal` is an event: the section's `host` object stays.
fn unstamped(value: &Value, stamps: &[&str]) -> Value {
    match value {
        Value::Object(members) => {
            let event = members.get("ordinal").is_some();
            let stamp = |name: &Text| stamps.iter().any(|key| name.as_bytes() == key.as_bytes());
            let mut kept = Object::new();
            for (name, member) in members.iter() {
                if !(event && stamp(name)) {
                    kept.insert(name.clone(), unstamped(member, stamps));
                }
            }
            Value::Object(kept)
        }
        Value::Array(items) => {
            let items = items.iter().map(|item| unstamped(item, stamps));
            Value::Array(items.collect())
        }
        other => other.clone(),
    }
}

/// The observer's log of the episode `e1` as the judge joins its path from `receipt`.
fn log_beside(receipt: &Path) -> PathBuf {
    receipt.with_file_name("../observer/e1.jsonl")
}

/// The judge's reason for the receipt `receipt` of the role `role`, whose log does not hold the
/// exit event that the receipt of the role `other` records for `case`.
fn lacking(role: &str, receipt: &Path, other: &str, case: &str) -> String {
    let log = shown(&log_beside(receipt));
    format!(
        "role {role} uncredited by its run's files: the observer's log {log} does not hold the \
         exit event the receipt of role {other} records for {case}"
    )
}

/// The judge's reason for the receipt `receipt` of the role `role`, whose log holds, beside the
/// exit event that the receipt of the role `other` records for `case`, another exit event of that
/// role and case.
fn attempted(role: &str, receipt: &Path, other: &str, case: &str) -> String {
    let log = shown(&log_beside(receipt));
    format!(
        "role {role} uncredited by its run's files: the observer's log {log} holds more than one \
         attempt: an exit event of role {other} for {case} other than the one its receipt records"
    )
}

/// The judge's reason for the receipt `receipt` of the role `role`, whose log holds an
/// acknowledgement of the role `other` for `case` that is not the one the receipt of that role
/// records.
fn reacknowledged(role: &str, receipt: &Path, other: &str, case: &str) -> String {
    let log = shown(&log_beside(receipt));
    format!(
        "role {role} uncredited by its run's files: the observer's log {log} holds more than one \
         attempt: an acknowledgement of role {other} for {case} other than the one its receipt \
         records"
    )
}

/// A role that follows another acknowledges that role's readiness once, ahead of its case, so
/// one attempt of a case leaves one acknowledgement in the log. The paired set credits, and
/// still with the client's acknowledgement line written twice. With a second acknowledgement
/// of the client's case ahead of the recorded one, at another reading of the clock, as a
/// client that ended behind its acknowledgement and ahead of its start leaves it where its
/// replacement then runs whole, the pair is refused in both orders of the receipts, each by
/// the acknowledgement of the client's case that its receipt does not record. A judge that
/// keeps no acknowledgement of the log credits the pair: each role has one start event, one
/// exit event and one `end` event there. That second acknowledgement holds the recorded one's
/// ordinal, which no log of one observer gives two events. So the pair is laid once more with
/// the client's events one ordinal on, its acknowledgement at 4, and the log is given an
/// earlier acknowledgement of the client's case at 3, as the first attempt left it: the pair
/// is refused by the same reasons. A judge that compares an acknowledgement only with the
/// events under the recorded one's ordinal credits that log.
#[test]
fn a_log_that_holds_another_attempt_s_acknowledgement_credits_no_pair() {
    let (_written, head, [owner, client]) = laid_once(&pair());
    let credited = (0, CREDITED.to_owned(), String::new());
    let log = log_beside(&owner);
    let events = planted_log(&log);
    let ack = event_line(&pair()[1], "ack");
    let judged = |before: &str| {
        let told = events.replacen(&ack, &format!("{before}\n{ack}"), 1);
        assert_ne!(
            told, events,
            "the planted log holds the client's acknowledgement"
        );
        fs::write(&log, told).expect("the log is written");
        [
            judged_over(&head, [&owner, &client]),
            judged_over(&head, [&client, &owner]),
        ]
    };
    assert_eq!(
        judged(&ack),
        [credited.clone(), credited],
        "the acknowledgement's line stands twice"
    );
    let refused = refused_by(&[
        reacknowledged("client", &client, "client", CLIENT_CASE),
        reacknowledged("owner", &owner, "client", CLIENT_CASE),
    ]);
    assert_eq!(
        judged(&stamped_at(&ack, 1)),
        [refused.clone(), refused],
        "an acknowledgement of the client's case that its receipt does not record"
    );
    // A client that acknowledged at 3, ended ahead of its start, and whose replacement then
    // acknowledged at 4 and ran whole: each event the client records stands one ordinal on.
    let [owner, client] = pair();
    let retried = retold(&client, "ordinal", &|ordinal| {
        let ordinal: u64 = json::text(ordinal).parse().expect("an ordinal is a count");
        Value::Integer((ordinal + 1).into())
    });
    let (_written, head, [owner, client]) = laid_once(&[owner, retried.clone()]);
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        credited,
        "the client's events one ordinal on"
    );
    let log = log_beside(&owner);
    let events = planted_log(&log);
    let recorded = event_line(&retried, "ack");
    let first = stamped_at(&ack, 1);
    let ordinal = |line: &str| json::text(member(object(&parsed(line)), "ordinal"));
    assert_eq!(
        [ordinal(&first), ordinal(&recorded)],
        ["3", "4"],
        "the first acknowledgement and the recorded one"
    );
    let told = events.replacen(&recorded, &format!("{first}\n{recorded}"), 1);
    assert_ne!(told, events, "the log holds the recorded acknowledgement");
    fs::write(&log, told).expect("the log is written");
    let refused = refused_by(&[
        reacknowledged("client", &client, "client", CLIENT_CASE),
        reacknowledged("owner", &owner, "client", CLIENT_CASE),
    ]);
    assert_eq!(
        [
            judged_over(&head, [&owner, &client]),
            judged_over(&head, [&client, &owner]),
        ],
        [refused.clone(), refused],
        "an earlier acknowledgement of the client's case under an ordinal of its own"
    );
}

/// The order judge walks a profile's chains over the events the receipts record, by their
/// ordinals. The judge's reads hold those events to the log: each stands there, equal in every
/// member, within its case's run, and the log holds the events the receipts record in the order
/// of their ordinals. The paired set credits: its profile asks for the client's `pressure`
/// ahead of its `healed`. With the `healed` line gone from the log, the receipts and the
/// transcripts as the run left them, the client is refused by its own files: the log does not
/// hold the event within the case's run. With the two lines in the other order in the log,
/// each receipt is refused by its log, which holds the recorded events in another order than
/// their ordinals. A judge that reads the two events from the receipts alone credits both.
/// With the owner's readiness and the client's acknowledgement of it traded in the log, each
/// role's own events in their order, each receipt is refused by the readiness, which stands
/// behind an event of a higher ordinal: a judge that holds the order of each role's events
/// apart credits that log. With the readiness alone gone from the log the owner is refused by
/// its own files, and with the acknowledgement alone gone each receipt is refused by the log,
/// which does not hold it: a judge that holds no readiness to the log credits the first, and
/// one that asks a log only for no other acknowledgement credits the second. And with the
/// client's exit event under the ordinal of the owner's, in the receipt and in the log
/// alike, each receipt is refused by the event that stands behind another of its ordinal: a
/// judge that takes two events of two roles under one ordinal credits the pair.
#[test]
fn the_events_a_chain_is_walked_over_stand_in_the_log_in_the_order_of_their_ordinals() {
    let (_written, head, [owner, client]) = laid_once(&pair());
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(judged_over(&head, [&owner, &client]), credited);
    let log = log_beside(&owner);
    let events = planted_log(&log);
    let line = |name: &str| {
        let named = format!(r#""name": "{name}""#);
        let found = events.lines().find(|line| line.contains(&named));
        found.expect("the log holds the observation").to_owned()
    };
    let (pressure, healed) = (line("pressure"), line("healed"));
    let without = events.replacen(&format!("{healed}\n"), "", 1);
    fs::write(&log, without).expect("the log is written");
    let lost = format!(
        "records the event 'healed' that the observer's log {} does not hold between the case's \
         start event and its exit event",
        shown(&log_beside(&client))
    );
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        refused_by(&[uncredited("client", CLIENT_CASE, &lost)]),
        "the healed line is gone from the log"
    );
    let ordered = format!("{pressure}\n{healed}\n");
    let swapped = events.replacen(&ordered, &format!("{healed}\n{pressure}\n"), 1);
    assert_ne!(swapped, events, "the two lines stand one behind the other");
    fs::write(&log, swapped).expect("the log is written");
    let disordered = |role: &str, receipt: &Path| {
        format!(
            "role {role} uncredited by its run's files: the observer's log {} holds the events \
             the receipts record in another order than their ordinals: the event 'pressure' of \
             role client for {CLIENT_CASE} stands behind an event of a higher ordinal",
            shown(&log_beside(receipt))
        )
    };
    let refused = refused_by(&[disordered("client", &client), disordered("owner", &owner)]);
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        refused,
        "the two lines in the other order"
    );
    assert_eq!(
        judged_over(&head, [&client, &owner]),
        refused,
        "the client's receipt first"
    );
    // The owner's readiness at 2 and the client's acknowledgement of it at 3 stand one behind
    // the other. Traded, each role's own events keep their order.
    let ready = event_line(&pair()[0], "ready");
    let ack = event_line(&pair()[1], "ack");
    let traded = events.replacen(
        &format!("{ready}\n{ack}\n"),
        &format!("{ack}\n{ready}\n"),
        1,
    );
    assert_ne!(
        traded, events,
        "the acknowledgement stands behind the readiness"
    );
    fs::write(&log, traded).expect("the log is written");
    let early = |role: &str, receipt: &Path| {
        format!(
            "role {role} uncredited by its run's files: the observer's log {} holds the events \
             the receipts record in another order than their ordinals: the event 'ready' of \
             role owner for {OWNER_CASE} stands behind an event of a higher ordinal",
            shown(&log_beside(receipt))
        )
    };
    let refused = refused_by(&[early("client", &client), early("owner", &owner)]);
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        refused,
        "the client's acknowledgement ahead of the readiness it acknowledges"
    );
    assert_eq!(
        judged_over(&head, [&client, &owner]),
        refused,
        "that log, the client's receipt first"
    );
    let unready = format!(
        "records the event 'ready' that the observer's log {} does not hold between the case's \
         start event and its exit event",
        shown(&log_beside(&owner))
    );
    let unready = refused_by(&[uncredited("owner", OWNER_CASE, &unready)]);
    let unacknowledged = |role: &str, receipt: &Path| {
        format!(
            "role {role} uncredited by its run's files: the observer's log {} does not hold the \
             acknowledgement the receipt of role client records for {CLIENT_CASE}",
            shown(&log_beside(receipt))
        )
    };
    let unacknowledged = refused_by(&[
        unacknowledged("client", &client),
        unacknowledged("owner", &owner),
    ]);
    for (what, line, refused) in [
        ("the readiness", &ready, unready),
        ("the acknowledgement", &ack, unacknowledged),
    ] {
        let without = events.replacen(&format!("{line}\n"), "", 1);
        assert_eq!(
            without.lines().count() + 1,
            events.lines().count(),
            "{what} alone is gone"
        );
        fs::write(&log, without).expect("the log is written");
        assert_eq!(
            judged_over(&head, [&owner, &client]),
            refused,
            "{what} is gone from the log"
        );
        assert_eq!(
            judged_over(&head, [&client, &owner]),
            refused,
            "{what} is gone from the log, the client's receipt first"
        );
    }
    // The client's exit event under the ordinal of the owner's, 10, in the receipt and in the
    // log alike: two events of two receipts under one ordinal.
    let [owner, mut client] = pair();
    end_mut(&mut cases_mut(&mut client)[0]).insert("ordinal", Value::Integer(10_u64.into()));
    let (_written, head, [owner, client]) = laid_once(&[owner, client]);
    let tied = |role: &str, receipt: &Path| {
        format!(
            "role {role} uncredited by its run's files: the observer's log {} holds the events \
             the receipts record in another order than their ordinals: the exit event of role \
             client for {CLIENT_CASE} stands behind another event of its ordinal",
            shown(&log_beside(receipt))
        )
    };
    let refused = refused_by(&[tied("client", &client), tied("owner", &owner)]);
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        refused,
        "the two roles' exit events under one ordinal"
    );
    assert_eq!(
        judged_over(&head, [&client, &owner]),
        refused,
        "the two roles' exit events under one ordinal, the client's receipt first"
    );
}

/// The lane writes an observation under `observed`, a kill under `killed` and a readiness under
/// `ready`, each with the name of the case it appended it for, and kills a case only in a role
/// whose declaration holds `kill`. The order judge finds an event of those three places by its
/// name alone. The paired set credits. Its client is then refused by its own files in three
/// forms, in both orders of the receipts. With its `pressure` observation copied under `killed`
/// in the receipt alone, the log as the run left it: the client's role declares no kill. With
/// that observation given the owner's case as its `case`, and then the kind `ready`, in the
/// receipt and in the log alike: the event is no observation of the client's case. A judge
/// that holds each such event to the log by equality alone credits all three, one that reads
/// a kill in any role credits the first, and one that holds the kind and not the case, or the
/// case and not the kind, credits one of the other two. The place `ready` is held so as well,
/// in a role that no role follows, where the pass reads no readiness: the stopped owner's
/// first case credits with a readiness of its own between its start event and its exit event,
/// in the receipt and in the log, and is refused with an event of the kind `observed` there,
/// and with a readiness of another case. A judge that holds the places `observed` and
/// `killed` alone credits both.
#[test]
fn an_event_fills_a_place_of_an_entry_only_with_the_place_s_kind_and_the_case_s_name() {
    let (_written, head, [owner, client]) = laid_once(&pair());
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(judged_over(&head, [&owner, &client]), credited);
    let log = log_beside(&client);
    let events = planted_log(&log);
    let observation = |case: &Object| match case.get("observed") {
        Some(Value::Array(observed)) => observed[0].clone(),
        _ => panic!("the client's case records its observations"),
    };
    let given = |case: &mut Object, key: &str, value: &str| {
        let Some(Value::Array(observed)) = case.get_mut("observed") else {
            panic!("the client's case records its observations")
        };
        let Value::Object(event) = &mut observed[0] else {
            panic!("an observation is an object")
        };
        assert_eq!(string(member(event, "name")), "pressure");
        event.insert(key, Value::String(Text::from(value)));
    };
    let judged = |change: &dyn Fn(&mut Object)| {
        let mut receipt = pair()[1].clone();
        let Value::Object(case) = &mut cases_mut(&mut receipt)[0] else {
            panic!("a recorded case is an object")
        };
        let before = json::line_sorted(&observation(case));
        change(case);
        let after = json::line_sorted(&observation(case));
        assert!(events.contains(&before), "the log holds the observation");
        fs::write(&client, json::text(&receipt)).expect("the receipt is written");
        fs::write(&log, events.replacen(&before, &after, 1)).expect("the log is written");
        [
            judged_over(&head, [&owner, &client]),
            judged_over(&head, [&client, &owner]),
        ]
    };
    let refused = |defect: &str| {
        let refused = refused_by(&[uncredited("client", CLIENT_CASE, defect)]);
        [refused.clone(), refused]
    };
    let copied = |case: &mut Object| {
        let copy = observation(case);
        case.insert("killed", copy);
    };
    assert_eq!(
        judged(&copied),
        refused("records a kill in a role for which the manifest declares none"),
        "the observation stands under killed as well, in the receipt alone"
    );
    let misplaced = "records under observed the event 'pressure', which is no event of that kind \
                     for the case";
    assert_eq!(
        judged(&|case| given(case, "case", OWNER_CASE)),
        refused(misplaced),
        "the observation names the owner's case, in the receipt and in the log"
    );
    assert_eq!(
        judged(&|case| given(case, "kind", "ready")),
        refused(misplaced),
        "the observation is of the kind ready, in the receipt and in the log"
    );
    // The place `ready`, in a role that no role follows: the stopped owner's first case with
    // every ordinal doubled, and a readiness at 3, between its start event and its exit event.
    let doubled = retold(&ended(receipt("stopped-owner")), "ordinal", &|ordinal| {
        let ordinal: u64 = json::text(ordinal).parse().expect("an ordinal is a count");
        Value::Integer((2 * ordinal).into())
    });
    let section = object(member(object(&doubled), "hardware"));
    let first = object(&array(member(section, "cases"))[0]);
    let id = string(member(first, "id")).to_owned();
    let stopped = |kind: &str, case: &str| {
        let mut told = doubled.clone();
        let Value::Object(entry) = &mut cases_mut(&mut told)[0] else {
            panic!("a recorded case is an object")
        };
        let Some(Value::Object(mut ready)) = entry.get("start").cloned() else {
            panic!("the case records its start event")
        };
        ready.insert("kind", Value::String(Text::from(kind)));
        ready.insert("case", Value::String(Text::from(case)));
        ready.insert("ordinal", Value::Integer(3_u64.into()));
        // An event of the kind `observed` names its frontier, an empty one in a profile of one
        // role, so the pass's order judge takes it.
        if kind == "observed" {
            ready.insert("after", Value::Object(Object::new()));
        }
        entry.insert("ready", Value::Object(ready));
        let mut written = Written::new();
        let args = stopped_args(&mut written, &told);
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        (judged.code, judged.out, judged.err)
    };
    assert_eq!(
        stopped("ready", &id),
        (0, STOPPED_CREDITED.to_owned(), String::new()),
        "a readiness of the case, in the receipt and in the log"
    );
    let other = format!(
        "{id} records under ready the event 'observed', which is no event of that kind for the \
         case"
    );
    assert_eq!(
        stopped("observed", &id),
        stopped_refused(&other),
        "an event of the kind observed under ready"
    );
    let other = format!(
        "{id} records under ready the event 'ready', which is no event of that kind for the case"
    );
    assert_eq!(
        stopped("ready", OWNER_CASE),
        stopped_refused(&other),
        "a readiness of another case under ready"
    );
}

/// The judge's reason for the receipt `receipt` of the role `role`, whose log holds a start event
/// of the role `other` for `case` that is not the start event the receipt of that role records.
fn restarted(role: &str, receipt: &Path, other: &str, case: &str) -> String {
    let log = shown(&log_beside(receipt));
    format!(
        "role {role} uncredited by its run's files: the observer's log {log} holds more than one \
         attempt: a start event of role {other} for {case} other than the one its receipt records"
    )
}

/// The judge's reason for the receipt `receipt` of the role `role`, whose log holds start events
/// of `case` of which none is the start event the receipt records for it.
fn unheld(role: &str, receipt: &Path, case: &str) -> String {
    let log = shown(&log_beside(receipt));
    format!(
        "role {role} uncredited by its run's files: {case} records as its start none of the start \
         events the observer's log {log} holds for the case"
    )
}

/// `value` as a later attempt of the same course leaves it: every `monotonic_ns` a second later,
/// by [`a_second_later`], and every `ordinal` ten higher, as the observer numbers an event that it
/// appends behind an earlier attempt's. An acknowledgement keeps the ordinal it acknowledges.
fn a_later_attempt(value: &Value) -> Value {
    retold(&a_second_later(value), "ordinal", &|ordinal| {
        let ordinal: u64 = json::text(ordinal).parse().expect("an ordinal is a count");
        Value::Integer((ordinal + 10).into())
    })
}

/// `value` with every event `by` ordinals on, as the observer numbers the events of a run
/// that it appends behind `by` earlier lines: each member `ordinal` and `acknowledges` of
/// every object, and each member of an object `after`, which names the ordinal of a role's
/// event.
fn numbered_on(value: &Value, by: u64) -> Value {
    let on = |ordinal: &Value| {
        let ordinal: u64 = json::text(ordinal).parse().expect("an ordinal is a count");
        Value::Integer((ordinal + by).into())
    };
    let frontier = |after: &Value| match after {
        Value::Object(after) => {
            let mut moved = Object::new();
            for (role, at) in after.iter() {
                moved.insert(role.clone(), on(at));
            }
            Value::Object(moved)
        }
        other => other.clone(),
    };
    let value = retold(value, "ordinal", &on);
    let value = retold(&value, "acknowledges", &on);
    retold(&value, "after", &frontier)
}

/// `receipt` with the exit event that the first recorded case of `other` holds under `end` as
/// the `end` of its own first recorded case: a receipt that is given another run's exit event.
fn given_the_end_of(receipt: &Value, other: &Value) -> Value {
    let mut given = receipt.clone();
    let Value::Object(end) = parsed(&event_line(other, "end")) else {
        panic!("a recorded exit event is an object")
    };
    *end_mut(&mut cases_mut(&mut given)[0]) = end;
    given
}

/// Each run's own pair credits, so each of the four receipts is whole beside the files of its own
/// run, and each run's log holds an exit event of the status 0 for both roles' cases. One run's
/// owner beside the other run's client is refused, whichever run gives which: the log beside each
/// of the two holds the other role's exit event of its own run, a second apart, and not the event
/// the other receipt records. The judge's line names the client's log and then the owner's, by the
/// order of the roles' names, and is the same line with the two receipts handed over in the other
/// order. A judge that holds each receipt to its own exit events alone credits each mixed pair,
/// and so does one that asks a log for an exit event of the other role's case and status, and not
/// for the event the other receipt records.
#[test]
fn receipts_of_two_runs_under_one_episode_earn_no_credit_together() {
    let again = pair().map(|receipt| a_second_later(&receipt));
    let (_written, head, [first, second]) = laid_twice([pair(), again]);
    let credited = (0, CREDITED.to_owned(), String::new());
    for [owner, client] in [&first, &second] {
        assert_eq!(judged_over(&head, [owner, client]), credited);
        let events = planted_log(&log_beside(owner));
        for role in ["owner", "client"] {
            let exited = |line: &str| {
                let role = format!(r#""role": "{role}""#);
                line.contains(r#""kind": "exit""#)
                    && line.contains(&role)
                    && line.contains(r#""status": 0"#)
            };
            assert!(events.lines().any(exited), "{role}: {events}");
        }
    }
    for (owner, client) in [(&first[0], &second[1]), (&second[0], &first[1])] {
        let reasons = [
            lacking("client", client, "owner", OWNER_CASE),
            lacking("owner", owner, "client", CLIENT_CASE),
        ];
        let refused = refused_by(&reasons);
        assert_eq!(
            judged_over(&head, [owner, client]),
            refused,
            "the owner's receipt first"
        );
        assert_eq!(
            judged_over(&head, [client, owner]),
            refused,
            "the client's receipt first"
        );
    }
}

/// The judge's line for the paired profile refused by `reasons`, and nothing on standard error.
fn refused_by(reasons: &[String]) -> (u8, String, String) {
    let line = format!("host-pair: not credited: {}\n", reasons.join("; "));
    (1, line, String::new())
}

/// The two runs of the mixed-pair case with no host and no clock reading in any event of their
/// receipts and logs: the second run was the first a second later, so the two are now the same
/// texts, and nothing that the reads compare tells them apart. The judge refuses each run's own
/// pair and each mixed pair alike, by one reason for each receipt that names its case and no
/// file, so each receipt's own files left no defect. With the `host` alone or the `monotonic_ns`
/// alone gone from the owner's events, the owner's receipt has that reason and the client's,
/// whose events hold both, has none; with the client's standard error transcript then gone, the
/// client's own defect is the whole line, since the owner's receipt alone is then left without a
/// defect, and one such receipt alone is not asked for a host or a clock reading in its exit
/// events. An owner without a host in its events, under one directory
/// whose log is cut to the owner's own lines, its case's exit event and the role's `end` event,
/// beside the client under another has its one
/// reason of the host, which stands ahead of the reason of the event its log lacks. The judge
/// refuses a pair as well whose events hold a reading
/// below zero, one past the observer's 64 bits, a float, a boolean or a text, or a host that is
/// no text, and it credits a pair whose events hold the reading 0 or the last of the 64 bits.
/// And where the owner's receipt alone holds its exit event's reading as the float of the same
/// value, beside a log that holds the integer, the owner is refused by its own files: its copy is
/// not the log's event. A
/// judge that compares the whole events alone credits every one of these pairs but the two of a
/// client with a defect and of a cut log; one that counts
/// the receipts it was handed gives the owner a reason beside the client's defect; one that asks
/// a log for the recorded events ahead of the host and the reading names the event the owner's
/// log lacks; and one that takes a copy for the log's event by Python's `==` and reads the host
/// and the reading from the log's event credits the
/// receipt of the float.
#[test]
fn exit_events_with_no_host_or_clock_reading_tie_no_receipts_to_one_run() {
    let bare = |role: &str, case: &str| {
        format!(
            "role {role} uncredited by its run's files: {case} records an exit event with no \
             host or no clock reading of its run"
        )
    };
    let refused = refused_by(&[bare("client", CLIENT_CASE), bare("owner", OWNER_CASE)]);
    let stamps = ["host", "monotonic_ns", "wall_diagnostic"];
    let stripped = pair().map(|receipt| unstamped(&receipt, &stamps));
    let (_written, head, [first, second]) = laid_twice([stripped.clone(), stripped]);
    for (owner, client) in [
        (&first[0], &first[1]),
        (&first[0], &second[1]),
        (&second[0], &first[1]),
    ] {
        assert_eq!(judged_over(&head, [owner, client]), refused);
        assert_eq!(judged_over(&head, [client, owner]), refused);
    }
    for stamp in ["host", "monotonic_ns"] {
        let [owner, client] = pair();
        let lone = [unstamped(&owner, &[stamp]), client];
        let (_written, head, [owner, client]) = laid_once(&lone);
        assert_eq!(
            judged_over(&head, [&owner, &client]),
            refused_by(&[bare("owner", OWNER_CASE)]),
            "the owner's events without {stamp}"
        );
        let stem = CLIENT_CASE.replace("::", "-");
        let lost = client.with_file_name(format!("{stem}.stderr"));
        fs::remove_file(&lost).expect("the planted transcript stood");
        let defect = format!(
            "has no standard error transcript at {}: {GONE}",
            shown(&lost)
        );
        assert_eq!(
            judged_over(&head, [&owner, &client]),
            refused_by(&[uncredited("client", CLIENT_CASE, &defect)]),
            "the owner's events without {stamp}, beside a client with a defect of its own"
        );
    }
    let [owner, client] = pair();
    let lone = [unstamped(&owner, &["host"]), client];
    let (_written, head, [[owner, _], [_, client]]) = laid_twice([lone.clone(), lone]);
    let log = log_beside(&owner);
    let own = owner_lines(&planted_log(&log));
    fs::write(&log, own).expect("the log is written");
    let unhosted = refused_by(&[bare("owner", OWNER_CASE)]);
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        unhosted,
        "an owner without a host whose log lacks the client's exit event"
    );
    assert_eq!(
        judged_over(&head, [&client, &owner]),
        unhosted,
        "that owner, the client's receipt first"
    );
    let credited = (0, CREDITED.to_owned(), String::new());
    for (member, held, judged) in [
        ("monotonic_ns", "-1", &refused),
        ("monotonic_ns", "18446744073709551616", &refused),
        ("monotonic_ns", "4689513803986.0", &refused),
        ("monotonic_ns", "true", &refused),
        ("monotonic_ns", "\"4689513803986\"", &refused),
        ("host", "7", &refused),
        ("monotonic_ns", "0", &credited),
        ("monotonic_ns", "18446744073709551615", &credited),
    ] {
        let told = |held: &Value, to: &Value| match (member, held) {
            ("host", Value::Object(_)) => held.clone(),
            _ => to.clone(),
        };
        let to = parsed(held);
        let changed = pair().map(|receipt| retold(&receipt, member, &|held| told(held, &to)));
        let (_written, head, [owner, client]) = laid_once(&changed);
        assert_eq!(
            &judged_over(&head, [&owner, &client]),
            judged,
            "{member} {held}"
        );
    }
    let whole = pair();
    let (_written, head, [owner, client]) = laid_once(&whole);
    assert_eq!(judged_over(&head, [&owner, &client]), credited);
    let mut floated = whole[0].clone();
    let end = end_mut(&mut cases_mut(&mut floated)[0]);
    let reading = json::text(
        end.get("monotonic_ns")
            .expect("an exit event holds its reading"),
    );
    let float = parsed(&format!("{reading}.0"));
    assert!(
        matches!(float, Value::Float(_)),
        "{reading}.0 is read as a float"
    );
    end.insert("monotonic_ns", float);
    fs::write(&owner, json::text(&floated)).expect("the receipt is written");
    let unheld = format!(
        "records an exit event that is not in the observer's log {}",
        shown(&log_beside(&owner))
    );
    let floated = refused_by(&[uncredited("owner", OWNER_CASE, &unheld)]);
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        floated,
        "the owner's receipt alone holds its exit event's reading as a float"
    );
    assert_eq!(
        judged_over(&head, [&client, &owner]),
        floated,
        "that receipt, the client's receipt first"
    );
}

/// One artifacts directory that held two attempts of the profile under the episode `e1`, the
/// second a second later and ten ordinals on, as the observer numbers the events that it appends
/// behind the first attempt's: the one log holds both attempts' events, each exit event of the
/// status 0, and the second client's acknowledgement names the ordinal of the first owner's
/// readiness, as a role that joins a log with a readiness event in it acknowledges that event.
/// The first attempt's pair credits while the log holds it alone, and still with each of its
/// lines written twice: a line that equals the recorded event is no second attempt. With the
/// second owner's events in the log and one exit event of the client's case, the first
/// attempt's pair is refused by the owner's case, the second in the order of the roles. With the
/// second client's as well, the first attempt's pair is refused by the client's
/// case: the log holds, for that case, an exit event other than the one the client's receipt
/// records. The first owner beside the second client is refused ahead of its files, by the
/// pass: that client starts behind the owner's exit event. Beside the second owner each client
/// is refused so as well: it
/// acknowledges the first owner's readiness, and the second client's three observations name
/// that readiness as their frontier behind the second owner's. Each of those refusals is the
/// judge's whole line,
/// in both orders of the receipts. A judge that asks the log for each recorded exit
/// event alone credits the first attempt's pair, one that counts a case's exit lines refuses
/// the repeated lines, and one that asks for a second attempt of the first recorded case alone
/// credits the first attempt's pair beside the second owner's events.
#[test]
fn a_log_that_holds_two_attempts_of_a_case_credits_no_pair() {
    let mut written = Written::new();
    let head = paired_head(&mut written);
    let [owner, client] = pair();
    let first = [
        lay_run(&written, "owner", &owner),
        lay_run(&written, "client", &client),
    ];
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(judged_over(&head, [&first[0], &first[1]]), credited);
    let log = log_beside(&first[0]);
    let once = planted_log(&log);
    fs::write(&log, format!("{once}{once}")).expect("the log is written");
    assert_eq!(
        judged_over(&head, [&first[0], &first[1]]),
        credited,
        "each line of the first attempt stands twice"
    );
    let owner_again = lay_run(&written, "owner-again", &a_later_attempt(&owner));
    let refused = refused_by(&[
        attempted("client", &first[1], "owner", OWNER_CASE),
        attempted("owner", &first[0], "owner", OWNER_CASE),
    ]);
    assert_eq!(judged_over(&head, [&first[0], &first[1]]), refused);
    assert_eq!(judged_over(&head, [&first[1], &first[0]]), refused);
    let client_again = lay_run(&written, "client-again", &a_later_attempt(&client));
    let refused = refused_by(&[
        attempted("client", &first[1], "client", CLIENT_CASE),
        attempted("owner", &first[0], "client", CLIENT_CASE),
    ]);
    assert_eq!(judged_over(&head, [&first[0], &first[1]]), refused);
    assert_eq!(judged_over(&head, [&first[1], &first[0]]), refused);
    let late = refused_by(&[
        "role client does not start ahead of the exit event of the owner role's case whose \
         readiness it acknowledges"
            .to_owned(),
    ]);
    assert_eq!(judged_over(&head, [&first[0], &client_again]), late);
    assert_eq!(
        judged_over(&head, [&client_again, &first[0]]),
        late,
        "the later client's receipt first"
    );
    // The later client's three observations name the first owner's readiness, at the ordinal
    // 2, as their frontier, and the later owner's readiness stands at 12, ahead of them.
    let frontier =
        |ordinal: u32| format!("event {ordinal} names a frontier its observer order contradicts");
    let unacknowledged =
        "role client acknowledges no readiness the owner role recorded before its start";
    let contradicted = [15, 16, 17].map(frontier);
    for (client, frontiers) in [
        (&client_again, &contradicted[..]),
        (&first[1], &contradicted[..0]),
    ] {
        let reasons = [frontiers, &[unacknowledged.to_owned()]].concat();
        let refused = refused_by(&reasons);
        assert_eq!(judged_over(&head, [&owner_again, client]), refused);
        assert_eq!(
            judged_over(&head, [client, &owner_again]),
            refused,
            "the client's receipt first"
        );
    }
}

/// The paired owner declares a closing line and serves until it is closed, so the client that
/// follows it starts ahead of the owner's exit event. The owner's case ends with its exit event
/// at the ordinal 10. A client of a later attempt, ten ordinals on, acknowledges the owner's
/// readiness at 13 and starts at 14, and one log holds the owner's events and that client's in
/// the order of their ordinals, each exit event of the status 0 and each role's `end` event.
/// Every event the two receipts record stands in the log, and the judge refuses the pair ahead
/// of its files, by the pass: the client does not start ahead of the exit event of the owner's
/// case. The pair as its run left it credits, and with the client's start event moved behind
/// the owner's exit event in the log alone, where the receipts' ordinals stand as the run left
/// them, the reads refuse it: the client's first observation then stands in the log ahead of
/// the start event of its case. A judge that holds a client's
/// acknowledgement and start to the owner's readiness alone credits the later client.
#[test]
fn a_client_that_began_behind_its_owner_s_exit_event_earns_no_credit() {
    let mut written = Written::new();
    let head = paired_head(&mut written);
    let [owner, client] = pair();
    let late = a_later_attempt(&client);
    let ordinal = |receipt: &Value, key: &str| {
        json::text(member(
            object(&parsed(&event_line(receipt, key))),
            "ordinal",
        ))
    };
    assert_eq!(
        [
            ordinal(&owner, "end"),
            ordinal(&late, "ack"),
            ordinal(&late, "start")
        ],
        ["10", "13", "14"],
        "the owner's exit, then the later client's acknowledgement and start"
    );
    let places = [
        lay_run(&written, "owner", &owner),
        lay_run(&written, "client-again", &late),
    ];
    let refused = refused_by(&[
        "role client does not start ahead of the exit event of the owner role's case whose \
         readiness it acknowledges"
            .to_owned(),
    ]);
    assert_eq!(judged_over(&head, [&places[0], &places[1]]), refused);
    assert_eq!(
        judged_over(&head, [&places[1], &places[0]]),
        refused,
        "the client's receipt first"
    );
    let (_written, head, [owner, client]) = laid_once(&pair());
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(judged_over(&head, [&owner, &client]), credited);
    let log = log_beside(&owner);
    let events = planted_log(&log);
    let start = format!("{}\n", event_line(&pair()[1], "start"));
    let exit = format!("{}\n", event_line(&pair()[0], "end"));
    let without = events.replacen(&start, "", 1);
    assert_ne!(without, events, "the log holds the client's start event");
    let moved = without.replacen(&exit, &format!("{exit}{start}"), 1);
    assert_ne!(moved, without, "the log holds the owner's exit event");
    fs::write(&log, moved).expect("the log is written");
    let ahead = format!(
        "records the event 'pressure' that the observer's log {} does not hold between the \
         case's start event and its exit event",
        shown(&log_beside(&client))
    );
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        refused_by(&[uncredited("client", CLIENT_CASE, &ahead)]),
        "the log holds the client's start event behind the owner's exit event"
    );
}

/// One attempt's pair under one artifacts directory and the episode `e1`, beside a later attempt
/// of each role's case that was cut ahead of its exit event, a second later and ten ordinals on,
/// as the observer numbers an event that it appends behind the first attempt's, so the two start
/// events of a case differ in their ordinals as well. The one log holds one exit event for each
/// case and each role's `end` event, and the reads of each receipt leave no defect. With the
/// start event that each of the
/// two receipts records in the log, the pair
/// credits. It credits still with each of the two
/// lines written twice: a start event that equals the recorded one is no second attempt. With
/// the cut owner's start event ahead of those lines, each receipt is refused by the owner's case,
/// the second in the order of the roles and the one case whose start event the log then holds
/// from two attempts. With the cut client's as well, each receipt is refused by the client's
/// case, the first such case. The cut attempts' lines stand ahead of the recorded ones: between
/// the start event a case records and its exit event, another start event of the case is a
/// defect of that receipt's own reads, ahead of this check. With an exit event of the client's
/// case at the cut attempt's
/// readings in the log as well, each receipt has the reason of a second exit event of that
/// case, which stands ahead of the reason of a start event. Each state holds in both orders of
/// the receipts. A judge that holds a log to the exit events alone credits the refused states;
/// one that refuses a second start line of a case refuses the repeated lines; one that takes
/// for the start events of a case those under the recorded event's ordinal alone credits beside
/// the later attempt's; one that holds the start events of the first recorded case alone
/// credits beside the cut owner's; and one that reads a log's start events ahead of its exit
/// events names a start event in the last state.
#[test]
fn a_log_that_holds_two_starts_of_a_case_credits_no_pair() {
    let mut written = Written::new();
    let head = paired_head(&mut written);
    let [owner, client] = pair();
    let [owner_again, client_again] = [&owner, &client].map(a_later_attempt);
    let places = [
        lay_run(&written, "owner", &owner),
        lay_run(&written, "client", &client),
    ];
    let log = log_beside(&places[0]);
    let exits = planted_log(&log);
    let own = [event_line(&owner, "start"), event_line(&client, "start")];
    let cut = [
        event_line(&owner_again, "start"),
        event_line(&client_again, "start"),
    ];
    let ordinal = |line: &str| json::text(member(object(&parsed(line)), "ordinal"));
    for (own, cut) in own.iter().zip(&cut) {
        assert_ne!(ordinal(own), ordinal(cut), "{own} beside {cut}");
    }
    let judged = |ahead: &str, held: &str| {
        fs::write(&log, format!("{ahead}{held}")).expect("the log is written");
        [
            judged_over(&head, [&places[0], &places[1]]),
            judged_over(&head, [&places[1], &places[0]]),
        ]
    };
    let credited = (0, CREDITED.to_owned(), String::new());
    let credited = [credited.clone(), credited];
    assert_eq!(
        judged("", &exits),
        credited,
        "the log holds one start event for each case"
    );
    let twice = own.iter().fold(exits.clone(), |held, line| {
        let doubled = held.replacen(line.as_str(), &format!("{line}\n{line}"), 1);
        assert_ne!(
            doubled, held,
            "the planted log holds the recorded start event"
        );
        doubled
    });
    assert_eq!(
        judged("", &twice),
        credited,
        "each recorded start line stands twice"
    );
    let refused = |reason: fn(&str, &Path, &str, &str) -> String, other: &str, case: &str| {
        let refused = refused_by(&[
            reason("client", &places[1], other, case),
            reason("owner", &places[0], other, case),
        ]);
        [refused.clone(), refused]
    };
    assert_eq!(
        judged(&format!("{}\n", cut[0]), &twice),
        refused(restarted, "owner", OWNER_CASE),
        "the log holds the cut owner's start event as well"
    );
    let cut = cut.join("\n");
    assert_eq!(
        judged(&format!("{cut}\n"), &twice),
        refused(restarted, "client", CLIENT_CASE),
        "the log holds both cut start events as well"
    );
    let ended = event_line(&client_again, "end");
    assert_eq!(
        judged(&format!("{cut}\n{ended}\n"), &twice),
        refused(attempted, "client", CLIENT_CASE),
        "the log holds a second exit event of the client's case as well"
    );
}

/// One attempt's pair under one artifacts directory and the episode `e1`, beside a later attempt
/// of the client's case that was cut ahead of its exit event, a second later and ten ordinals
/// on. The
/// log holds the exit event that each of the two receipts records, each role's `end` event and
/// one start event of the
/// client's case. Where that is the start event the client's receipt records, the pair credits.
/// Where it is the cut client's, the other attempt's start event alone, the pair is refused in
/// both orders of the receipts by the client's own files: the log holds a start event of the
/// case and not the one the client's receipt records. A judge that bounds a case's run only
/// where the log holds the start event it records gives the reason of the comparison of the
/// two receipts in its place, and one that also compares a log's start events of a case with
/// each other alone credits the pair, since the log holds one.
#[test]
fn a_log_that_holds_another_attempt_s_start_alone_credits_no_pair() {
    let mut written = Written::new();
    let head = paired_head(&mut written);
    let [owner, client] = pair();
    let client_again = a_later_attempt(&client);
    let places = [
        lay_run(&written, "owner", &owner),
        lay_run(&written, "client", &client),
    ];
    let log = log_beside(&places[0]);
    let whole = planted_log(&log);
    let recorded = event_line(&client, "start");
    assert!(whole.contains(&recorded), "the planted log holds the start");
    let judged = |start: String| {
        let told = whole.replacen(&recorded, &start, 1);
        fs::write(&log, told).expect("the log is written");
        [
            judged_over(&head, [&places[0], &places[1]]),
            judged_over(&head, [&places[1], &places[0]]),
        ]
    };
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(
        judged(recorded.clone()),
        [credited.clone(), credited],
        "the log holds the start event the client's receipt records"
    );
    let refused = refused_by(&[unheld("client", &places[1], CLIENT_CASE)]);
    assert_eq!(
        judged(event_line(&client_again, "start")),
        [refused.clone(), refused],
        "the log holds the other attempt's start event of the client's case alone"
    );
}

/// The event of the line `line` as a line of the log with the stamp the lane's observer gives
/// an event: the host of the recorded run, the reading `reading` of the monotonic clock and a
/// diagnostic wall reading of as many seconds. Two such lines of one event differ in their two
/// clock readings alone.
fn stamped_at(line: &str, reading: u32) -> String {
    let Value::Object(mut event) = parsed(line) else {
        panic!("an event is an object")
    };
    event.insert("host", Value::String(Text::from("node.recorded")));
    event.insert("monotonic_ns", Value::Integer(u64::from(reading).into()));
    event.insert("wall_diagnostic", Value::Float(f64::from(reading)));
    json::line_sorted(&Value::Object(event))
}

/// The `end` event that the lane appends for the role `role` of the paired profile where it
/// refuses the role ahead of its first start, as a line of the log: the observer's eight
/// members under the episode `e1`, stamped by [`stamped_at`] at `reading`, and the status 2.
fn refused_end(role: &str, reading: u32) -> String {
    let mut end = Object::new();
    let named = [
        ("episode", "e1"),
        ("kind", "end"),
        ("profile", "host-pair"),
        ("role", role),
    ];
    for (key, value) in named {
        end.insert(key, Value::String(Text::from(value)));
    }
    end.insert("ordinal", Value::Integer(30_u64.into()));
    end.insert("status", Value::Integer(2_u64.into()));
    stamped_at(&json::line_sorted(&Value::Object(end)), reading)
}

/// `lines`, each with a line feed, behind the last byte of the log `log`, which is made with its
/// directory where it does not stand.
fn appended(log: &Path, lines: &[String]) {
    let observer = log.parent().expect("a log stands in a directory");
    fs::create_dir_all(observer).expect("the observer directory is made");
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .expect("the observer's log opens");
    for line in lines {
        writeln!(log, "{line}").expect("the line is written");
    }
}

/// Two sweeps under the episode `e1` append to one log. In the first the owner runs whole and
/// the client is refused ahead of its first start, and in the second, which starts while that
/// owner still serves,
/// the owner is refused so and the client runs whole. Each refusal leaves the
/// role's `end` event of the status 2 and no start and no exit event, so the log holds one exit
/// event for each case and the files of each whole receipt leave no defect. The first sweep's
/// owner beside the second sweep's client is refused, in both orders of the receipts, by the
/// client's `end` event of the status 2: the client's is the first role in the order of the roles'
/// names of which the log holds an `end` event other than the one its receipt is held to, and
/// no attempt ran both roles. With the client's standard
/// error transcript gone, the client's own defect is the whole line: the owner's receipt is
/// then the one whose files leave no defect, and a receipt alone is asked nothing of the log's
/// `end` events. One run's whole pair credits with each role's `end` line written twice: an
/// `end` event that equals another is no second attempt. That pair is refused where its client
/// was refused once ahead of its run, by the refusal's `end` event alone; where the client was
/// refused twice, the two refusals equal in every member but their two clock readings; and
/// where the log holds, behind the owner's own `end` event, one that equals it in every member
/// but the two clock readings, by that event. A judge that compares the exit and the start
/// events alone credits the first pair and the last three; one that counts a role's `end` lines
/// refuses the repeated lines; one that passes over an `end` event of another status than 0
/// credits beside each refusal; one that compares the `end` events of a role by their status
/// alone, or by every member but the clock readings, credits the last pair; and one that asks a
/// receipt alone for one attempt gives the owner a reason beside the client's defect.
#[test]
fn end_events_of_two_attempts_of_a_judged_role_credit_no_pair() {
    let [owner, client] = pair();
    let credited = || {
        let credited = (0, CREDITED.to_owned(), String::new());
        [credited.clone(), credited]
    };
    let both = |head: &[OsString], owner: &Path, client: &Path| {
        [
            judged_over(head, [owner, client]),
            judged_over(head, [client, owner]),
        ]
    };
    let twice = |owner: &Path, client: &Path, role: &str| {
        let refused = refused_by(&[
            ended_otherwise("client", client, role),
            ended_otherwise("owner", owner, role),
        ]);
        [refused.clone(), refused]
    };
    let mut written = Written::new();
    let head = paired_head(&mut written);
    let first = lay_run(&written, "owner", &owner);
    let log = log_beside(&first);
    appended(&log, &[refused_end("client", 1), refused_end("owner", 2)]);
    let second = lay_run(&written, "client-again", &client);
    let exits = |events: &str| events.matches(r#""kind": "exit""#).count();
    assert_eq!(exits(&planted_log(&log)), 2, "one exit event for each case");
    assert_eq!(
        both(&head, &first, &second),
        twice(&first, &second, "client"),
        "the first sweep's owner beside the second sweep's client"
    );
    let stem = CLIENT_CASE.replace("::", "-");
    let lost = second.with_file_name(format!("{stem}.stderr"));
    fs::remove_file(&lost).expect("the planted transcript stood");
    let defect = format!(
        "has no standard error transcript at {}: {GONE}",
        shown(&lost)
    );
    let alone = refused_by(&[uncredited("client", CLIENT_CASE, &defect)]);
    assert_eq!(
        both(&head, &first, &second),
        [alone.clone(), alone],
        "the owner's receipt alone leaves no defect beside the two sweeps' end events"
    );
    let (_written, head, [first, second]) = laid_once(&pair());
    let log = log_beside(&first);
    let ends = |events: &str, role: &str| -> Vec<String> {
        let role = format!(r#""role": "{role}""#);
        let ended = |line: &&str| line.contains(r#""kind": "end""#) && line.contains(&role);
        events.lines().filter(ended).map(str::to_owned).collect()
    };
    let events = planted_log(&log);
    let [own, peer] = ["owner", "client"].map(|role| ends(&events, role));
    assert_eq!((own.len(), peer.len()), (1, 1), "one end event a role");
    appended(&log, &[own[0].clone(), peer[0].clone()]);
    assert_eq!(
        both(&head, &first, &second),
        credited(),
        "each role's end line stands twice"
    );
    for (what, refusals) in [
        ("one refusal of the client", &[refused_end("client", 1)][..]),
        (
            "two refusals of the client that differ in their clock readings alone",
            &[refused_end("client", 1), refused_end("client", 2)],
        ),
    ] {
        // The observer numbers the refusals first and the pair's events behind them.
        let mut written = Written::new();
        let head = paired_head(&mut written);
        let count = u64::try_from(refusals.len()).expect("a count of lines");
        let places = [
            lay_run(&written, "owner", &numbered_on(&owner, count)),
            lay_run(&written, "client", &numbered_on(&client, count)),
        ];
        assert_eq!(
            both(&head, &places[0], &places[1]),
            credited(),
            "{what}: the pair alone, numbered behind as many lines"
        );
        let log = log_beside(&places[0]);
        let run = planted_log(&log);
        let ahead: String = refusals
            .iter()
            .zip(1_u64..)
            .map(|(line, ordinal)| {
                let Value::Object(mut event) = parsed(line) else {
                    panic!("an event is an object")
                };
                event.insert("ordinal", Value::Integer(ordinal.into()));
                json::line_sorted(&Value::Object(event)) + "\n"
            })
            .collect();
        fs::write(&log, format!("{ahead}{run}")).expect("the log is written");
        let told = planted_log(&log);
        let refused: Vec<usize> = told
            .lines()
            .enumerate()
            .filter(|(_, line)| line.contains(r#""status": 2"#))
            .map(|(at, _)| at)
            .collect();
        assert_eq!(
            refused,
            (0..refusals.len()).collect::<Vec<usize>>(),
            "the refusals are the log's first lines, ahead of every event of the pair"
        );
        assert_eq!(
            both(&head, &places[0], &places[1]),
            twice(&places[0], &places[1], "client"),
            "{what}, ahead of the pair's run"
        );
    }
    let (_written, head, [first, second]) = laid_once(&pair());
    let log = log_beside(&first);
    let events = planted_log(&log);
    let own = ends(&events, "owner").remove(0);
    let stamped = events.replacen(&own, &stamped_at(&own, 1), 1);
    assert_ne!(stamped, events, "the log holds the owner's end line");
    fs::write(&log, stamped).expect("the log is written");
    assert_eq!(
        both(&head, &first, &second),
        credited(),
        "the owner's end event holds its stamp"
    );
    appended(&log, &[stamped_at(&own, 2)]);
    assert_eq!(
        both(&head, &first, &second),
        twice(&first, &second, "owner"),
        "a second end event of the owner that differs in its clock readings alone"
    );
}

/// Two runs of the profile under one episode, the second a second later, each in an artifacts
/// directory of its own. The first directory holds the first run's owner and a client's receipt
/// of the second run that is given the first run's exit event as its `end`; the second holds the
/// second run's owner and a client's receipt of the first run that is given the second run's.
/// Each log holds the events that its two receipts record and each role's `end` event, so the
/// reads of each receipt leave no defect. The first
/// pair is refused in both orders of the receipts by one reason, the client's: its exit event
/// reads the clock of its host ahead of the start event its case records. The second pair
/// credits: its client's exit event reads behind its start event, as one execution of a case
/// leaves the two. With the first run's start event of the client's case in the first log, in
/// the place of the one the client's receipt records, the client's receipt is refused by its
/// own files, in both orders: the
/// log holds a start event of its case and not the one it records, so it takes no part in the
/// comparison and the owner's receipt, alone, has no reason. A judge that holds the
/// logs to the recorded exit events alone credits the first pair.
#[test]
fn an_exit_event_that_reads_ahead_of_its_case_s_start_credits_no_pair() {
    let [owner, client] = pair();
    let [owner_later, client_later] = [&owner, &client].map(a_second_later);
    let started = event_line(&client, "start");
    let recorded = event_line(&client_later, "start");
    let pairs = [
        [owner, given_the_end_of(&client_later, &client)],
        [owner_later, given_the_end_of(&client, &client_later)],
    ];
    let reading = |receipt: &Value, key: &str| {
        let event = parsed(&event_line(receipt, key));
        let reading = json::text(member(object(&event), "monotonic_ns"));
        reading.parse::<u64>().expect("a reading is a count")
    };
    let [ahead, behind] = [&pairs[0][1], &pairs[1][1]];
    assert!(
        reading(ahead, "end") < reading(ahead, "start"),
        "the first client's exit event reads ahead of its start event"
    );
    assert!(
        reading(behind, "start") < reading(behind, "end"),
        "the second client's exit event reads behind its start event"
    );
    let (_written, head, [[owner, client], [owner_later, client_earlier]]) = laid_twice(pairs);
    let ahead = format!(
        "role client uncredited by its run's files: {CLIENT_CASE} records an exit event that \
         reads its host's clock ahead of its start event"
    );
    let refused = refused_by(std::slice::from_ref(&ahead));
    assert_eq!(judged_over(&head, [&owner, &client]), refused);
    assert_eq!(
        judged_over(&head, [&client, &owner]),
        refused,
        "the client's receipt first"
    );
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(
        judged_over(&head, [&owner_later, &client_earlier]),
        credited,
        "the client's exit event reads behind its start event"
    );
    assert_eq!(
        judged_over(&head, [&client_earlier, &owner_later]),
        credited,
        "the client's receipt first"
    );
    let log = log_beside(&owner);
    let whole = planted_log(&log);
    let told = whole.replacen(&recorded, &started, 1);
    assert_ne!(
        told, whole,
        "the planted log holds the recorded start event"
    );
    fs::write(&log, told).expect("the log is written");
    let refused = refused_by(&[unheld("client", &client, CLIENT_CASE)]);
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        refused,
        "the log holds the first run's start event of the client's case"
    );
    assert_eq!(
        judged_over(&head, [&client, &owner]),
        refused,
        "the log holds that start event, the client's receipt first"
    );
}

/// `value` with the text `host` of every event it records set to `node.client` and the `instance`
/// of its section's host to `i-0client`: a receipt as a role on a host of its own leaves it. The
/// section's `host` object keeps its other facts.
fn on_a_host_of_its_own(value: &Value) -> Value {
    let text = |to: &'static str| {
        move |held: &Value| match held {
            Value::String(_) => Value::String(Text::from(to)),
            other => other.clone(),
        }
    };
    let moved = retold(value, "instance", &text("i-0client"));
    retold(&moved, "host", &text("node.client"))
}

/// One run's pair laid whole under two artifacts directories, as a run of two hosts can be handed
/// over: the client's events name a host of their own and read that host's clock, five seconds
/// on, so that the client's exit event has the lower ordinal and the higher reading of the two
/// exit events, and each log holds both roles' exit
/// events and `end` events. The pair keeps its credit with the owner's receipt from the one
/// directory and the
/// client's from the other. It keeps the credit, in both orders of the receipts, where the
/// client's log then holds six events more: the `end` event of the client's role once more,
/// which equals the planted one and is no second attempt; the
/// start and the readiness event the owner's case records and the start event the client's case
/// records, which are no exit events; and the owner's recorded exit event twice more, once under
/// another profile and once under a role that no receipt of the judgment holds, which are exit
/// events of no recorded case of the judged profile. All six stand behind the planted lines:
/// the three that the receipts record equal the planted ones, whose places decide, so a copy
/// of a recorded start event behind its case's exit event is no
/// defect. The judge asks each log for the events
/// the receipts record and compares no log with another. A judge that refuses a receipt whose log
/// differs from another receipt's log refuses the later judgments, and so does one that compares
/// the exit events of the two logs, one that reads an event of another kind as an exit event, and
/// one that takes an exit event of another profile for a second attempt. A judge that holds the
/// exit events of two roles to one clock, their readings in the order of their ordinals,
/// refuses every judgment of the case.
#[test]
fn one_run_s_pair_keeps_its_credit_under_two_directories_whose_logs_differ() {
    let [owner, client] = pair();
    let both = [
        owner,
        later_by(&on_a_host_of_its_own(&client), 5_000_000_000),
    ];
    let stamps = both.each_ref().map(|receipt| {
        let exit = parsed(&event_line(receipt, "end"));
        ["ordinal", "monotonic_ns"].map(|key| {
            let stamp = json::text(member(object(&exit), key));
            stamp.parse::<u64>().expect("a stamp is a count")
        })
    });
    let [
        [owner_ordinal, owner_reading],
        [client_ordinal, client_reading],
    ] = stamps;
    assert!(
        client_ordinal < owner_ordinal && owner_reading < client_reading,
        "the client's exit event has the lower ordinal and the higher reading: {stamps:?}"
    );
    let starts = [event_line(&both[0], "start"), event_line(&both[1], "start")];
    let (_written, head, [[owner, _], [_, client]]) = laid_twice([both.clone(), both.clone()]);
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        credited,
        "the two logs hold the same lines"
    );
    let log = log_beside(&client);
    let events = planted_log(&log);
    let ended =
        |line: &&str| line.contains(r#""kind": "end""#) && line.contains(r#""role": "client""#);
    let ended = events.lines().find(ended).expect("the client's end event");
    let more = [ended.to_owned(), event_line(&both[0], "ready")];
    for host in ["node.recorded", "node.client"] {
        let named = format!(r#""host": "{host}""#);
        assert!(events.contains(&named), "{host}: {events}");
    }
    let exit = owner_exit(&events);
    let elsewhere = [
        exit.replacen(r#""profile": "host-pair""#, r#""profile": "ena-pair""#, 1),
        exit.replacen(r#""role": "owner""#, r#""role": "reader""#, 1),
    ];
    for other in &elsewhere {
        assert_ne!(
            other, exit,
            "the owner's exit event names its profile and role"
        );
    }
    let more = more.iter().chain(&elsewhere);
    let more: Vec<&str> = more.map(String::as_str).collect();
    let fuller = format!("{events}{}\n{}\n", starts.join("\n"), more.join("\n"));
    fs::write(&log, fuller).expect("the log is written");
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        credited,
        "the client's log holds six events more"
    );
    assert_eq!(
        judged_over(&head, [&client, &owner]),
        credited,
        "the client's receipt first"
    );
}

/// The judge's reason for the receipt `receipt` of the role `role`, whose log holds an `end`
/// event of the role `other` that does not equal the one that role's receipt is held to.
fn ended_otherwise(role: &str, receipt: &Path, other: &str) -> String {
    let log = shown(&log_beside(receipt));
    format!(
        "role {role} uncredited by its run's files: the observer's log {log} holds more than one \
         attempt: an end event of role {other} other than the one its receipt is held to"
    )
}

/// A role's `end` event is the lane's word for the role's run, and each log of a judgment holds
/// the run's events. One run's pair under two artifacts directories credits. With the status of
/// the owner's `end` event changed to 5 in the client's log alone, the owner's own log still
/// ends the owner with 0, and the pair is refused in both orders of the receipts by one reason,
/// the client's: its log holds an `end` event of the owner's role other than the one the
/// owner's receipt is held to. A judge that compares the `end` events of a role within one log
/// alone credits the pair, since each log holds one. With the owner's `end` event gone from the
/// client's log alone, and then with that event ahead of the owner's exit event there, every
/// other line as the run left it, the pair is refused in both orders by the client's one
/// reason: its log does not hold the owner's `end` event behind the owner's last exit event. So
/// it is with that event as the log's last line and no line feed behind it, as an append that
/// failed within its line leaves it. A
/// judge that asks a peer's log only for no other `end` event of the role credits all three,
/// and one that counts a line with no line feed in a peer's log credits the last.
#[test]
fn a_peer_s_log_that_ends_a_judged_role_otherwise_credits_no_pair() {
    let (_written, head, [[owner, _], [_, client]]) = laid_twice([pair(), pair()]);
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        credited,
        "the two logs hold the same lines"
    );
    let log = log_beside(&client);
    let events = planted_log(&log);
    let ended =
        |line: &&str| line.contains(r#""kind": "end""#) && line.contains(r#""role": "owner""#);
    let ended = events.lines().find(ended).expect("the owner's end event");
    let failed = ended.replacen(r#""status": 0"#, r#""status": 5"#, 1);
    assert_ne!(failed, ended, "the end event holds the status 0");
    fs::write(&log, events.replacen(ended, &failed, 1)).expect("the log is written");
    let refused = refused_by(&[ended_otherwise("client", &client, "owner")]);
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        refused,
        "the owner's end event of the status 5 in the client's log alone"
    );
    assert_eq!(
        judged_over(&head, [&client, &owner]),
        refused,
        "the client's receipt first"
    );
    let exit = owner_exit(&events);
    let without = events.replacen(&format!("{ended}\n"), "", 1);
    let ahead = without.replacen(exit, &format!("{ended}\n{exit}"), 1);
    let place = |events: &str, line: &str| events.lines().position(|held| held == line);
    assert_eq!(place(&without, ended), None, "the end event is gone");
    assert!(
        place(&ahead, ended) < place(&ahead, exit) && place(&events, exit) < place(&events, ended),
        "the end event stands ahead of the owner's exit event, and stood behind it"
    );
    let unended = refused_by(&[format!(
        "role client uncredited by its run's files: the observer's log {} does not hold the end \
         event of role owner behind the exit event of that role's last case",
        shown(&log)
    )]);
    for (what, told) in [
        (
            "the owner's end event is gone from the client's log",
            without.clone(),
        ),
        (
            "the owner's end event stands ahead of its exit event there",
            ahead,
        ),
        (
            "the owner's end event is that log's last line, with no line feed",
            format!("{without}{ended}"),
        ),
    ] {
        fs::write(&log, told).expect("the log is written");
        assert_eq!(judged_over(&head, [&owner, &client]), unended, "{what}");
        assert_eq!(
            judged_over(&head, [&client, &owner]),
            unended,
            "{what}, the client's receipt first"
        );
    }
}

/// One run's pair under two artifacts directories credits. With the owner's log then kept to the
/// owner's own lines, its case's exit event and the role's `end` event, as a copy kept to its own
/// role's lines is, and the client's log whole,
/// the judge refuses the pair by one reason, the owner's, whose log does not hold the client's
/// exit event, in both orders of the receipts: the client's log holds every recorded exit event
/// and gives no reason. A judge that takes one log that holds every recorded exit event for the
/// whole judgment credits the pair. With the owner's `end` event alone gone from the owner's log,
/// and then with that log cut behind the owner's exit event, the judge refuses the pair by the
/// owner's one reason, that its log holds no `end` event of the role, in both orders: a receipt
/// whose role's end leaves a defect takes no part in the comparison of the two. A judge that
/// holds a role's end for a receipt judged alone only credits the first of the two logs, and one
/// that compares the pair whatever the role's end adds a reason to the second.
#[test]
fn a_log_kept_to_its_own_role_s_lines_leaves_its_receipt_alone_refused() {
    let (_written, head, [[owner, _], [_, client]]) = laid_twice([pair(), pair()]);
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(judged_over(&head, [&owner, &client]), credited);
    let log = log_beside(&owner);
    let events = planted_log(&log);
    fs::write(&log, owner_lines(&events)).expect("the log is written");
    let refused = refused_by(&[lacking("owner", &owner, "client", CLIENT_CASE)]);
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        refused,
        "the owner's receipt first"
    );
    assert_eq!(
        judged_over(&head, [&client, &owner]),
        refused,
        "the client's receipt first"
    );
    let unended = refused_by(&[format!(
        "role owner uncredited by its run's files: the observer's log {} holds no end event of \
         the role behind its last case's exit event",
        shown(&log)
    )]);
    let ends =
        |line: &&str| line.contains(r#""role": "owner""#) && line.contains(r#""kind": "end""#);
    let end = events.lines().find(ends).expect("the owner's end event");
    let without = events.replacen(&format!("{end}\n"), "", 1);
    assert_eq!(without.lines().count() + 1, events.lines().count());
    let cut = owner_lines(&without);
    for (kept, said) in [
        (without, "the owner's end event alone is gone"),
        (cut, "the log is cut behind the owner's exit event"),
    ] {
        fs::write(&log, kept).expect("the log is written");
        assert_eq!(judged_over(&head, [&owner, &client]), unended, "{said}");
        assert_eq!(
            judged_over(&head, [&client, &owner]),
            unended,
            "{said}, the client's receipt first"
        );
    }
}

/// One run's pair under two artifacts directories credits, and each log is then held on its own
/// to a peer's whole exit event. In the client's log alone, the owner's exit event gives way to a
/// copy with another `ordinal` and the same host, clock reading, status and names: the client's
/// receipt alone has a reason, that its log does not hold the owner's event. With the recorded
/// event back beside the copy, the client's receipt alone has the reason of a second attempt.
/// The two states hold alike for a copy that differs from the owner's exit event in the
/// diagnostic wall reading `wall_diagnostic` alone.
/// With the client's log as it was and, in the owner's log alone, the client's exit event once
/// more a second later, the owner's receipt alone has that reason. Each holds in both orders of
/// the receipts. A judge that compares an exit event's names and stamps alone credits the first
/// two, one that leaves the wall reading out of the comparison credits the two of its copy,
/// one that reads the first receipt's log for the whole judgment gives two reasons or none,
/// and one that gives every receipt the reason of any log gives two.
#[test]
fn each_log_is_held_on_its_own_to_a_peer_s_whole_exit_event() {
    let (_written, head, [[owner, _], [_, client]]) = laid_twice([pair(), pair()]);
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(judged_over(&head, [&owner, &client]), credited);
    let refused = |reason: String, said: &str| {
        let refused = refused_by(&[reason]);
        assert_eq!(judged_over(&head, [&owner, &client]), refused, "{said}");
        assert_eq!(
            judged_over(&head, [&client, &owner]),
            refused,
            "{said}, the client's receipt first"
        );
    };
    let log = log_beside(&client);
    let whole = planted_log(&log);
    let exit = owner_exit(&whole);
    let renumbered = exit.replacen(r#""ordinal": 10"#, r#""ordinal": 11"#, 1);
    assert_eq!(
        json::line_sorted(&parsed(exit)),
        exit,
        "the log holds the owner's exit event as its members' sorted line"
    );
    let rewalled = retold(&parsed(exit), "wall_diagnostic", &|_| parsed("1.5"));
    let rewalled = json::line_sorted(&rewalled);
    for (copy, said) in [
        (&renumbered, "another ordinal"),
        (&rewalled, "another wall reading"),
    ] {
        assert_ne!(copy, exit, "the owner's exit event under {said}");
        fs::write(&log, whole.replacen(exit, copy, 1)).expect("the log is written");
        refused(
            lacking("client", &client, "owner", OWNER_CASE),
            &format!("the client's log holds the owner's exit event under {said}"),
        );
        fs::write(&log, format!("{whole}{copy}\n")).expect("the log is written");
        refused(
            attempted("client", &client, "owner", OWNER_CASE),
            &format!("the client's log holds the owner's exit event and a copy under {said}"),
        );
    }
    fs::write(&log, &whole).expect("the log is written");
    assert_eq!(judged_over(&head, [&owner, &client]), credited);
    let log = log_beside(&owner);
    let whole = planted_log(&log);
    let ended =
        |line: &&str| line.contains(r#""role": "client""#) && line.contains(r#""kind": "exit""#);
    let ended = whole.lines().find(ended).expect("the client's exit event");
    let later = json::line_sorted(&a_second_later(&parsed(ended)));
    fs::write(&log, format!("{whole}{later}\n")).expect("the log is written");
    refused(
        attempted("owner", &owner, "client", CLIENT_CASE),
        "the owner's log holds the client's exit event once more a second later",
    );
}

/// The killed profile's three receipts laid twice, each set under an artifacts directory of its
/// own with its three exit events and its roles' `end` events in that directory's log, the second
/// set a second later. Each
/// set credits. The first set's client and first owner beside the second set's second owner are
/// refused by three reasons in the order of the roles' names: the two receipts of the first set
/// by the second owner's event, which their log does not hold, and the second owner's by the
/// client's, the first of the two its log does not hold. With the first owner's standard error
/// transcript gone, that receipt has its own defect, ahead of the others' reasons, and takes no
/// part: the client and the second owner keep their reasons, each by the other's event. The
/// second set's client and second owner beside that first owner are refused by its defect alone:
/// the two are of one run, and their log is not asked for the exit event of a receipt that takes
/// no part, which it does not hold. A judge
/// that stops at two receipts, or that holds a log to the events of a receipt with a defect of
/// its own, gives other lines.
#[test]
fn three_receipts_of_two_runs_earn_no_credit_and_one_with_a_defect_takes_no_part() {
    let names = ["killed-client-a", "killed-owner-a", "killed-owner-b"];
    let profile = "host-pair-two-owners-sigkill";
    let mut first = Written::new();
    let second = Written::new();
    let words = ["--profile", profile, "--manifest", "@manifest:killed"];
    let mut head: Vec<OsString> = words.into_iter().map(|token| first.token(token)).collect();
    head.extend([
        OsString::from("--revision"),
        revision_of("killed-owner-a").into(),
    ]);
    let lay = |written: &Written, again: fn(&Value) -> Value| {
        names.map(|name| lay_run(written, name, &again(receipt(name))))
    };
    let sets = [lay(&first, Value::clone), lay(&second, a_second_later)];
    let credited = format!("{profile}: credited on platform row x86_64-nitro-ebs\n");
    for [client, owner, other] in &sets {
        assert_eq!(
            judged_over(&head, [client, owner, other]),
            (0, credited.clone(), String::new())
        );
    }
    let section = |name: &str| object(member(object(receipt(name)), "hardware"));
    let case = |name: &str| {
        string(member(
            object(&array(member(section(name), "cases"))[0]),
            "id",
        ))
    };
    let lacks = |role: &str, receipt: &Path, other: &str, of: &str| {
        let log = shown(&receipt.with_file_name("../observer/k1.jsonl"));
        let case = case(of);
        format!(
            "role {role} uncredited by its run's files: the observer's log {log} does not hold \
             the exit event the receipt of role {other} records for {case}"
        )
    };
    let [[client, owner, _], [later_client, _, other]] = &sets;
    let apart = [
        lacks("client-a", client, "owner-b", "killed-owner-b"),
        lacks("owner-a", owner, "owner-b", "killed-owner-b"),
        lacks("owner-b", other, "client-a", "killed-client-a"),
    ];
    let refused = |reasons: &[String]| {
        let line = format!("{profile}: not credited: {}\n", reasons.join("; "));
        (1, line, String::new())
    };
    assert_eq!(judged_over(&head, [client, owner, other]), refused(&apart));
    assert_eq!(judged_over(&head, [other, owner, client]), refused(&apart));
    let stem = case("killed-owner-a").replace("::", "-");
    let lost = owner.with_file_name(format!("{stem}.stderr"));
    fs::remove_file(&lost).expect("the planted transcript stood");
    let defect = format!(
        "has no standard error transcript at {}: {GONE}",
        shown(&lost)
    );
    let [of_client, _, of_other] = apart;
    let reasons = [
        uncredited("owner-a", case("killed-owner-a"), &defect),
        of_client,
        of_other,
    ];
    assert_eq!(
        judged_over(&head, [client, owner, other]),
        refused(&reasons)
    );
    assert_eq!(
        judged_over(&head, [later_client, owner, other]),
        refused(&reasons[..1]),
        "the second set's two receipts beside the first owner with its defect"
    );
}

/// The stopped owner's receipt records two cases, laid here in the reverse of their recorded
/// order, so that the receipt's order is not the order of the cases' names. With an exit event
/// for each, stamped with a host and a clock reading, it stands in one artifacts directory, and a
/// client's receipt retold under its episode and profile stands in another; each log holds every
/// exit event of both. The reads of each receipt leave no defect and the comparison no reason.
/// With the owner's second exit event gone from the client's log alone, the comparison gives one
/// reason, the client's, by the owner's second case; with both of the owner's exit events gone
/// from it, by the owner's first case, the first in the receipt's order. With
/// both logs whole again and another start event of the owner's second case, at another ordinal, in
/// the client's log alone, the comparison gives one reason, the client's, by the start event of
/// that case that the owner's receipt does not record.
/// With both logs whole
/// again and the `host` gone from the owner's second exit event alone, in the receipt and in both
/// logs, the comparison gives one reason, the owner's, by its second case. A comparison that asks
/// a log for the first recorded exit event of each receipt gives no reason for the second case,
/// one that takes a receipt's cases in the order of their names names the other case where both
/// events are gone, one that holds a receipt's start events to its own log alone gives no
/// reason for the start event, and one that asks a receipt's first case alone for its
/// host and its clock reading gives no reason for the second.
#[test]
fn a_log_is_held_to_every_case_a_peer_records() {
    let first = Written::new();
    let second = Written::new();
    let mut owner = receipt("stopped-owner").clone();
    cases_mut(&mut owner).reverse();
    let mut owner = ended(&owner);
    for (at, case) in cases_mut(&mut owner).iter_mut().enumerate() {
        let end = end_mut(case);
        let reading = u64::try_from(at + 1).expect("a case's place is small");
        end.insert("host", Value::String(Text::from("node.recorded")));
        end.insert("monotonic_ns", Value::Integer(reading.into()));
    }
    // The client's events hold the ordinals 3 to 8, so the owner's second case stands behind
    // them, at 9 and 10: one log gives no two events one ordinal.
    let Value::Object(behind) = &mut cases_mut(&mut owner)[1] else {
        panic!("a recorded case is an object")
    };
    for (key, ordinal) in [("start", 9_u64), ("end", 10)] {
        let Some(Value::Object(event)) = behind.get_mut(key) else {
            panic!("the owner's second case records its {key}")
        };
        event.insert("ordinal", Value::Integer(ordinal.into()));
    }
    let stopped = object(member(object(&owner), "hardware"));
    let episode = string(member(stopped, "episode"));
    let profile = Value::String(Text::from(string(member(stopped, "profile"))));
    let client = of_episode(receipt("paired-client"), episode);
    let client = retold(&client, "profile", &|_| profile.clone());
    let places = [
        lay_run(&first, "owner", &owner),
        lay_run(&second, "client", &client),
    ];
    for (place, other) in [(&places[0], &client), (&places[1], &owner)] {
        let run = place.parent().expect("a receipt stands in a directory");
        planted(run, other);
    }
    let manifest = json::parse(manifest_text("plain")).expect("the manifest is JSON");
    let profiles = object(member(object(&manifest), "profiles"));
    let roles = |profile: &str| object(member(object(member(profiles, profile)), "roles"));
    let declared = [roles("spdk-volume-stop"), roles("host-pair")];
    let compared = |owner: &Object| {
        let sections = [owner, object(member(object(&client), "hardware"))];
        let mut judgment = super::run_files::Judgment::default();
        for at in 0..2 {
            let found = super::run_files::defect(
                &places[at],
                Some(sections[at]),
                Some(declared[at]),
                &mut judgment,
            );
            assert_eq!(
                found.map(|defect| defect.to_string()),
                None,
                "a receipt's own files"
            );
        }
        let reasons = judgment.apart();
        reasons
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<String>>()
    };
    assert_eq!(
        compared(stopped),
        Vec::<String>::new(),
        "each log holds every exit event"
    );
    let log = places[1].with_file_name(format!("../observer/{episode}.jsonl"));
    let whole = planted_log(&log);
    let owned =
        |line: &&str| line.contains(r#""role": "owner""#) && line.contains(r#""kind": "exit""#);
    let owned: Vec<&str> = whole.lines().filter(owned).collect();
    let [first_exit, second_exit] = owned[..] else {
        panic!("the client's log holds the owner's two exit events: {whole}")
    };
    let ids: Vec<&str> = array(member(stopped, "cases"))
        .iter()
        .map(|case| string(member(object(case), "id")))
        .collect();
    assert!(
        ids[0] > ids[1],
        "the receipt's order is not the order of the names: {ids:?}"
    );
    let lacks = |case: &str| {
        format!(
            "role client uncredited by its run's files: the observer's log {} does not hold the \
             exit event the receipt of role owner records for {case}",
            shown(&log)
        )
    };
    let without = |gone: &[&str]| {
        let cut = |log: String, line: &&str| log.replacen(&format!("{line}\n"), "", 1);
        gone.iter().fold(whole.clone(), cut)
    };
    fs::write(&log, without(&[second_exit])).expect("the log is written");
    assert_eq!(
        compared(stopped),
        [lacks(ids[1])],
        "the owner's second exit event is gone from the client's log"
    );
    fs::write(&log, without(&[first_exit, second_exit])).expect("the log is written");
    assert_eq!(
        compared(stopped),
        [lacks(ids[0])],
        "both of the owner's exit events are gone from the client's log"
    );
    fs::write(&log, &whole).expect("the log is written");
    let started = |reading: u64| {
        let Value::Object(mut start) = parsed(second_exit) else {
            panic!("an exit event is an object")
        };
        start.remove("status");
        start.insert("kind", Value::String(Text::from("start")));
        start.insert("monotonic_ns", Value::Integer(reading.into()));
        start.insert("ordinal", Value::Integer((reading + 10).into()));
        json::line_sorted(&Value::Object(start))
    };
    let begun = started(1);
    fs::write(&log, format!("{whole}{begun}\n")).expect("the log is written");
    let restarts = format!(
        "role client uncredited by its run's files: the observer's log {} holds more than one \
         attempt: a start event of role owner for {} other than the one its receipt records",
        shown(&log),
        ids[1]
    );
    assert_eq!(
        compared(stopped),
        [restarts],
        "the client's log holds another start event of the owner's second case"
    );
    fs::write(&log, &whole).expect("the log is written");
    let mut bare = owner.clone();
    let unhosted = {
        let end = end_mut(&mut cases_mut(&mut bare)[1]);
        end.remove("host");
        json::line_sorted(&Value::Object(end.clone()))
    };
    for place in &places {
        let log = place.with_file_name(format!("../observer/{episode}.jsonl"));
        let events = planted_log(&log);
        let changed = events.replacen(second_exit, &unhosted, 1);
        assert_ne!(
            changed, events,
            "the log holds the owner's second exit event"
        );
        fs::write(&log, changed).expect("the log is written");
    }
    let unstamped = format!(
        "role owner uncredited by its run's files: {} records an exit event with no host or no \
         clock reading of its run",
        ids[1]
    );
    assert_eq!(
        compared(object(member(object(&bare), "hardware"))),
        [unstamped],
        "the owner's second exit event holds no host"
    );
}

/// The reads count a witness as the lane's writer counts it, by the rule of Python's `str.count`:
/// matches that do not overlap, and an empty witness ahead of each code point and at the end. A
/// count of overlapping matches gives 2 for the first line, and one of bytes 5 for the third.
#[test]
fn a_witness_is_counted_without_overlap() {
    let count = |text: &str, witness: &str| {
        super::run_files::count(&Text::from(text), &Text::from(witness))
    };
    assert_eq!(count("aaa", "aa"), 1);
    assert_eq!(count("abab ab", "ab"), 3);
    assert_eq!(count("a\u{e9}b", ""), 4);
    assert_eq!(count("", "a"), 0);
}

/// The reads take an observation from a transcript's line as the lane's relay takes it: a line
/// that starts with `observe: ` states the rest, split at its first space into the name and the
/// detail, and a rest without a space is the whole name with an empty detail. A reading that
/// splits at each space cuts a detail of two words, one that strips the line takes the indented
/// one, and one that looks for the words anywhere in the line takes the last.
#[test]
fn an_observation_is_read_from_a_line_as_the_relay_reads_it() {
    let read = super::run_files::observation;
    assert_eq!(
        read("observe: mappings-selected abc"),
        Some(("mappings-selected", "abc"))
    );
    assert_eq!(read("observe: name two words"), Some(("name", "two words")));
    assert_eq!(read("observe: name"), Some(("name", "")));
    assert_eq!(read("observe:  name"), Some(("", "name")));
    assert_eq!(read("observe: "), Some(("", "")));
    assert_eq!(read(" observe: name detail"), None);
    assert_eq!(read("observe:name detail"), None);
    assert_eq!(read("the case says observe: name detail"), None);
}

/// Under a scratch directory whose name holds an apostrophe, a backslash and a byte that is no UTF-8
/// the paired profile credits beside its run's files, and with the owner's standard output
/// transcript gone the judge writes the transcript's path by [`Text::repr`]: between double quotes,
/// the backslash doubled and the byte escaped. A judge that writes the path as it stands between
/// apostrophes gives another line.
#[test]
fn a_run_file_s_path_is_written_by_its_repr() {
    let root = Scratch::new("hardware-lane-judge-quoted");
    let mut name = OsString::from("it's a \\ ");
    name.push(OsStr::from_bytes(b"\xff"));
    let quoted = root.0.join(name);
    let made = fs::DirBuilder::new().mode(0o700).create(&quoted);
    made.expect("the directory is made");
    let (judged, run, _) = paired_in(Written::under(&quoted), |run, _| {
        fs::remove_file(run.join(OWNER_STDOUT)).expect("the planted transcript stood");
    });
    let at = shown(&run.join(OWNER_STDOUT));
    assert!(
        at.starts_with('"') && at.contains(r"/it's a \\ \udcff/"),
        "{at}"
    );
    let defect = format!("has no standard output transcript at {at}: {GONE}");
    let line = format!(
        "host-pair: not credited: {}\n",
        uncredited("owner", OWNER_CASE, &defect)
    );
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (1, line.as_str(), "")
    );
}

/// The credit stands where the transcripts say the same in another form, as the lane's writer
/// reads the two. Standard output holds a declared witness and, behind 90,112 bytes of other
/// lines, the summary line, each line ended by `\r\n`, with white space at both ends. Standard
/// error holds a line with `test result:` behind other words, which is no summary line, and a byte
/// that is no UTF-8. A judge that refuses a transcript for a byte that is no UTF-8, one that takes
/// any line that holds `test result:` for a summary line, one that counts the witnesses in the
/// standard error transcript alone and one that reads a transcript's first 65,536 bytes each
/// refuse here.
#[test]
fn transcripts_that_say_the_same_in_another_form_keep_the_credit() {
    let witness = "owner serving until";
    let (judged, ..) = paired(|run, _| {
        let (stdout, stderr) = (run.join(OWNER_STDOUT), run.join(OWNER_STDERR));
        let summary = fs::read_to_string(&stdout).expect("the planted transcript reads");
        let witnesses = fs::read_to_string(&stderr).expect("the planted transcript reads");
        let moved = witnesses.replacen(&format!("{witness}\n"), "", 1);
        assert_ne!(moved, witnesses, "the planted transcript holds the witness");
        let summary = summary.replace('\n', "\r\n");
        let long = "a line of a long run\r\n".repeat(1 << 12);
        assert!(long.len() > 1 << 16, "more than one buffer of a read");
        let out = format!(" \r\n\t{witness} 7\r\n{long}{summary}\r\n ");
        fs::write(stdout, out).expect("the transcript is written");
        let mut err = format!("note: test result: ok.\n{moved}").into_bytes();
        err.extend_from_slice(b"\xff\n");
        fs::write(stderr, err).expect("the transcript is written");
    });
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (0, CREDITED, "")
    );
}

/// The credit stands where the log says the same in another form: 131,072 empty lines ahead of the
/// events, where a judge that reads the log's first 65,536 bytes finds no event, a line of U+001C
/// alone and a line that is a JSON array are no events, a lone carriage return ends a line, a
/// second line of the owner's exit event is the same event.
#[test]
fn a_log_that_says_the_same_in_another_form_keeps_the_credit() {
    let (judged, ..) = paired(|_, log| {
        let events = planted_log(log);
        let exit = owner_exit(&events);
        let blank = "\n".repeat(1 << 17);
        let more = format!("{blank}{events}\n[]\n\u{1c}\n{exit}\r{exit}\n");
        fs::write(log, more).expect("the log is written");
    });
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (0, CREDITED, "")
    );
}

/// A receipt is decoded by the reader that refuses an object with a member named twice, as
/// each line of the log is. The paired set credits as its run left it. The owner's receipt is
/// then written with its section twice under `hardware`, the run's own and a copy that reads
/// uncredited, in either order of the two, and is refused as no JSON document by the member's
/// name. A judge that keeps the last of two members credits the order that ends on the run's
/// own section. The same holds within an event: with the `kind` of the recorded exit event
/// twice, the run's own value last, the receipt is refused by that member's name, and a judge
/// that refuses a repeated member of the receipt's own object alone credits it.
#[test]
fn a_receipt_that_names_a_member_twice_is_refused_in_either_order() {
    let [owner, client] = pair();
    let (_written, head, [owner_at, client_at]) = laid_once(&[owner.clone(), client]);
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(judged_over(&head, [&owner_at, &client_at]), credited);
    let mut other = owner.clone();
    let Value::Object(top) = &mut other else {
        panic!("the receipt is an object")
    };
    let Some(Value::Object(section)) = top.get_mut("hardware") else {
        panic!("the receipt holds its section")
    };
    section.insert("credited", Value::Bool(false));
    let section = |receipt: &Value| json::text(member(object(receipt), "hardware"));
    let refused = format!(
        "rejected input: the receipt {} is no JSON document: repeated member hardware\n",
        shown(&owner_at)
    );
    let orders = [
        ("the run's own section last", &other, &owner),
        ("the run's own section first", &owner, &other),
    ];
    for (order, first, last) in orders {
        let whole = json::text(last);
        let rest = whole.strip_prefix('{').expect("the receipt is an object");
        let twice = format!("{{\"hardware\": {}, {rest}", section(first));
        fs::write(&owner_at, twice).expect("the receipt is written");
        assert_eq!(
            judged_over(&head, [&owner_at, &client_at]),
            (2, refused.clone(), String::new()),
            "{order}"
        );
    }
    let whole = json::text(&owner);
    let nested = whole.replacen(r#""kind":"exit""#, r#""kind":"start","kind":"exit""#, 1);
    assert_ne!(nested, whole, "the receipt records its exit event");
    fs::write(&owner_at, nested).expect("the receipt is written");
    let refused = format!(
        "rejected input: the receipt {} is no JSON document: repeated member kind\n",
        shown(&owner_at)
    );
    assert_eq!(
        judged_over(&head, [&owner_at, &client_at]),
        (2, refused, String::new()),
        "a member of the recorded exit event twice, the run's own value last"
    );
}

/// The stopped owner's receipt records two cases. With the second case's exit event gone from the
/// log, with that event retold under the first case's id, and with the second case's standard
/// error transcript gone, the judge refuses the receipt by the second case: each recorded case
/// needs files of its own.
#[test]
fn each_recorded_case_needs_files_of_its_own() {
    let section = object(member(object(receipt("stopped-owner")), "hardware"));
    let ids: Vec<&str> = array(member(section, "cases"))
        .iter()
        .map(|case| string(member(object(case), "id")))
        .collect();
    let [first, second] = ids[..] else {
        panic!("the stopped owner records two cases, not {ids:?}");
    };
    let named = |id: &str| format!(r#""case": "{id}""#);
    let transcript = format!("{}.stderr", second.replace("::", "-"));
    for lost in [
        "its event",
        "its event to the first case's id",
        "its transcript",
    ] {
        let mut written = Written::new();
        let args = stopped_args(&mut written, receipt("stopped-owner"));
        let episode = string(member(section, "episode"));
        let change = |run: &Path, log: &Path| {
            if lost == "its transcript" {
                let gone = fs::remove_file(run.join(&transcript));
                return gone.expect("the planted transcript stood");
            }
            let events = planted_log(log);
            let exited = r#""kind": "exit""#;
            let own = |line: &&str| line.contains(&named(second)) && line.contains(exited);
            let event = events
                .lines()
                .find(own)
                .expect("the second case's exit event");
            let other = match lost {
                "its event" => String::new(),
                _ => format!("{}\n", event.replacen(&named(second), &named(first), 1)),
            };
            let without = events.replacen(&format!("{event}\n"), &other, 1);
            assert_ne!(without, events, "the planted log holds the event on a line");
            fs::write(log, without).expect("the log is written");
        };
        let (judged, run, log) = rejudged(&written, &args, STOPPED_CREDITED, episode, change);
        let (lost_at, log) = (shown(&run.join(&transcript)), shown(&log));
        let defect = match lost {
            "its transcript" => {
                format!("has no standard error transcript at {lost_at}: {GONE}")
            }
            _ => format!("has no exit event in the observer's log {log}"),
        };
        let reason = uncredited("owner", second, &defect);
        let line = format!("spdk-volume-stop: not credited: {reason}\n");
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (1, line.as_str(), ""),
            "the second case loses {lost}"
        );
    }
}

/// The judge credits the stopped owner, whose receipt records two cases, only where the first
/// `end` event of the receipt's episode, profile and role behind its last case's exit event holds
/// the integer 0, with no start event of the role between the two. A log with no such event is
/// refused: the event gone, retold as another kind, role, profile or episode, or moved ahead of
/// the last case's exit event. So is a status of 1, -9, `false`, `0.0`, `"0"`, null or none, and
/// an event of the status 5 with one of the status 0 behind it; the status 0 with a 5 behind it,
/// as a later run of the role leaves it, credits. Then two runs of the role under the one
/// episode, the second a later attempt in a run directory of its own: with both whole each
/// receipt credits, and with the earlier run's `end` event gone the earlier receipt is refused
/// by the later run's start event, while the later one credits. A judge that reads an `end`
/// event anywhere in the log credits the moved one; one that compares by Python's `==` or by
/// truthiness credits `false` and `0.0`; one that takes any or the last `end` event of the
/// status 0 credits the 5 ahead of it; one that asks every `end` event of the role for 0 refuses
/// the 5 behind it; and one that reads no start event credits the earlier run by the later run's
/// `end` event. The last exit line once more between an `end` event of 5 and one of 0 is refused
/// by the 5: a judge that holds the role's end to the last line equal to the exit event credits
/// it. A start event of another role, profile or episode between the last exit event and the
/// `end` event keeps the credit, which a judge that takes any start event for the role's loses.
/// Where the log holds, in the place of the start event that the earlier run's receipt records
/// for its first case, another start event of that case, that receipt is refused by the case:
/// the log holds a start event of the case and not the one the receipt records; the later
/// run's receipt, whose own start events the log holds, credits. The `end` event counts on a
/// line that a line feed ends, alone or behind a
/// carriage return, and not on a line that a lone carriage return ends or that nothing ends,
/// while lone carriage returns behind the cases' four events keep the credit: a judge that reads a
/// lone carriage return as a line feed credits the event behind one, and one that ends no line
/// at a lone carriage return cannot read that last log.
#[test]
fn the_first_end_event_behind_a_role_s_last_case_decides_and_holds_the_status_0() {
    let mut written = Written::new();
    let args = stopped_args(&mut written, receipt("stopped-owner"));
    let section = object(member(object(receipt("stopped-owner")), "hardware"));
    let episode = string(member(section, "episode"));
    let log = resolved(&written.scratch.0).join(format!("../observer/{episode}.jsonl"));
    let whole = planted_log(&log);
    let [begun, first, next, last, end] = whole.lines().collect::<Vec<_>>()[..] else {
        panic!("the planted log holds each case's two events and the role's end event: {whole}")
    };
    let cases = format!("{begun}\n{first}\n{next}\n{last}\n");
    let judged = |args: &[OsString]| {
        let judged = run_judge(args, |_: &Value| Ok(()), "", &Cell::new(0));
        (judged.code, judged.out, judged.err)
    };
    let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
    let at = shown(&log);
    let refused = |reason: String| {
        let role = "role owner uncredited by its run's files";
        let line = format!("spdk-volume-stop: not credited: {role}: {reason}\n");
        (1, line, String::new())
    };
    let none = || {
        refused(format!(
            "the observer's log {at} holds no end event of the role behind its last case's exit \
             event"
        ))
    };
    let told = |from: &str, to: &str| {
        let told = end.replacen(from, to, 1);
        assert_ne!(told, end, "the end event holds {from}");
        format!("{told}\n")
    };
    let mut rows = vec![("no end event", String::new(), none())];
    for (from, to) in [
        (r#""kind": "end""#, r#""kind": "ended""#),
        (r#""role": "owner""#, r#""role": "owner-b""#),
        ("spdk-volume-stop", "spdk-volume"),
        (episode, "e0"),
    ] {
        rows.push((from, told(from, to), none()));
    }
    let of_status = |status: &str| {
        let status = format!(r#""status": {status}"#);
        told(r#""status": 0"#, &status)
    };
    let by_status = |shown: &str| {
        refused(format!(
            "the role ended with the status {shown}, not 0, by its end event in the observer's log \
             {at}"
        ))
    };
    for (status, shown) in [
        ("1", "1"),
        ("-9", "-9"),
        ("false", "False"),
        ("0.0", "0.0"),
        (r#""0""#, "'0'"),
        ("null", "None"),
    ] {
        rows.push((status, of_status(status), by_status(shown)));
    }
    let unstated = told(r#", "status": 0"#, "");
    rows.push(("no status", unstated, by_status("None")));
    let five = of_status("5");
    rows.push(("a 5 ahead of a 0", format!("{five}{end}\n"), by_status("5")));
    rows.push((
        "a 0 ahead of a 5",
        format!("{end}\n{five}"),
        credited.clone(),
    ));
    for (what, behind, expected) in [
        ("a line feed behind the end event", "\n", credited.clone()),
        (
            "a carriage return and a line feed",
            "\r\n",
            credited.clone(),
        ),
        ("a lone carriage return behind it", "\r", none()),
        ("nothing behind it", "", none()),
    ] {
        rows.push((what, format!("{end}{behind}"), expected));
    }
    for (what, ends, expected) in rows {
        fs::write(&log, format!("{cases}{ends}")).expect("the log is written");
        assert_eq!(judged(&args), expected, "{what}");
    }
    let returns = cases.replace('\n', "\r");
    fs::write(&log, format!("{returns}{end}\n")).expect("the log is written");
    assert_eq!(judged(&args), credited, "lone carriage returns elsewhere");
    let again = format!("{cases}{five}{last}\n{end}\n");
    fs::write(&log, again).expect("the log is written");
    let repeated = "the last exit line once more between a 5 and a 0";
    assert_eq!(judged(&args), by_status("5"), "{repeated}");
    for (from, to) in [
        (r#""role": "owner""#, r#""role": "owner-b""#),
        ("spdk-volume-stop", "spdk-volume"),
        (episode, "e0"),
    ] {
        let other = started(last).replacen(from, to, 1);
        assert_ne!(other, started(last), "the start event holds {from}");
        fs::write(&log, format!("{cases}{other}\n{end}\n")).expect("the log is written");
        assert_eq!(judged(&args), credited, "a start event of another {from}");
    }
    let moved = format!("{begun}\n{first}\n{next}\n{end}\n{last}\n");
    fs::write(&log, moved).expect("the log is written");
    assert_eq!(
        judged(&args),
        none(),
        "the end event ahead of the last exit"
    );
    fs::write(&log, &whole).expect("the log is written");
    let later = a_later_attempt(&ended(receipt("stopped-owner")));
    let again = lay_run(&written, "again", &later).into_os_string();
    let both = planted_log(&log);
    let rerun = both.strip_prefix(&whole).expect("the later run's lines");
    let mut start = Object::new();
    start.insert("kind", Value::String(Text::from("start")));
    for key in ["episode", "profile", "role"] {
        start.insert(key, member(section, key).clone());
    }
    let start = json::line_sorted(&Value::Object(start));
    let mut later_args = args.clone();
    *later_args.last_mut().expect("the receipt's path") = again;
    fs::write(&log, format!("{whole}{start}\n{rerun}")).expect("the log is written");
    assert_eq!(judged(&args), credited, "the earlier of two whole runs");
    assert_eq!(judged(&later_args), credited, "the later of two whole runs");
    let unended = format!("{cases}{start}\n{rerun}");
    fs::write(&log, unended).expect("the log is written");
    let begun = refused(format!(
        "the observer's log {at} holds a start event of the role between its last case's exit \
         event and its end event"
    ));
    assert_eq!(judged(&args), begun, "the earlier run left no end event");
    assert_eq!(judged(&later_args), credited, "the later run, whole");
    let unended = format!("{}\n{first}\n{next}\n{last}\n{rerun}", started(first));
    fs::write(&log, unended).expect("the log is written");
    let case = string(member(object(&parsed(first)), "case")).to_owned();
    let unheld = refused(format!(
        "{case} records as its start none of the start events the observer's log {at} holds \
         for the case"
    ));
    assert_eq!(
        judged(&args),
        unheld,
        "another start event of the first case in the place of the recorded one"
    );
    assert_eq!(judged(&later_args), credited, "the later run's receipt");
}

/// The judge's line for the stopped owner refused by `reason` over its run's files, and nothing
/// on standard error.
fn stopped_refused(reason: &str) -> (u8, String, String) {
    let role = "role owner uncredited by its run's files";
    let line = format!("spdk-volume-stop: not credited: {role}: {reason}\n");
    (1, line, String::new())
}

/// Two runs of the stopped owner under one episode and one artifacts directory: the judge's
/// arguments ahead of a receipt, each run's receipt path, the log both append to, and three of
/// the lines each run planted there, its two exit events and its `end` event. The start events
/// a run planted are the lines of its receipt's `start` members.
struct TwoRuns {
    _written: Written,
    head: Vec<OsString>,
    receipts: [PathBuf; 2],
    log: PathBuf,
    lines: [[String; 3]; 2],
}

impl TwoRuns {
    /// The log as the judge's line names it for the receipt at `receipt`: joined from the
    /// receipt's own directory.
    fn log_of(&self, receipt: &Path) -> String {
        let name = self.log.file_name().expect("the log has a name");
        let run = resolved(receipt.parent().expect("a receipt stands in a directory"));
        shown(&run.join("..").join("observer").join(name))
    }
}

/// `two_runs` lays `earlier` as the stopped owner's receipt of a first run and `later` as that
/// of a second, in a run directory of its own, each with its run's files.
fn two_runs(earlier: &Value, later: &Value) -> TwoRuns {
    let mut written = Written::new();
    let mut head = stopped_args(&mut written, earlier);
    let own = PathBuf::from(head.pop().expect("the receipt's path"));
    let section = object(member(object(earlier), "hardware"));
    let episode = string(member(section, "episode"));
    let log = resolved(&written.scratch.0).join(format!("../observer/{episode}.jsonl"));
    let first = planted_log(&log);
    let again = lay_run(&written, "again", later);
    let both = planted_log(&log);
    let second = both.strip_prefix(&first).expect("the later run's lines");
    let lines = [first.as_str(), second].map(|run| {
        let started = |line: &&str| line.contains(r#""kind": "start""#);
        let lines = run.lines().filter(|line| !started(line));
        let lines: Vec<String> = lines.map(str::to_owned).collect();
        <[String; 3]>::try_from(lines).expect("two exit events and the end event")
    });
    TwoRuns {
        _written: written,
        head,
        receipts: [own, again],
        log,
        lines,
    }
}

/// The start event of the case whose exit event is the line `exit`, as a line of the log: the
/// same members under the kind `start`, with no status.
fn started(exit: &str) -> String {
    let Value::Object(mut event) = parsed(exit) else {
        panic!("an exit event is an object")
    };
    event.insert("kind", Value::String(Text::from("start")));
    event.remove("status");
    json::line_sorted(&Value::Object(event))
}

/// `receipt` with the events of the lines `exits` as the `end` of its recorded cases, in their
/// order, written as the file `name` beside the receipt at `beside`.
fn given_exits(receipt: &Value, exits: &[&String], beside: &Path, name: &str) -> PathBuf {
    let mut given = receipt.clone();
    for (case, exit) in cases_mut(&mut given).iter_mut().zip(exits) {
        let Value::Object(event) = parsed(exit) else {
            panic!("an exit event is an object")
        };
        *end_mut(case) = event;
    }
    let path = beside.with_file_name(name);
    fs::write(&path, json::text(&given)).expect("the receipt is written");
    path
}

/// The exit events a receipt records must stand in the log in the receipt's order, with no `end`
/// event of the role between two of them: the stopped owner's receipt, of two cases, credits
/// beside its run's log. With another start event of its second case in the place of the one
/// the receipt records, it is refused by that case. With the first case's two
/// lines moved behind the `end` event
/// the receipt, unchanged, is refused. Two runs in one log, the earlier ended with 0 and the
/// later with 5: the later run's receipt that names the earlier run's last exit event as its
/// last case's is refused; and where the earlier run ended with 5 and the later with 0, so is
/// the earlier run's receipt that names the later run's last exit event. A judge that holds the
/// role's end to the last case's exit event alone credits all three.
#[test]
fn the_recorded_exit_events_stand_in_the_receipt_s_order_within_one_run_of_the_role() {
    let earlier = ended(receipt("stopped-owner"));
    let later = a_later_attempt(&earlier);
    let runs = two_runs(&earlier, &later);
    let [[first, last, end], [first_again, last_again, end_again]] = &runs.lines;
    let [own, again] = &runs.receipts;
    let judged = |log: String, receipt: &Path| {
        fs::write(&runs.log, log).expect("the log is written");
        judged_over(&runs.head, [receipt])
    };
    let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
    let split = |receipt: &Path| {
        stopped_refused(&format!(
            "the observer's log {} does not hold the exit events of the receipt's cases in \
             their order within one run of the role",
            runs.log_of(receipt)
        ))
    };
    let [begun, next] = &start_lines(&earlier)[..] else {
        panic!("the stopped owner records two cases")
    };
    let [begun_again, next_again] = &start_lines(&later)[..] else {
        panic!("the stopped owner records two cases")
    };
    let whole = format!("{begun}\n{first}\n{next}\n{last}\n{end}\n");
    assert_eq!(judged(whole, own), credited, "the run's own log");
    let other = format!("{begun}\n{first}\n{}\n{last}\n{end}\n", started(last));
    let case = string(member(object(&parsed(last)), "case")).to_owned();
    let unheld = stopped_refused(&format!(
        "{case} records as its start none of the start events the observer's log {} holds for \
         the case",
        runs.log_of(own)
    ));
    assert_eq!(judged(other, own), unheld, "the second case's start");
    let moved = format!("{next}\n{last}\n{end}\n{begun}\n{first}\n");
    assert_eq!(
        judged(moved, own),
        split(own),
        "the first case behind the end"
    );
    let five = |end: &String| end.replacen(r#""status": 0"#, r#""status": 5"#, 1);
    let runs_of = |end: String, end_again: String| {
        format!(
            "{begun}\n{first}\n{next}\n{last}\n{end}\n{begun_again}\n{first_again}\n\
             {next_again}\n{last_again}\n{end_again}\n"
        )
    };
    let mixed = given_exits(&later, &[first_again, last], again, "mixed.json");
    assert_eq!(
        judged(runs_of(end.clone(), five(end_again)), &mixed),
        split(&mixed),
        "the later run's receipt with the earlier run's last exit event"
    );
    let mixed = given_exits(&earlier, &[first, last_again], own, "mixed.json");
    assert_eq!(
        judged(runs_of(five(end), end_again.clone()), &mixed),
        split(&mixed),
        "the earlier run's receipt with the later run's last exit event"
    );
}

/// The judge's line for the stopped owner whose log, as the judge's line names it by `log`,
/// holds behind its last case's exit event an `end` event that does not name that exit event.
fn unnamed(log: &str) -> (u8, String, String) {
    stopped_refused(&format!(
        "the observer's log {log} holds an end event of the role behind its last case's exit \
         event that does not name that exit event"
    ))
}

/// The first `end` event behind a role's last recorded exit event must name that exit event:
/// its `last_exit` and the exit event's `ordinal` are integers of one value. The stopped
/// owner's receipt credits beside the log its run left, whose `end` event holds the ordinal of
/// the second case's exit event. It is refused, by a reason that names the log, where that
/// `end` event holds no `last_exit`, a null, the first case's ordinal, the ordinal as a float,
/// as a text or as `true` where the ordinal is 1, and an ordinal one higher; and it is refused
/// so with the status 5 as well, since the link is read ahead of the status. A receipt whose
/// exit events hold no `ordinal` is refused beside an `end` event with no `last_exit` and
/// beside one with a null: an absent ordinal names nothing. A judge that credits an `end`
/// event by its place and status alone credits each of these but the status 5; one that
/// compares the two by Python's `==` credits the float, and `true` beside 1; one that takes an
/// absent link for an absent ordinal credits the receipt without ordinals; and one that reads
/// the status first names the status 5.
#[test]
fn the_end_event_behind_a_role_s_last_case_names_that_case_s_exit_event() {
    let mut written = Written::new();
    let args = stopped_args(&mut written, receipt("stopped-owner"));
    let section = object(member(object(receipt("stopped-owner")), "hardware"));
    let episode = string(member(section, "episode"));
    let log = resolved(&written.scratch.0).join(format!("../observer/{episode}.jsonl"));
    let whole = planted_log(&log);
    let [begun, first, next, last, end] = whole.lines().collect::<Vec<_>>()[..] else {
        panic!("the planted log holds each case's two events and the role's end event: {whole}")
    };
    let cases = format!("{begun}\n{first}\n{next}\n{last}\n");
    let judged = |args: &[OsString]| {
        let judged = run_judge(args, |_: &Value| Ok(()), "", &Cell::new(0));
        (judged.code, judged.out, judged.err)
    };
    let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
    assert_eq!(judged(&args), credited, "the log as the run left it");
    let ordinal = |line: &str| json::text(member(object(&parsed(line)), "ordinal"));
    assert_eq!((ordinal(first), ordinal(last)), ("2".into(), "4".into()));
    let link = r#""last_exit": 4, "#;
    assert!(
        end.contains(link),
        "the end event names the last exit: {end}"
    );
    let at = shown(&log);
    for (what, linked) in [
        ("no link", ""),
        ("a null", r#""last_exit": null, "#),
        ("the first case's ordinal", r#""last_exit": 2, "#),
        ("an ordinal one higher", r#""last_exit": 5, "#),
        ("the ordinal as a float", r#""last_exit": 4.0, "#),
        ("the ordinal as a text", r#""last_exit": "4", "#),
    ] {
        let told = end.replacen(link, linked, 1);
        fs::write(&log, format!("{cases}{told}\n")).expect("the log is written");
        assert_eq!(judged(&args), unnamed(&at), "{what}");
        let five = told.replacen(r#""status": 0"#, r#""status": 5"#, 1);
        assert_ne!(five, told, "the end event holds the status 0");
        fs::write(&log, format!("{cases}{five}\n")).expect("the log is written");
        assert_eq!(judged(&args), unnamed(&at), "{what}, with the status 5");
    }
    // A fixture of numbers that no observer gives: every ordinal three lower, so that the last
    // exit event stands at 1, the one ordinal that `true` equals by Python's `==`. It is held
    // to the reads of the receipt's own files alone, below the judgment of a whole run, and
    // the control shows only that those reads take the numbers.
    let lower = Written::new();
    let numbered = retold(&ended(receipt("stopped-owner")), "ordinal", &|ordinal| {
        let ordinal: i64 = json::text(ordinal).parse().expect("an ordinal is a count");
        parsed(&(ordinal - 3).to_string())
    });
    let place = laid(&resolved(&lower.scratch.0), "owner.json", &numbered);
    let manifest = json::parse(manifest_text("plain")).expect("the manifest is JSON");
    let profiles = object(member(object(&manifest), "profiles"));
    let roles = object(member(
        object(member(profiles, "spdk-volume-stop")),
        "roles",
    ));
    let own_files = || {
        let section = object(member(object(&numbered), "hardware"));
        let mut judgment = super::run_files::Judgment::default();
        let found = super::run_files::defect(&place, Some(section), Some(roles), &mut judgment);
        found.map(|defect| defect.to_string())
    };
    let log = resolved(&lower.scratch.0).join(format!("../observer/{episode}.jsonl"));
    let whole = planted_log(&log);
    assert_eq!(
        own_files(),
        None,
        "the exit events of the ordinals -1 and 1"
    );
    let truth = whole.replacen(r#""last_exit": 1, "#, r#""last_exit": true, "#, 1);
    assert_ne!(truth, whole, "the end event names the ordinal 1");
    fs::write(&log, truth).expect("the log is written");
    let unlinked = format!(
        "role owner uncredited by its run's files: the observer's log {} holds an end event of \
         the role behind its last case's exit event that does not name that exit event",
        shown(&log)
    );
    assert_eq!(own_files(), Some(unlinked), "true beside the ordinal 1");
    let mut bare = Written::new();
    let unnumbered = unstamped(&ended(receipt("stopped-owner")), &["ordinal"]);
    let args = stopped_args(&mut bare, &unnumbered);
    let log = resolved(&bare.scratch.0).join(format!("../observer/{episode}.jsonl"));
    let whole = planted_log(&log);
    let end = whole.lines().last().expect("the role's end event");
    assert!(
        !whole.contains("ordinal") && !end.contains("last_exit"),
        "{whole}"
    );
    let at = shown(&log);
    assert_eq!(judged(&args), unnamed(&at), "no ordinal and no link");
    let null = end.replacen(r#""profile""#, r#""last_exit": null, "profile""#, 1);
    assert_ne!(null, end, "the end event names its profile");
    let exits = whole
        .strip_suffix(&format!("{end}\n"))
        .expect("the end line");
    fs::write(&log, format!("{exits}{null}\n")).expect("the log is written");
    assert_eq!(judged(&args), unnamed(&at), "no ordinal and a null link");
}

/// The observer numbers each event it appends with an integer of its own, and the order judge
/// orders the events a receipt records by those numbers. The stopped owner's receipt records
/// two cases, a start event and an exit event each, at the ordinals 1 to 4, and credits beside
/// the log its run left. Each row changes one ordinal in the receipt and in the log alike, so
/// that the log holds every event the receipt records, each line in its place: the first
/// case's exit event with no ordinal, with the float 2.0 and with the text `2`, its start
/// event with `true`, which Python's `==` takes for the 1 it stood at, and the second case's
/// start event with the 2 of the exit event ahead of it. The judge refuses each by the event:
/// the first four hold no integer, and the last stands behind another event of its ordinal.
/// A judge that passes over an ordinal that is no integer credits the first four, and one that
/// asks only that no ordinal falls credits the last.
#[test]
fn a_recorded_event_holds_an_integer_ordinal_that_no_other_recorded_event_holds() {
    let whole = ended(receipt("stopped-owner"));
    let section = object(member(object(&whole), "hardware"));
    let episode = string(member(section, "episode"));
    let ids: Vec<&str> = array(member(section, "cases"))
        .iter()
        .map(|case| string(member(object(case), "id")))
        .collect();
    let judged = |args: &[OsString]| {
        let judged = run_judge(args, |_: &Value| Ok(()), "", &Cell::new(0));
        (judged.code, judged.out, judged.err)
    };
    let unnumbered = |words: &str, case: &str| {
        stopped_refused(&format!(
            "{words} the receipt of role owner records for {case} holds no integer as its ordinal"
        ))
    };
    let rows = [
        ("no ordinal", 0, "end", None, "the exit event"),
        ("a float", 0, "end", Some("2.0"), "the exit event"),
        ("a text", 0, "end", Some(r#""2""#), "the exit event"),
        ("true for 1", 0, "start", Some("true"), "the start event"),
        ("the ordinal of the event ahead", 1, "start", Some("2"), ""),
    ];
    for (what, at, key, ordinal, words) in rows {
        let mut written = Written::new();
        let args = stopped_args(&mut written, &whole);
        let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
        assert_eq!(judged(&args), credited, "the run as it was left");
        let run = resolved(&written.scratch.0);
        let log = run.join(format!("../observer/{episode}.jsonl"));
        let mut changed = whole.clone();
        let Value::Object(case) = &mut cases_mut(&mut changed)[at] else {
            panic!("a recorded case is an object")
        };
        let Some(Value::Object(event)) = case.get_mut(key) else {
            panic!("the case records its {key}")
        };
        let before = json::line_sorted(&Value::Object(event.clone()));
        match ordinal {
            Some(ordinal) => event.insert("ordinal", parsed(ordinal)),
            None => {
                event.remove("ordinal");
            }
        }
        let after = json::line_sorted(&Value::Object(event.clone()));
        let events = planted_log(&log);
        let told = events.replacen(&before, &after, 1);
        assert_ne!(told, events, "the log holds the event: {what}");
        fs::write(&log, told).expect("the log is written");
        fs::write(run.join("owner.json"), json::text(&changed)).expect("the receipt is written");
        let refused = match words {
            "" => stopped_refused(&format!(
                "the observer's log {} holds the events the receipts record in another order \
                 than their ordinals: the start event of role owner for {} stands behind \
                 another event of its ordinal",
                shown(&log),
                ids[at]
            )),
            words => unnumbered(words, ids[at]),
        };
        assert_eq!(judged(&args), refused, "{what}");
    }
}

/// Two attempts of the stopped owner stand in one log under one episode, the second ten
/// ordinals on. The second ran its cases ahead of the judged attempt's, and its `end` event of
/// the status 0, which names its own last exit event, stands first behind the judged attempt's
/// last exit event. The judged attempt ended with the status 5, behind that event, or left no
/// `end` event at all. Its receipt is refused in both forms, by the reason that the `end` event
/// behind its last exit event does not name that exit event: the event names the other
/// attempt's last exit event. The other attempt's own receipt is refused beside both logs as
/// well: the judged attempt's start events stand between its last exit event and its `end`
/// event. A judge that takes the first `end` event of the role behind a receipt's last exit
/// event by its place credits the failed attempt by the other attempt's end.
#[test]
fn an_end_event_of_another_attempt_earns_a_run_that_ended_otherwise_no_credit() {
    let earlier = ended(receipt("stopped-owner"));
    let later = a_later_attempt(&earlier);
    let runs = two_runs(&earlier, &later);
    let [[first, last, end], [first_again, last_again, end_again]] = &runs.lines;
    let [own, again] = &runs.receipts;
    let [begun, next] = &start_lines(&earlier)[..] else {
        panic!("the stopped owner records two cases")
    };
    let [begun_again, next_again] = &start_lines(&later)[..] else {
        panic!("the stopped owner records two cases")
    };
    let judged = |log: String, receipt: &Path| {
        fs::write(&runs.log, log).expect("the log is written");
        judged_over(&runs.head, [receipt])
    };
    let five = end.replacen(r#""status": 0"#, r#""status": 5"#, 1);
    assert_ne!(&five, end, "the end event holds the status 0");
    let overlapped = format!(
        "{begun_again}\n{first_again}\n{next_again}\n{last_again}\n{begun}\n{first}\n{next}\n\
         {last}\n{end_again}\n"
    );
    for (what, ended) in [
        (
            "the judged attempt ended with the status 5",
            format!("{five}\n"),
        ),
        ("the judged attempt left no end event", String::new()),
    ] {
        let log = format!("{overlapped}{ended}");
        assert_eq!(
            judged(log.clone(), own),
            unnamed(&runs.log_of(own)),
            "{what}"
        );
        let begun = stopped_refused(&format!(
            "the observer's log {} holds a start event of the role between its last case's exit \
             event and its end event",
            runs.log_of(again)
        ));
        assert_eq!(judged(log, again), begun, "{what}: the other attempt");
    }
}

/// The stopped owner's receipt as a run that starts at the clock reading `base` leaves it: each
/// case with the start event and the exit event [`ended`] gives it, every event with the host
/// `node.recorded` and a reading, a case's start one ahead of its exit, and with that reading
/// as its ordinal, so that a later run's events are numbered behind an earlier run's.
fn stamped(base: u64) -> Value {
    let mut stamped = ended(receipt("stopped-owner"));
    for (at, case) in cases_mut(&mut stamped).iter_mut().enumerate() {
        let reading = base + 2 * u64::try_from(at).expect("a case's place is small");
        let Value::Object(case) = case else {
            panic!("a recorded case is an object")
        };
        for (key, reading) in [("start", reading + 1), ("end", reading + 2)] {
            let Some(Value::Object(event)) = case.get_mut(key) else {
                panic!("the case records its {key} event")
            };
            event.insert("host", Value::String(Text::from("node.recorded")));
            event.insert("monotonic_ns", Value::Integer(reading.into()));
            event.insert("ordinal", Value::Integer(reading.into()));
        }
    }
    stamped
}

/// A receipt judged alone is held to the order of each case's own two events on its host's
/// clock. The stopped owner's receipt, each event stamped with a host and a reading, credits
/// beside the log of its run. With the reading of each exit event set below that of its case's
/// start event, in the receipt and in the log alike, the log still holds each start event
/// ahead of its exit event, and the receipt is refused: each exit event reads its host's clock
/// ahead of the start event its case records. That receipt keeps its credit where its start
/// events hold no clock reading and where they name another host, in the receipt and in the
/// log alike: the check compares two stamped events of one host and nothing else. A judge that
/// holds a case's two events to their places in the log alone credits the refused receipt.
#[test]
fn a_receipt_judged_alone_whose_exit_event_reads_ahead_of_its_start_event_is_refused() {
    let judged = |receipt: &Value| {
        let mut written = Written::new();
        let args = stopped_args(&mut written, receipt);
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        (judged.code, judged.out, judged.err)
    };
    let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
    let run = stamped(10);
    assert_eq!(judged(&run), credited, "the run as its clock read");
    let mut early = run.clone();
    for case in cases_mut(&mut early) {
        end_mut(case).insert("monotonic_ns", Value::Integer(0_u64.into()));
    }
    let section = object(member(object(&run), "hardware"));
    let id = string(member(object(&array(member(section, "cases"))[0]), "id"));
    let ahead = stopped_refused(&format!(
        "{id} records an exit event that reads its host's clock ahead of its start event"
    ));
    assert_eq!(judged(&early), ahead, "each exit event reads 0");
    let with_starts = |key: &str, told: &dyn Fn(&Value) -> Value| {
        let mut other = early.clone();
        for case in cases_mut(&mut other) {
            let Value::Object(case) = case else {
                panic!("a recorded case is an object")
            };
            let start = case.get("start").expect("the case records its start");
            let start = retold(start, key, told);
            case.insert("start", start);
        }
        other
    };
    let unread = with_starts("monotonic_ns", &|_| Value::Null);
    assert_eq!(judged(&unread), credited, "start events with no reading");
    let hosted = with_starts("host", &|_| Value::String(Text::from("node.other")));
    assert_eq!(judged(&hosted), credited, "start events of another host");
}

/// The start event each recorded case of `receipt` holds under `start`, as a line of the log.
fn start_lines(receipt: &Value) -> Vec<String> {
    let section = object(member(object(receipt), "hardware"));
    let cases = array(member(section, "cases")).iter();
    cases
        .map(|case| json::line_sorted(member(object(case), "start")))
        .collect()
}

/// Where the log holds the start event a case records, that event and the case's exit event are
/// held to one run of the role. Two runs of the stopped owner stand in one log, each case's start
/// event ahead of its exit event, the earlier run ended with 5 and the later, a hundred readings
/// on, with 0: the later run's receipt credits and the earlier run's is refused by its `end`
/// event. The earlier run's receipt that keeps its own start events and names the later run's
/// exit events, the log standing as it was, is refused by the earlier run's `end` event, which
/// stands between its first case's start event and the exit event it names; with that `end`
/// event gone from the log, as a run that was cut leaves it, the same receipt is refused by the
/// later run's start event of that case. A judge that finds a case's start event and its exit
/// event each by itself credits both by the later run's `end` event of 0, one that reads `end`
/// events alone between the two credits the second, and one that reads start events alone
/// credits the first where the later run's start events are gone from the log. The credit
/// stands for the later run's own receipt where its first case's start line stands twice, an
/// equal repeat, and where a start event of that case under another role, profile or episode
/// stands between its two events.
///
/// A recorded start event that the log's start events of the case do not hold earns no credit
/// either. The earlier run's receipt that names the later run's exit events, with the clock
/// reading of each start event it records set to null, with each `start` null and with no
/// `start` at all, beside the log of both runs as they left it, is refused by its first case:
/// the log holds start events of the case and none is the one the receipt records. So is the
/// receipt that keeps its start events beside a log that holds the later run's alone. A judge
/// that bounds a case's run only where the log holds the recorded start event credits all four
/// by the later run's `end` event of 0. The receipt is refused so as well over a log that holds no
/// start event of its cases, and
/// over one whose only start events stand under another role, profile, episode or case: an exit
/// event whose start event stands in no log is of no run that the log shows.
#[test]
fn a_recorded_start_event_and_its_exit_event_stand_in_one_run_of_the_role() {
    let (earlier, later) = (stamped(0), stamped(100));
    let runs = two_runs(&earlier, &later);
    let [[first, last, end], [first_again, last_again, end_again]] = &runs.lines;
    let [own, again] = &runs.receipts;
    let five = end.replacen(r#""status": 0"#, r#""status": 5"#, 1);
    let [begun, next] = &start_lines(&earlier)[..] else {
        panic!("the stopped owner records two cases")
    };
    let [begun_again, next_again] = &start_lines(&later)[..] else {
        panic!("the stopped owner records two cases")
    };
    let judged = |log: String, receipt: &Path| {
        fs::write(&runs.log, log).expect("the log is written");
        judged_over(&runs.head, [receipt])
    };
    let one = format!("{begun}\n{first}\n{next}\n{last}\n");
    let other = format!("{begun_again}\n{first_again}\n{next_again}\n{last_again}\n{end_again}\n");
    let whole = format!("{one}{five}\n{other}");
    let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
    assert_eq!(judged(whole.clone(), again), credited, "the later run");
    let ended = stopped_refused(&format!(
        "the role ended with the status 5, not 0, by its end event in the observer's log {}",
        runs.log_of(own)
    ));
    assert_eq!(judged(whole.clone(), own), ended, "the earlier run");
    let given = given_exits(&earlier, &[first_again, last_again], own, "given.json");
    let section = object(member(object(&earlier), "hardware"));
    let id = string(member(object(&array(member(section, "cases"))[0]), "id"));
    let split = |between: &str| {
        stopped_refused(&format!(
            "{id} records a start event and an exit event that are not of one run of the role: \
             the observer's log {} holds {between} between the two",
            runs.log_of(&given)
        ))
    };
    assert_eq!(
        judged(whole, &given),
        split("an end event of the role"),
        "the earlier run's start events with the later run's exit events"
    );
    let exits_alone = format!("{first_again}\n{last_again}\n{end_again}\n");
    assert_eq!(
        judged(format!("{one}{five}\n{exits_alone}"), &given),
        split("an end event of the role"),
        "the later run's start events are gone from the log"
    );
    assert_eq!(
        judged(format!("{one}{other}"), &given),
        split("another start event of the case"),
        "the earlier run left no end event"
    );
    let twice = format!("{begun_again}\n{other}");
    assert_eq!(judged(twice, again), credited, "the start line twice");
    for (from, to) in [
        (r#""role": "owner""#, r#""role": "owner-b""#),
        ("spdk-volume-stop", "spdk-volume"),
        (r#""episode": ""#, r#""episode": "x"#),
    ] {
        let foreign = begun.replacen(from, to, 1);
        assert_ne!(&foreign, begun, "the start event holds {from}");
        let between = other.replacen(first_again, &format!("{foreign}\n{first_again}"), 1);
        assert_eq!(
            judged(between, again),
            credited,
            "a start of another {from}"
        );
    }
    let unheld = stopped_refused(&format!(
        "{id} records as its start none of the start events the observer's log {} holds for the \
         case",
        runs.log_of(&given)
    ));
    let restarted = |name: &str, change: &dyn Fn(&mut Object)| {
        let mut other = earlier.clone();
        for case in cases_mut(&mut other) {
            let Value::Object(case) = case else {
                panic!("a recorded case is an object")
            };
            change(case);
        }
        given_exits(&other, &[first_again, last_again], own, name)
    };
    let unread = restarted("unread.json", &|case| {
        let start = case.get("start").expect("the case records its start");
        let start = retold(start, "monotonic_ns", &|_| Value::Null);
        case.insert("start", start);
    });
    let whole = format!("{one}{five}\n{other}");
    assert_eq!(
        judged(whole.clone(), &unread),
        unheld,
        "start events with no reading beside both runs' start events"
    );
    let null = restarted("null.json", &|case| {
        case.insert("start", Value::Null);
    });
    assert_eq!(judged(whole.clone(), &null), unheld, "null start events");
    let absent = restarted("absent.json", &|case| {
        case.remove("start");
    });
    assert_eq!(judged(whole, &absent), unheld, "no start events");
    let later_alone = format!("{first}\n{last}\n{five}\n{other}");
    assert_eq!(
        judged(later_alone, &given),
        unheld,
        "the log holds the later run's start events alone"
    );
    let bare = format!("{first}\n{last}\n{five}\n{exits_alone}");
    for (receipt, what) in [
        (&given, "its own start events"),
        (&null, "null start events"),
    ] {
        assert_eq!(
            judged(bare.clone(), receipt),
            unheld,
            "{what} beside a log with no start event"
        );
    }
    for (from, to) in [
        (r#""role": "owner""#, r#""role": "owner-b""#),
        ("spdk-volume-stop", "spdk-volume"),
        (r#""episode": ""#, r#""episode": "x"#),
        (r#""case": ""#, r#""case": "x"#),
    ] {
        let foreign = [begun_again, next_again].map(|start| {
            let foreign = start.replacen(from, to, 1);
            assert_ne!(&foreign, start, "the start event holds {from}");
            foreign
        });
        let log = format!(
            "{first}\n{last}\n{five}\n{}\n{}\n{exits_alone}",
            foreign[0], foreign[1]
        );
        assert_eq!(
            judged(log, &given),
            unheld,
            "start events of another {from} alone"
        );
    }
}

/// Where the earlier of two runs of the role left no `end` event, the later run's first start
/// event tells the two apart. Two runs of the stopped owner stand in one log, each case's start
/// event ahead of its exit event, the earlier with no `end` event and the later, a hundred
/// readings on, ended with 0. The later run's receipt credits. A receipt that records the
/// earlier run's first case and the later run's second, each with its own start event and its
/// own exit event, the log standing as it was, is refused: the later run's start event of the
/// first case stands between the two exit events it names. A judge that reads `end` events
/// alone between two recorded exit events credits it by the later run's `end` event, and so
/// does one that holds each case's own two events to one run and no more. The same receipt is
/// refused where the later run ran the second case alone: the earlier run's start event of that
/// case stands between the two exit events beside the later run's, which the receipt records,
/// and a judge that passes every start event of the second case there credits it. The later
/// run's receipt keeps its credit where its second case's start line stands twice, and where
/// its first case's start line stands once more between its two
/// exit events, an equal repeat, and where a start event of the first case under another role,
/// profile or episode stands there: a judge that takes every start event of another case than
/// the second's for a rerun refuses these.
#[test]
fn exit_events_of_two_runs_with_no_end_event_between_them_earn_one_receipt_no_credit() {
    let (earlier, later) = (stamped(0), stamped(100));
    let runs = two_runs(&earlier, &later);
    let [[first, last, _], [first_again, last_again, end_again]] = &runs.lines;
    let [own, again] = &runs.receipts;
    let [begun, next] = &start_lines(&earlier)[..] else {
        panic!("the stopped owner records two cases")
    };
    let [begun_again, next_again] = &start_lines(&later)[..] else {
        panic!("the stopped owner records two cases")
    };
    let judged = |log: String, receipt: &Path| {
        fs::write(&runs.log, log).expect("the log is written");
        judged_over(&runs.head, [receipt])
    };
    let one = format!("{begun}\n{first}\n{next}\n{last}\n");
    let other = format!("{begun_again}\n{first_again}\n{next_again}\n{last_again}\n{end_again}\n");
    let whole = format!("{one}{other}");
    let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
    assert_eq!(judged(whole.clone(), again), credited, "the later run");
    let mut mixed = earlier.clone();
    cases_mut(&mut mixed)[1] = cases_mut(&mut later.clone())[1].clone();
    let mixed_at = own.with_file_name("mixed.json");
    fs::write(&mixed_at, json::text(&mixed)).expect("the receipt is written");
    let split = stopped_refused(&format!(
        "the observer's log {} does not hold the exit events of the receipt's cases in their \
         order within one run of the role",
        runs.log_of(&mixed_at)
    ));
    assert_eq!(
        judged(whole, &mixed_at),
        split,
        "the earlier run's first case and the later run's second"
    );
    let second_alone = format!("{one}{next_again}\n{last_again}\n{end_again}\n");
    assert_eq!(
        judged(second_alone, &mixed_at),
        split,
        "the later run ran the second case alone"
    );
    let twice = other.replacen(next_again, &format!("{next_again}\n{next_again}"), 1);
    assert_ne!(twice, other, "the later run's lines hold its second start");
    assert_eq!(
        judged(twice, again),
        credited,
        "the second case's start line twice"
    );
    let repeated = other.replacen(next_again, &format!("{begun_again}\n{next_again}"), 1);
    assert_ne!(
        repeated, other,
        "the later run's lines hold its second start"
    );
    assert_eq!(judged(repeated, again), credited, "an equal repeat");
    for (from, to) in [
        (r#""role": "owner""#, r#""role": "owner-b""#),
        ("spdk-volume-stop", "spdk-volume"),
        (r#""episode": ""#, r#""episode": "x"#),
    ] {
        let foreign = begun.replacen(from, to, 1);
        assert_ne!(&foreign, begun, "the start event holds {from}");
        let between = other.replacen(next_again, &format!("{foreign}\n{next_again}"), 1);
        assert_eq!(
            judged(between, again),
            credited,
            "a start of another {from}"
        );
    }
}

/// A recorded start event that the log holds stands ahead of its case's exit event there. Two
/// runs of the stopped owner stand in one log, each case's start event ahead of its exit event,
/// the earlier ended with 0 and the later, a hundred readings on, with 5: the earlier run's
/// receipt credits and the later run's is refused by its `end` event. The later run's receipt
/// that keeps its own start events and names the earlier run's exit events, the log standing as
/// it was, is refused by its first case, whose start event the log holds behind the exit event
/// it names. That receipt with each start event's reading spelled as an equal float,
/// `101.0` for the log's `101`, is refused by its first case as well, whose start event is then
/// none of the start events the log holds: a number of another type is no copy. A judge that
/// holds the two events to one run only where
/// the start stands ahead of the exit credits the first by the earlier run's `end` event of 0.
#[test]
fn a_recorded_start_event_behind_its_exit_event_in_the_log_earns_no_credit() {
    let (earlier, later) = (stamped(0), stamped(100));
    let runs = two_runs(&earlier, &later);
    let [[first, last, end], [first_again, last_again, end_again]] = &runs.lines;
    let [own, again] = &runs.receipts;
    let five = end_again.replacen(r#""status": 0"#, r#""status": 5"#, 1);
    let [begun, next] = &start_lines(&earlier)[..] else {
        panic!("the stopped owner records two cases")
    };
    let [begun_again, next_again] = &start_lines(&later)[..] else {
        panic!("the stopped owner records two cases")
    };
    let log = format!(
        "{begun}\n{first}\n{next}\n{last}\n{end}\n{begun_again}\n{first_again}\n{next_again}\n\
         {last_again}\n{five}\n"
    );
    fs::write(&runs.log, log).expect("the log is written");
    let judged = |receipt: &Path| judged_over(&runs.head, [receipt]);
    let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
    assert_eq!(judged(own), credited, "the earlier run's receipt");
    let ended = stopped_refused(&format!(
        "the role ended with the status 5, not 0, by its end event in the observer's log {}",
        runs.log_of(again)
    ));
    assert_eq!(judged(again), ended, "the later run's receipt");
    let section = object(member(object(&later), "hardware"));
    let id = string(member(object(&array(member(section, "cases"))[0]), "id"));
    let behind = stopped_refused(&format!(
        "{id} records a start event that the observer's log {} holds behind the exit event the \
         case records",
        runs.log_of(again)
    ));
    let given = given_exits(&later, &[first, last], again, "given.json");
    let integers = fs::read_to_string(&given).expect("the receipt reads");
    let floats = [101, 103]
        .iter()
        .fold(integers.clone(), |receipt, reading| {
            let integer = format!(r#""monotonic_ns":{reading}"#);
            let spelled = receipt.replacen(&integer, &format!("{integer}.0"), 1);
            assert_ne!(spelled, receipt, "a start event reads {reading}");
            spelled
        });
    let floated = again.with_file_name("floats.json");
    fs::write(&floated, floats).expect("the receipt is written");
    let unheld = stopped_refused(&format!(
        "{id} records as its start none of the start events the observer's log {} holds for the \
         case",
        runs.log_of(again)
    ));
    assert_eq!(
        judged(&floated),
        unheld,
        "the earlier run's exit events, the start readings as equal floats"
    );
    assert_eq!(judged(&given), behind, "the earlier run's exit events");
}

/// One run of a role runs its cases one behind the other, so the start event a case records
/// stands in the log behind the exit event of the case the receipt records before it. The
/// stopped owner's receipt, of two cases with their start events, credits beside the log of its
/// run. With the second case's start event moved ahead of the first case's exit event, so that
/// the log reads start, start, exit, exit, and with it moved ahead of the first case's start
/// event as well, the receipt is refused by its second case: the two cases overlap, and no one
/// run of the role left them so. A judge that holds each case's start event ahead of its own
/// exit event, and the exit events to their order, credits both. Those two logs hold the
/// events out of the order of their ordinals as well. A receipt whose second case starts at
/// the ordinal 2 and whose first case exits at 3, beside a log that holds the four events in
/// that order, is refused by the same sentence: a judge that takes an overlap whose ordinals
/// agree with the log's lines credits it.
#[test]
fn a_recorded_case_starts_behind_the_exit_event_of_the_case_recorded_before_it() {
    let run = stamped(0);
    let runs = two_runs(&run, &stamped(100));
    let [[first, last, end], _] = &runs.lines;
    let own = &runs.receipts[0];
    let [begun, next] = &start_lines(&run)[..] else {
        panic!("the stopped owner records two cases")
    };
    let judged = |log: String| {
        fs::write(&runs.log, log).expect("the log is written");
        judged_over(&runs.head, [own.as_path()])
    };
    let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
    assert_eq!(
        judged(format!("{begun}\n{first}\n{next}\n{last}\n{end}\n")),
        credited,
        "one case behind the other"
    );
    let case = string(member(object(&parsed(last)), "case")).to_owned();
    let overlapped = stopped_refused(&format!(
        "{case} records a start event that the observer's log {} holds ahead of the exit event \
         of the case recorded before it",
        runs.log_of(own)
    ));
    assert_eq!(
        judged(format!("{begun}\n{next}\n{first}\n{last}\n{end}\n")),
        overlapped,
        "the second case's start ahead of the first case's exit"
    );
    assert_eq!(
        judged(format!("{next}\n{begun}\n{first}\n{last}\n{end}\n")),
        overlapped,
        "the second case's start ahead of the first case's start"
    );
    // The observer numbers the events as the log holds them: the second case starts at 2 and
    // the first exits at 3, in the receipt and in the log alike.
    let mut crossed = run.clone();
    for (at, key, reading) in [(0, "end", 3_u64), (1, "start", 2)] {
        let Value::Object(case) = &mut cases_mut(&mut crossed)[at] else {
            panic!("a recorded case is an object")
        };
        let Some(Value::Object(event)) = case.get_mut(key) else {
            panic!("the case records its {key}")
        };
        event.insert("monotonic_ns", Value::Integer(reading.into()));
        event.insert("ordinal", Value::Integer(reading.into()));
    }
    let mut written = Written::new();
    let args = stopped_args(&mut written, &crossed);
    let name = runs.log.file_name().expect("the log has a name");
    let log = resolved(&written.scratch.0).join("../observer").join(name);
    let kinds: Vec<String> = planted_log(&log)
        .lines()
        .map(|line| string(member(object(&parsed(line)), "kind")).to_owned())
        .collect();
    assert_eq!(kinds, ["start", "start", "exit", "exit", "end"]);
    let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
    let crossing = stopped_refused(&format!(
        "{case} records a start event that the observer's log {} holds ahead of the exit event \
         of the case recorded before it",
        shown(&log)
    ));
    assert_eq!(
        (judged.code, judged.out, judged.err),
        crossing,
        "the two cases overlap in the order of their ordinals"
    );
}

/// The lane's writer reads a case's `closed` out of the case's output: the role's closing line
/// where the output holds it, and null otherwise. The judge works the same out of the two
/// transcripts and holds the receipt to it. The paired set credits. With the owner's closing
/// line appended to the owner's standard output behind the run, and the receipt as it was, with
/// its null, the owner is refused by both values: the pass refuses a receipt that records the
/// line, so a receipt whose `closed` alone was set back to null is one that the pass takes. A
/// judge that trusts the receipt's `closed` credits it. The owner is refused so as well where
/// the line stands on its standard error with the time it served behind it, as the serving
/// loop writes it: a judge that reads standard output alone, or asks for a line that is the
/// closing line and no more, credits that. The same line in the client's output,
/// whose role declares no closing line, keeps the credit.
#[test]
fn a_closing_line_in_a_case_s_output_that_its_receipt_does_not_record_earns_no_credit() {
    let closing = "close requested by SIGTERM";
    let appended = |transcript: PathBuf| {
        let mut printed = fs::read_to_string(&transcript).expect("the planted transcript reads");
        printed.push_str(&format!("{closing}\n"));
        fs::write(&transcript, printed).expect("the transcript is written");
    };
    refuses(
        "the closing line in the owner's output",
        |run, _| appended(run.join(OWNER_STDOUT)),
        |_, _| {
            let defect =
                format!("records None as its closing line where its transcripts give '{closing}'");
            vec![uncredited("owner", OWNER_CASE, &defect)]
        },
    );
    // The serving loop writes the line on standard error, with the time it served behind it.
    refuses(
        "the closing line within a line of the owner's standard error",
        |run, _| {
            let transcript = run.join(OWNER_STDERR);
            let mut printed = fs::read_to_string(&transcript).expect("the transcript reads");
            printed.push_str(&format!("{closing} after 2.000341s\n"));
            fs::write(&transcript, printed).expect("the transcript is written");
        },
        |_, _| {
            let defect =
                format!("records None as its closing line where its transcripts give '{closing}'");
            vec![uncredited("owner", OWNER_CASE, &defect)]
        },
    );
    let stem = CLIENT_CASE.replace("::", "-");
    let (judged, ..) = paired(|run, _| appended(run.join(format!("{stem}.stdout"))));
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (0, CREDITED, ""),
        "the line in the client's output"
    );
}

/// The lane writes the outcome of its read of a case's mappings file behind the case into the
/// case's exit event: the one digest of both reads, the second digest where it is another, or
/// its word of a read that gave none. The paired set, each exit event with the digest of both
/// reads, credits. With that member gone from the owner's exit event, in the receipt and in
/// the log alike, as a lane that wrote no outcome leaves both, the owner is refused by its
/// case: the equality of the entry's two digests is then the receipt's own word. A judge that
/// holds the entry's digests to the exit event only where the event names one credits it.
#[test]
fn a_case_that_records_a_mappings_digest_needs_the_outcome_of_the_lane_s_read_in_its_exit_event() {
    let (_written, head, [owner, client]) = laid_once(&pair());
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(judged_over(&head, [&owner, &client]), credited);
    let [mut owner, client] = pair();
    let outcome = end_mut(&mut cases_mut(&mut owner)[0]).remove("mappings_unchanged");
    assert!(
        outcome.is_some(),
        "the exit event holds the digest of both reads"
    );
    let (_written, head, [owner, client]) = laid_once(&[owner, client]);
    let defect = "records a mappings digest where its exit event holds no outcome of the lane's \
                  read behind the case";
    let refused = refused_by(&[uncredited("owner", OWNER_CASE, defect)]);
    assert_eq!(judged_over(&head, [&owner, &client]), refused);
}

/// The receipt of a role of the profile `clockbound-host`, whose one case names no mappings
/// file: the stopped owner's first case under that profile's role and case, with no inputs and
/// one line of each declared witness, and with the events [`ended`] gives it. The entry keeps
/// the stopped owner's two digests of a mappings file, and its exit event holds the digest of
/// both reads, as [`unchanged`] writes it.
fn unselected() -> Value {
    const CASE: &str = "storage::portable::segment_v2_tests::the_host_daemon_segment_reads_trusted_within_its_bound";
    let text = |text: &str| Value::String(Text::from(text));
    let mut host = receipt("stopped-owner").clone();
    cases_mut(&mut host).truncate(1);
    let Value::Object(case) = &mut cases_mut(&mut host)[0] else {
        panic!("a recorded case is an object")
    };
    let Some(Value::Array(command)) = case.get_mut("command") else {
        panic!("the case records its command")
    };
    command[2] = text(CASE);
    let mut counts = Object::new();
    let passed = format!("test {CASE} ... ok");
    for witness in [
        passed.as_str(),
        "clockbound: trusted width ",
        "clockbound: realtime within the bound",
    ] {
        counts.insert(witness, Value::Integer(1_u64.into()));
    }
    case.insert("id", text(CASE));
    case.insert("inputs", Value::Object(Object::new()));
    case.insert("witness_counts", Value::Object(counts));
    let Value::Object(top) = &mut host else {
        panic!("the receipt is an object")
    };
    let Some(Value::Object(section)) = top.get_mut("hardware") else {
        panic!("the receipt holds its section")
    };
    section.insert("profile", text("clockbound-host"));
    section.insert("role", text("host"));
    ended(&host)
}

/// The lane writes the outcome of its read behind a case into the case's exit event: the one
/// digest of both reads, or its word of a read that gave none, which is a text and stands
/// beside no digest behind the case. A case that names no mappings file is not held to its
/// two digests by the pass, so the reads alone hold such an entry to its exit event. The
/// receipt of such a case credits with the digest of both reads in its exit event, and with
/// the lane's word in the entry and in the event and no digest behind the case. With the
/// digest of both reads gone and, in the entry and in the exit event alike, a null, `false`,
/// 0 or an empty array under the word's name, the judge refuses it as it refuses an exit
/// event with no outcome; with the lane's word there and the entry's digest behind the case
/// as it was, it refuses it by that word. A judge that takes a member of the word's name for
/// an outcome, whatever it holds, credits all five; one that takes every member but a null
/// credits the last four; and one that holds the word to no end of the entry credits the
/// last. The word stands beside no digest on the other roads either: with the digest of both
/// reads in the exit event and the lane's word beside it, in the entry and in the event
/// alike, the judge refuses it by that word, and so it does where the entry records no digest
/// ahead of the case, a digest behind it and the word. A judge that holds the word to the
/// entry's end only where the event holds no digest of both reads credits the first, and one
/// that holds it so only beside a digest ahead of the case credits the second. The word
/// alone keeps its credit beside them: the entry that records no digest ahead of the case
/// and none behind it, with the word in the entry and in the event.
#[test]
fn a_null_under_the_name_of_the_lane_s_word_is_no_outcome_of_its_read_behind_a_case() {
    let judged = |host: &Value| {
        let mut written = Written::new();
        let words = ["--profile", "clockbound-host"];
        let words = words.into_iter().chain(["--manifest", "@manifest:plain"]);
        let words = words.chain(["--revision", revision_of("stopped-owner")]);
        let mut args: Vec<OsString> = words.map(|token| written.token(token)).collect();
        args.push(written_receipt(&written, "host.json", &json::text(host)));
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        (judged.code, judged.out, judged.err)
    };
    let whole = unselected();
    let line = "clockbound-host: credited on platform row x86_64-nitro-ebs\n";
    let credited = (0, line.to_owned(), String::new());
    assert_eq!(judged(&whole), credited);
    let section = object(member(object(&whole), "hardware"));
    let id = string(member(object(&array(member(section, "cases"))[0]), "id"));
    // The entry and the exit event with `word` under the word's name and no digest of both
    // reads, and the entry with no digest behind the case where `read` does not hold.
    let worded = |word: &str, read: bool| {
        let mut told = whole.clone();
        let Value::Object(case) = &mut cases_mut(&mut told)[0] else {
            panic!("a recorded case is an object")
        };
        case.insert("mappings_unread", parsed(word));
        if !read {
            case.insert("mappings_after", Value::Null);
        }
        let end = end_mut(&mut cases_mut(&mut told)[0]);
        assert!(
            end.remove("mappings_unchanged").is_some(),
            "the exit event holds the digest of both reads"
        );
        end.insert("mappings_unread", parsed(word));
        told
    };
    let refused = |defect: &str| {
        let reason = format!("role host uncredited by its run's files: {id} {defect}");
        let line = format!("clockbound-host: not credited: {reason}\n");
        (1, line, String::new())
    };
    assert_eq!(
        judged(&worded(r#""absent""#, false)),
        credited,
        "the lane's word in the entry and the event, and no digest behind the case"
    );
    let none = "records a mappings digest where its exit event holds no outcome of the lane's \
                read behind the case";
    for word in ["null", "false", "0", "[]"] {
        for read in [true, false] {
            assert_eq!(
                judged(&worded(word, read)),
                refused(none),
                "{word} under the word's name, a digest behind the case: {read}"
            );
        }
    }
    assert_eq!(
        judged(&worded(r#""absent""#, true)),
        refused(
            "records a mappings digest behind the case where its exit event holds the lane's \
             word of a read that gave none: 'absent'"
        ),
        "the lane's word beside a digest behind the case"
    );
    let beside = refused(
        "records a mappings digest behind the case where its exit event holds the lane's word \
         of a read that gave none: 'absent'",
    );
    let mut both = whole.clone();
    let Value::Object(case) = &mut cases_mut(&mut both)[0] else {
        panic!("a recorded case is an object")
    };
    case.insert("mappings_unread", parsed(r#""absent""#));
    end_mut(&mut cases_mut(&mut both)[0]).insert("mappings_unread", parsed(r#""absent""#));
    assert_eq!(
        judged(&both),
        beside,
        "the lane's word beside the digest of both reads"
    );
    let mut unread = worded(r#""absent""#, true);
    let Value::Object(case) = &mut cases_mut(&mut unread)[0] else {
        panic!("a recorded case is an object")
    };
    let Some(Value::Object(mappings)) = case.get_mut("mappings") else {
        panic!("the case records its mappings")
    };
    assert!(
        mappings.remove("sha256").is_some(),
        "the entry records a digest ahead of the case"
    );
    assert_eq!(
        judged(&unread),
        beside,
        "the lane's word beside a digest behind the case and none ahead of it"
    );
    let mut alone = worded(r#""absent""#, false);
    let Value::Object(case) = &mut cases_mut(&mut alone)[0] else {
        panic!("a recorded case is an object")
    };
    let Some(Value::Object(mappings)) = case.get_mut("mappings") else {
        panic!("the case records its mappings")
    };
    assert!(
        mappings.remove("sha256").is_some(),
        "the entry records a digest ahead of the case"
    );
    assert_eq!(
        judged(&alone),
        credited,
        "the lane's word alone, with no digest ahead of the case and none behind it"
    );
}

/// The lane's kill is an event of the log like any other: the lane appends it between the
/// killed case's start event and its exit event and writes it whole into the case's entry as
/// `killed`. The killed set credits beside its run's files. With the `case` of the first
/// owner's `killed` changed in the receipt alone, the pass refuses the owner: the kill it
/// records is of another case than the declared one. With the receipt as the run left it and
/// the kill's line gone from the log, and then with that line moved behind the owner's exit
/// event, the owner is refused by its run's files: the log does not hold the recorded kill
/// within the case's run. A judge that reads a kill from the receipt alone credits all three.
#[test]
fn a_recorded_kill_names_its_case_and_stands_in_the_log_within_the_case_s_run() {
    let mut written = Written::new();
    let tokens = [
        "--profile",
        "host-pair-two-owners-sigkill",
        "--manifest",
        "@manifest:killed",
        "--revision",
        revision_of("killed-owner-a"),
        "@run:killed-client-a",
        "@run:killed-owner-a",
        "@run:killed-owner-b",
    ];
    let args: Vec<OsString> = tokens
        .into_iter()
        .map(|token| written.token(token))
        .collect();
    let judged = || {
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        (judged.code, judged.out, judged.err)
    };
    let profile = "host-pair-two-owners-sigkill";
    let credited = format!("{profile}: credited on platform row x86_64-nitro-ebs\n");
    assert_eq!(judged(), (0, credited, String::new()), "the killed set");
    let holder = resolved(&written.holder.0);
    let place = holder.join("killed-owner-a").join("receipt.json");
    let mut renamed = receipt("killed-owner-a").clone();
    let Value::Object(case) = &mut cases_mut(&mut renamed)[0] else {
        panic!("a recorded case is an object")
    };
    let Some(Value::Object(killed)) = case.get_mut("killed") else {
        panic!("the first owner records its kill")
    };
    killed.insert("case", Value::String(Text::from(CLIENT_CASE)));
    fs::write(&place, json::text(&renamed)).expect("the receipt is written");
    let refused = |reason: &str| {
        let line = format!("{profile}: not credited: role owner-a uncredited by {reason}\n");
        (1, line, String::new())
    };
    assert_eq!(
        judged(),
        refused(&format!(
            "its evidence: {OWNER_CASE} was not killed at its declared point; exit -9"
        )),
        "the kill names another case in the receipt alone"
    );
    let whole = json::text(receipt("killed-owner-a"));
    fs::write(&place, whole).expect("the receipt is written");
    let log = holder.join("killed-owner-a").join("../observer/k1.jsonl");
    let events = planted_log(&log);
    let kill = |line: &&str| line.contains(r#""kind": "killed""#);
    let kill = events.lines().find(kill).expect("the kill's line");
    let unheld = refused(&format!(
        "its run's files: {OWNER_CASE} records the event 'killed' that the observer's log {} does \
         not hold between the case's start event and its exit event",
        shown(&log)
    ));
    let without = events.replacen(&format!("{kill}\n"), "", 1);
    fs::write(&log, &without).expect("the log is written");
    assert_eq!(judged(), unheld, "the kill's line is gone from the log");
    let exit =
        |line: &&str| line.contains(r#""role": "owner-a""#) && line.contains(r#""kind": "exit""#);
    let exit = without
        .lines()
        .find(exit)
        .expect("the first owner's exit event");
    let moved = without.replacen(exit, &format!("{exit}\n{kill}"), 1);
    fs::write(&log, moved).expect("the log is written");
    assert_eq!(judged(), unheld, "the kill's line behind the exit event");
}

/// The lane gives each run of a role one word, which it writes into the run's directory as the
/// file `invocation` and into each event the run appends. The killed set is a recording of a
/// lane that wrote no word, in no event and in no directory, and it credits. Given one word in
/// the first owner's directory and in the start event, the kill and the exit event of its
/// case, in the receipt and in the log alike, it credits as well. It is refused by the kill
/// where the kill alone holds another run's word between a start event and an exit event of
/// the directory's word, and where the kill holds no word between the two; and by the
/// directory where the kill holds a word and the directory holds no file. A judge that holds
/// no kill to a word credits all three, one that reads the kill's word only where the kill
/// holds one credits the second, and one that takes a directory with no file for a lane that
/// wrote no word credits the third. Four forms more are refused: the start event alone, and
/// then the exit event alone, with another word than the kill and the directory, by that
/// event; a word in the directory and none in the three events, by the start event; and the
/// one word in all four places with a carriage return ahead of the line feed of the
/// directory's file, by the file's form. A judge that holds the kill's own word alone credits
/// the first two, and one that takes three events with no word for a lane that wrote none,
/// whatever the directory holds, credits the third.
#[test]
fn a_recorded_kill_is_held_to_the_word_of_its_run_where_the_run_left_one() {
    const WORD: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";
    let profile = "host-pair-two-owners-sigkill";
    // The words of the case's start event, its kill and its exit event, and the directory's.
    let judged = |words: [Option<&str>; 3], file: Option<&str>| {
        let mut written = Written::new();
        let tokens = [
            "--profile",
            profile,
            "--manifest",
            "@manifest:killed",
            "--revision",
            revision_of("killed-owner-a"),
            "@run:killed-client-a",
            "@run:killed-owner-a",
            "@run:killed-owner-b",
        ];
        let args: Vec<OsString> = tokens
            .into_iter()
            .map(|token| written.token(token))
            .collect();
        let run = resolved(&written.holder.0).join("killed-owner-a");
        let log = run.join("../observer/k1.jsonl");
        let mut events = planted_log(&log);
        let mut worded = receipt("killed-owner-a").clone();
        let Value::Object(case) = &mut cases_mut(&mut worded)[0] else {
            panic!("a recorded case is an object")
        };
        for (key, word) in ["start", "killed", "end"].into_iter().zip(words) {
            let Some(Value::Object(event)) = case.get_mut(key) else {
                panic!("the first owner's case records its {key}")
            };
            let before = json::line_sorted(&Value::Object(event.clone()));
            assert!(events.contains(&before), "the log holds the {key} event");
            if let Some(word) = word {
                event.insert("invocation", Value::String(Text::from(word)));
            }
            let after = json::line_sorted(&Value::Object(event.clone()));
            events = events.replacen(&before, &after, 1);
        }
        fs::write(&log, events).expect("the log is written");
        fs::write(run.join("receipt.json"), json::text(&worded)).expect("the receipt is written");
        if let Some(word) = file {
            fs::write(run.join("invocation"), format!("{word}\n")).expect("the word is written");
        }
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        ((judged.code, judged.out, judged.err), run, log)
    };
    let credited = format!("{profile}: credited on platform row x86_64-nitro-ebs\n");
    let credited = (0, credited, String::new());
    let (recorded, ..) = judged([None; 3], None);
    assert_eq!(
        recorded, credited,
        "the recorded set, of a lane that wrote no word"
    );
    let (whole, ..) = judged([Some(WORD); 3], Some(WORD));
    assert_eq!(
        whole, credited,
        "one word in the three events and the directory"
    );
    let refused = |defect: &str| {
        let reason = uncredited("owner-a", OWNER_CASE, &format!("records a kill: {defect}"));
        (
            1,
            format!("{profile}: not credited: {reason}\n"),
            String::new(),
        )
    };
    let unworded = |log: &Path| {
        refused(&format!(
            "the kill that the observer's log {} holds for the case carries another word of its \
             run than the receipt's directory, or none",
            shown(log)
        ))
    };
    let (other, _, log) = judged([Some(WORD), Some(OTHER), Some(WORD)], Some(WORD));
    assert_eq!(other, unworded(&log), "the kill alone holds another word");
    let (none, _, log) = judged([Some(WORD), None, Some(WORD)], Some(WORD));
    assert_eq!(
        none,
        unworded(&log),
        "the kill holds no word between two that do"
    );
    let (bare, run, _) = judged([None, Some(WORD), None], None);
    let absent = format!(
        "the receipt's directory holds no word of its run at {}: {GONE}",
        shown(&run.join("invocation"))
    );
    assert_eq!(
        bare,
        refused(&absent),
        "a worded kill in a directory with no word"
    );
    // The kill holds the directory's word, and one of the events that bound its case another.
    let of_another = |event: &str, log: &Path| {
        refused(&format!(
            "the {event} that the observer's log {} holds for the case carries another word of \
             its run than the receipt's directory, or none",
            shown(log)
        ))
    };
    let (started, _, log) = judged([Some(OTHER), Some(WORD), Some(WORD)], Some(WORD));
    assert_eq!(
        started,
        of_another("start event", &log),
        "the start event alone holds another word"
    );
    let (ended, _, log) = judged([Some(WORD), Some(WORD), Some(OTHER)], Some(WORD));
    assert_eq!(
        ended,
        of_another("exit event", &log),
        "the exit event alone holds another word"
    );
    let (unworded, _, log) = judged([None; 3], Some(WORD));
    assert_eq!(
        unworded,
        of_another("start event", &log),
        "a word in the directory and none in the three events"
    );
    let (formed, run, _) = judged([Some(WORD); 3], Some(&format!("{WORD}\r")));
    let form = format!(
        "the receipt's directory holds no word of its run at {}: the file is no one line of text \
         within 128 bytes",
        shown(&run.join("invocation"))
    );
    assert_eq!(
        formed,
        refused(&form),
        "a carriage return ahead of the line feed of the word's file"
    );
}

/// A recorded kill is judged without a word only where its run's directory holds no entry at
/// the word's name, and a look at that name that fails otherwise does not say so. Over three
/// events that hold no word, the look in a directory that holds no such entry leaves no defect,
/// as a lane that wrote no word leaves it. With a regular file in the directory's place the
/// look fails with the kernel's sentence of a name that is no directory, which it gives to
/// every user; a directory that cannot be searched refuses no process that may search every
/// directory. The kill then has a defect that names the path and that sentence, and a look
/// that takes every error for an absent file leaves none. No run of the judge reaches the
/// look with such an error, since it opens the log and the case's two transcripts through the
/// same directory ahead of it, so the case asks the look itself.
#[test]
fn a_look_at_the_word_s_file_that_fails_otherwise_than_by_its_absence_is_a_defect_of_a_kill() {
    let written = Written::new();
    let event = parsed(r#"{"kind": "killed"}"#);
    let look = |run: &Path| {
        let defect = super::run_files::kill_run(run, "'log'", [&event; 3]);
        defect.map(|defect| defect.to_string())
    };
    assert_eq!(
        look(&written.scratch.0),
        None,
        "a directory with no entry at the word's name"
    );
    let file = written.at("file");
    fs::write(&file, "").expect("the file is written");
    let unseen = format!(
        "the receipt's directory cannot be searched for the word of its run at {}: Not a \
         directory (os error 20)",
        shown(&file.join("invocation"))
    );
    assert_eq!(
        look(&file),
        Some(unseen),
        "a regular file in the directory's place"
    );
}

/// The observer numbers each event it appends, so a log holds no two exit events of a role
/// under one ordinal that differ, and a role's `end` event names its last exit event by that
/// ordinal. The stopped owner's receipt credits beside the log of its run, and still with its
/// last exit line written twice: a line that equals the recorded event is the same event. With
/// an exit event of the last case behind the recorded one that differs from it in its clock
/// reading alone, as another attempt that left no start event would leave it under the same
/// ordinal, the receipt is refused: the `end` event behind the two names the ordinal of both,
/// so it names neither. A judge that takes the `end` event's link by the ordinal alone credits
/// the receipt by the other attempt's end. The same holds of an exit event of the first case
/// under that ordinal, of the first case's status: a judge that looks under the ordinal for
/// another exit event of the last case alone credits that log.
#[test]
fn two_exit_events_of_a_role_under_one_ordinal_leave_its_end_event_naming_neither() {
    let run = stamped(0);
    let runs = two_runs(&run, &stamped(100));
    let [[first, last, end], _] = &runs.lines;
    let own = &runs.receipts[0];
    let [begun, next] = &start_lines(&run)[..] else {
        panic!("the stopped owner records two cases")
    };
    let judged = |log: String| {
        fs::write(&runs.log, log).expect("the log is written");
        judged_over(&runs.head, [own.as_path()])
    };
    let cases = format!("{begun}\n{first}\n{next}\n{last}\n");
    let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
    assert_eq!(judged(format!("{cases}{end}\n")), credited, "the run's log");
    assert_eq!(
        judged(format!("{cases}{last}\n{end}\n")),
        credited,
        "the last exit line once more"
    );
    let other = last.replacen(r#""monotonic_ns": 4"#, r#""monotonic_ns": 9"#, 1);
    assert_ne!(&other, last, "the last exit event reads the clock at 4");
    let twice = stopped_refused(&format!(
        "the observer's log {} holds, under the ordinal of the role's last exit event, another \
         exit event of the role that does not equal it",
        runs.log_of(own)
    ));
    assert_eq!(
        judged(format!("{cases}{other}\n{end}\n")),
        twice,
        "another exit event under the ordinal of the recorded one"
    );
    let sibling = first.replacen(r#""ordinal": 2"#, r#""ordinal": 4"#, 1);
    let sibling = sibling.replacen(r#""monotonic_ns": 2"#, r#""monotonic_ns": 9"#, 1);
    assert!(
        !sibling.contains(r#""ordinal": 2"#) && sibling.contains(r#""monotonic_ns": 9"#),
        "the first case's exit event under the ordinal 4, at another reading: {sibling}"
    );
    assert_eq!(
        judged(format!("{cases}{sibling}\n{end}\n")),
        twice,
        "an exit event of the first case under the ordinal of the last case's"
    );
}

/// The lane looks for a custody notice in a case's output ahead of a kill and withholds the
/// kill where it finds one: a line of either transcript that ends with the words of a park.
/// The judge makes the same look over the transcripts of a case that records a kill. The killed
/// set credits. With a notice appended to the killed owner's standard error behind the run,
/// and then to its standard output, the owner is refused by the transcript that holds it. A
/// judge that reads a kill from the receipt and
/// the log alone credits both. It is refused as well by a notice of another opening that
/// stands ahead of the stream's last line: a judge that looks at a stream's last line alone,
/// or for the whole line of one program, credits that. The credit stands where a line of the
/// killed owner's output
/// holds the words ahead of its end, which is no notice, and where the notice stands in the
/// output of the second owner, whose case records no kill.
#[test]
fn a_recorded_kill_of_a_case_whose_output_holds_a_custody_notice_earns_no_credit() {
    let profile = "host-pair-two-owners-sigkill";
    let tokens = [
        "--profile",
        profile,
        "--manifest",
        "@manifest:killed",
        "--revision",
        revision_of("killed-owner-a"),
        "@run:killed-client-a",
        "@run:killed-owner-a",
        "@run:killed-owner-b",
    ];
    let notice = "kestrike: the device stopped; custody stays held until the host is contained";
    let stem = OWNER_CASE.replace("::", "-");
    let judged = |run: &str, extension: &str, line: &str| {
        let mut written = Written::new();
        let args: Vec<OsString> = tokens
            .into_iter()
            .map(|token| written.token(token))
            .collect();
        let transcript = resolved(&written.holder.0).join(run);
        let transcript = transcript.join(format!("{stem}.{extension}"));
        let mut printed = fs::read_to_string(&transcript).expect("the planted transcript reads");
        printed.push_str(&format!("{line}\n"));
        fs::write(&transcript, printed).expect("the transcript is written");
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        (judged.code, judged.out, judged.err)
    };
    let credited = (
        0,
        format!("{profile}: credited on platform row x86_64-nitro-ebs\n"),
        String::new(),
    );
    let refused = |stream: &str| {
        let defect = format!("records a kill where its {stream} transcript holds a custody notice");
        let reason = uncredited("owner-a", OWNER_CASE, &defect);
        (
            1,
            format!("{profile}: not credited: {reason}\n"),
            String::new(),
        )
    };
    assert_eq!(
        judged("killed-owner-a", "stderr", "a line of its own"),
        credited,
        "a line that is no notice"
    );
    assert_eq!(
        judged("killed-owner-a", "stderr", notice),
        refused("standard error"),
        "a notice in the killed owner's standard error"
    );
    assert_eq!(
        judged("killed-owner-a", "stdout", notice),
        refused("standard output"),
        "a notice in the killed owner's standard output"
    );
    let earlier = "another line; custody stays held until the host is contained\na line behind it";
    assert_eq!(
        judged("killed-owner-a", "stderr", earlier),
        refused("standard error"),
        "a notice of another opening, ahead of the stream's last line"
    );
    assert_eq!(
        judged("killed-owner-a", "stderr", &format!("{notice}, it said")),
        credited,
        "the words ahead of the line's end"
    );
    assert_eq!(
        judged("killed-owner-b", "stderr", notice),
        credited,
        "a notice in the output of a case that records no kill"
    );
}

/// The judge holds the words that end a custody notice again, since the lane's module is built
/// on Linux alone: the lane's source declares them once, as the text the judge reads.
#[test]
fn the_judge_reads_a_custody_notice_by_the_words_the_kill_point_reads() {
    let lane = include_str!("../hardware_run/supervise.rs");
    let declared = format!(
        "pub(super) const NOTICE_END: &str = \"{}\";",
        super::run_files::NOTICE_END
    );
    let lines = lane.lines().filter(|line| *line == declared);
    assert_eq!(lines.count(), 1, "{declared}");
}

/// The lane appends a case's start event ahead of the case and writes it whole into the case's
/// entry, so each case of a whole run records a start event that the log holds. The stopped
/// owner's receipt credits beside the log of its run. Beside a log that holds its two exit
/// events and the role's `end` event and no start event, it is refused by its first case, and
/// beside a log that lacks the second case's start event alone, by its second: an exit event
/// whose start stands in no log is of no run that the log shows. The receipt with each `start`
/// null is refused so as well. A judge that bounds a case's run only where the log holds a
/// start event of the case credits all three.
#[test]
fn a_recorded_case_needs_its_start_event_in_the_log() {
    let run = stamped(0);
    let runs = two_runs(&run, &stamped(100));
    let [[first, last, end], _] = &runs.lines;
    let own = &runs.receipts[0];
    let [begun, next] = &start_lines(&run)[..] else {
        panic!("the stopped owner records two cases")
    };
    let judged = |log: String, receipt: &Path| {
        fs::write(&runs.log, log).expect("the log is written");
        judged_over(&runs.head, [receipt])
    };
    let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
    assert_eq!(
        judged(format!("{begun}\n{first}\n{next}\n{last}\n{end}\n"), own),
        credited,
        "the run's log"
    );
    let unheld = |exit: &str, receipt: &Path| {
        let case = string(member(object(&parsed(exit)), "case")).to_owned();
        stopped_refused(&format!(
            "{case} records as its start none of the start events the observer's log {} holds \
             for the case",
            runs.log_of(receipt)
        ))
    };
    let bare = format!("{first}\n{last}\n{end}\n");
    assert_eq!(
        judged(bare.clone(), own),
        unheld(first, own),
        "a log with no start event"
    );
    assert_eq!(
        judged(format!("{begun}\n{first}\n{last}\n{end}\n"), own),
        unheld(last, own),
        "a log without the second case's start event"
    );
    let mut unstarted = run.clone();
    for case in cases_mut(&mut unstarted) {
        let Value::Object(case) = case else {
            panic!("a recorded case is an object")
        };
        case.insert("start", Value::Null);
    }
    let unstarted = given_exits(&unstarted, &[first, last], own, "unstarted.json");
    assert_eq!(
        judged(bare, &unstarted),
        unheld(first, &unstarted),
        "no start event in the receipt or in the log"
    );
}

/// Each log of a judgment holds the run's events in the order in which the observer numbered
/// them. One run's pair under two artifacts directories credits. With the owner's start event
/// moved behind every other line of the client's log alone, so that it stands there behind the
/// owner's exit event, the pair is refused in both orders of the receipts by one reason, the
/// client's: its log holds the recorded events in another order than their ordinals. The
/// owner's own log holds the start event ahead of the exit event. A judge that holds a case's
/// start event to the log beside its own receipt alone credits the pair.
#[test]
fn a_peer_s_log_that_holds_a_start_event_behind_its_case_s_exit_event_credits_no_pair() {
    let (_written, head, [[owner, _], [_, client]]) = laid_twice([pair(), pair()]);
    let credited = (0, CREDITED.to_owned(), String::new());
    assert_eq!(judged_over(&head, [&owner, &client]), credited);
    let log = log_beside(&client);
    let events = planted_log(&log);
    let start = format!("{}\n", event_line(&pair()[0], "start"));
    let without = events.replacen(&start, "", 1);
    assert_ne!(
        without, events,
        "the planted log holds the owner's start event"
    );
    fs::write(&log, format!("{without}{start}")).expect("the log is written");
    let refused = refused_by(&[format!(
        "role client uncredited by its run's files: the observer's log {} holds the events the \
         receipts record in another order than their ordinals: the start event of role owner \
         for {OWNER_CASE} stands behind an event of a higher ordinal",
        shown(&log)
    )]);
    assert_eq!(judged_over(&head, [&owner, &client]), refused);
    assert_eq!(
        judged_over(&head, [&client, &owner]),
        refused,
        "the client's receipt first"
    );
}

/// A receipt's copy of an event is the log's event only where each number is spelled as the
/// log spells it: the lane writes its copies from the values it appends, so a number of another
/// type is no copy, and a case's `exit` is held to the `status` of its exit event in the same
/// way. The stopped owner's receipt, its events stamped, credits beside the log of
/// its run. With the clock reading of its first exit event spelled as an equal float in the
/// receipt alone, it is refused: the log does not hold the exit event it records. With the
/// reading of its first start event spelled so, it is refused by the start event. With its
/// first case's `exit` spelled `false` for the 0 of the exit event's status, both events as
/// they were, it is refused by both values. A
/// judge that compares a copy with the log's event, and a case's `exit` with that status, by
/// Python's `==` credits all three, and
/// takes a start event so spelled out of its comparison of the two clock readings. The float
/// on the log's side is refused as well: with the first exit event's reading spelled as an
/// equal float in the log alone, the receipt's integer is no copy of it; and with the ordinal
/// that an observation of the paired client names in its `after` spelled so in the log alone,
/// the client is refused by that observation. A judge that reads a float of the log as the
/// integer of its value credits both, and one that compares the types of an event's own
/// members and not those of an object in it credits the second.
#[test]
fn a_copy_of_an_event_with_a_number_of_another_type_is_not_the_log_s_event() {
    let run = stamped(10);
    let section = object(member(object(&run), "hardware"));
    let id = string(member(object(&array(member(section, "cases"))[0]), "id"));
    let judged = |from: &str, to: &str| {
        let mut written = Written::new();
        let args = stopped_args(&mut written, &run);
        let place = Path::new(args.last().expect("the receipt's path"));
        let recorded = fs::read_to_string(place).expect("the receipt reads");
        let spelled = recorded.replacen(from, to, 1);
        assert_eq!(spelled == recorded, from == to, "the receipt holds {from}");
        fs::write(place, spelled).expect("the receipt is written");
        let log = resolved(&written.scratch.0).join("../observer");
        let log = shown(&log.join(format!("{}.jsonl", string(member(section, "episode")))));
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        ((judged.code, judged.out, judged.err), log)
    };
    let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
    assert_eq!(judged("", "").0, credited, "the receipt as the run left it");
    let (exited, log) = judged(r#""monotonic_ns":12"#, r#""monotonic_ns":12.0"#);
    let unheld = format!("{id} records an exit event that is not in the observer's log {log}");
    assert_eq!(
        exited,
        stopped_refused(&unheld),
        "an exit reading as a float"
    );
    let (started, log) = judged(r#""monotonic_ns":11"#, r#""monotonic_ns":11.0"#);
    let unheld = format!(
        "{id} records as its start none of the start events the observer's log {log} holds for \
         the case"
    );
    assert_eq!(
        started,
        stopped_refused(&unheld),
        "a start reading as a float"
    );
    let (status, _) = judged(r#""exit":0"#, r#""exit":false"#);
    let other = format!("{id} exited False by its receipt and 0 by its exit event");
    assert_eq!(status, stopped_refused(&other), "an exit of false");
    let mut written = Written::new();
    let args = stopped_args(&mut written, &run);
    let log = resolved(&written.scratch.0).join("../observer");
    let log = log.join(format!("{}.jsonl", string(member(section, "episode"))));
    let events = planted_log(&log);
    let floated = events.replacen(r#""monotonic_ns": 12,"#, r#""monotonic_ns": 12.0,"#, 1);
    assert_ne!(
        floated, events,
        "the log holds the first exit event's reading"
    );
    fs::write(&log, floated).expect("the log is written");
    let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
    let unheld = format!(
        "{id} records an exit event that is not in the observer's log {}",
        shown(&log)
    );
    assert_eq!(
        (judged.code, judged.out, judged.err),
        stopped_refused(&unheld),
        "an integer reading in the receipt beside an equal float in the log"
    );
    let (_written, head, [owner, client]) = laid_once(&pair());
    let log = log_beside(&client);
    let events = planted_log(&log);
    let frontier = r#""after": {"owner": 2}"#;
    let pressure = |line: &&str| line.contains(r#""name": "pressure""#);
    let pressure = events
        .lines()
        .find(pressure)
        .expect("the log holds the observation");
    let nested = pressure.replacen(frontier, r#""after": {"owner": 2.0}"#, 1);
    assert_ne!(nested, pressure, "the observation names its frontier");
    fs::write(&log, events.replacen(pressure, &nested, 1)).expect("the log is written");
    let unheld = format!(
        "records the event 'pressure' that the observer's log {} does not hold between the \
         case's start event and its exit event",
        shown(&log)
    );
    let refused = refused_by(&[uncredited("client", CLIENT_CASE, &unheld)]);
    assert_eq!(
        judged_over(&head, [&owner, &client]),
        refused,
        "a frontier's ordinal as an equal float in the log alone"
    );
    assert_eq!(
        judged_over(&head, [&client, &owner]),
        refused,
        "that log, the client's receipt first"
    );
}

/// The judge's line over the stopped owner's receipt `receipt`, judged alone beside the log that
/// `relaid` makes of the one its run planted, and that log's path as a reason writes it.
fn stopped_beside(
    receipt: &Value,
    relaid: impl FnOnce(&str) -> String,
) -> ((u8, String, String), String) {
    let mut written = Written::new();
    let args = stopped_args(&mut written, receipt);
    let section = object(member(object(receipt), "hardware"));
    let log = resolved(&written.scratch.0).join("../observer");
    let log = log.join(format!("{}.jsonl", string(member(section, "episode"))));
    fs::write(&log, relaid(&planted_log(&log))).expect("the log is written");
    let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
    ((judged.code, judged.out, judged.err), shown(&log))
}

/// The line of `events` that holds the ordinal `ordinal`, and that line with its clock reading
/// `reading` spelled `spelled`.
fn respelled(events: &str, ordinal: u8, reading: &str, spelled: &str) -> [String; 2] {
    let numbered = format!(r#""ordinal": {ordinal},"#);
    let line = events.lines().find(|line| line.contains(&numbered));
    let line = line.expect("the log holds the ordinal");
    let read = format!(r#""monotonic_ns": {reading},"#);
    let other = line.replacen(&read, &format!(r#""monotonic_ns": {spelled},"#), 1);
    assert_ne!(other, line, "the event reads {reading}");
    [line.to_owned(), other]
}

/// A receipt's copy is the log's event only as the log spells it, and an event of the log that
/// equals a recorded one by value and is spelled otherwise still counts against the receipt: the
/// rules of a case's clock and of its run in the log are asked over such an event as over the
/// copy. The stopped owner's receipt is judged alone, and each row changes its first case, which
/// is not its last.
///
/// The clock. The log holds the first case's start event at the reading 10 and its exit event
/// at the reading 9, and behind it a second exit event of that ordinal at `9.0`, which the
/// receipt records: the case is refused by its clock, and a judge that reads the receipt's two
/// copies alone credits it, since the copy's float is no reading. So is the receipt that
/// records the start event at `10.0` and the exit event at 9 beside a log that holds the start
/// event at 10 ahead of the recorded one. Each of the two keeps its credit where the exit event
/// reads 12: two spellings that read no clock backward are no defect.
///
/// The run. Beside the receipt as the run left it, a start event of the first case that equals
/// the recorded one by value, its reading spelled `11.0`, stands ahead of the run's lines. With
/// an `end` event of the role of the status 5 behind it, the case is refused by that `end`
/// event; with another start event of the case behind it, of another reading, by that start
/// event; and an exit event of the case so spelled ahead of the run's lines refuses the case by
/// its start event, which stands behind it. With such an exit event behind the case's start
/// event and, between it and the recorded one, a start event of the second case of another
/// reading, the receipt is refused by the order of its exit events: the first case ends at
/// the first line that holds its exit event by value, and a start event of the next case
/// behind it that is not the recorded one is another run's. A judge that finds a recorded
/// event by its spelling alone credits all four. The receipt keeps its credit with its first
/// exit line twice in the log, byte for byte, and with a start event spelled otherwise ahead
/// of the
/// recorded one and an exit event spelled otherwise behind the recorded one, no `end` event
/// among them. The float of the log's only integer spelling is still no copy: the receipt that
/// records `12.0` for the log's one exit event at 12 is refused.
#[test]
fn an_event_equal_by_value_and_spelled_otherwise_still_counts_against_its_receipt() {
    let run = stamped(10);
    let section = object(member(object(&run), "hardware"));
    let id = string(member(object(&array(member(section, "cases"))[0]), "id"));
    let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
    // The first case with its start event at the reading `start` and its exit event at `end`.
    let read = |start: Value, end: Value| {
        let mut read = run.clone();
        let Value::Object(case) = &mut cases_mut(&mut read)[0] else {
            panic!("a recorded case is an object")
        };
        let begun = case.get("start").expect("the case records its start");
        let begun = retold(begun, "monotonic_ns", &|_| start.clone());
        case.insert("start", begun);
        end_mut(&mut cases_mut(&mut read)[0]).insert("monotonic_ns", end);
        read
    };
    let whole = |reading: u64| Value::Integer(reading.into());
    let ahead = stopped_refused(&format!(
        "{id} records an exit event that reads its host's clock ahead of its start event"
    ));
    // The integer spelling of the line of `ordinal`, ahead of the float that the receipt records.
    let both = |ordinal: u8, float: &'static str, integer: &'static str| {
        move |events: &str| {
            let [recorded, other] = respelled(events, ordinal, float, integer);
            events.replacen(&recorded, &format!("{other}\n{recorded}"), 1)
        }
    };
    let exited = read(whole(10), Value::Float(9.0));
    assert_eq!(
        stopped_beside(&exited, both(12, "9.0", "9")).0,
        ahead,
        "an exit event at 9 and the recorded one at 9.0, behind a start event at 10"
    );
    let started = read(Value::Float(10.0), whole(9));
    assert_eq!(
        stopped_beside(&started, both(11, "10.0", "10")).0,
        ahead,
        "a start event at 10 and the recorded one at 10.0, ahead of an exit event at 9"
    );
    let exited = read(whole(10), Value::Float(12.0));
    assert_eq!(
        stopped_beside(&exited, both(12, "12.0", "12")).0,
        credited,
        "two spellings of an exit event behind its start event's reading"
    );
    let started = read(Value::Float(10.0), whole(12));
    assert_eq!(
        stopped_beside(&started, both(11, "10.0", "10")).0,
        credited,
        "two spellings of a start event ahead of its exit event's reading"
    );
    let split = |between: &str, log: &str| {
        stopped_refused(&format!(
            "{id} records a start event and an exit event that are not of one run of the role: \
             the observer's log {log} holds {between} between the two"
        ))
    };
    let (ended, log) = stopped_beside(&run, |events| {
        let [_, begun] = respelled(events, 11, "11", "11.0");
        let end = events.lines().last().expect("the role's end event");
        let five = end.replacen(r#""status": 0"#, r#""status": 5"#, 1);
        assert_ne!(five, end, "the end event holds the status 0");
        format!("{begun}\n{five}\n{events}")
    });
    assert_eq!(
        ended,
        split("an end event of the role", &log),
        "a start event spelled otherwise, an end event of 5, and the run"
    );
    let (restarted, log) = stopped_beside(&run, |events| {
        let [_, begun] = respelled(events, 11, "11", "11.0");
        let [_, other] = respelled(events, 11, "11", "7");
        format!("{begun}\n{other}\n{events}")
    });
    assert_eq!(
        restarted,
        split("another start event of the case", &log),
        "a start event spelled otherwise, a start event of another reading, and the run"
    );
    let (behind, log) = stopped_beside(&run, |events| {
        let [_, exited] = respelled(events, 12, "12", "12.0");
        format!("{exited}\n{events}")
    });
    let unordered = format!(
        "{id} records a start event that the observer's log {log} holds behind the exit event \
         the case records"
    );
    assert_eq!(
        behind,
        stopped_refused(&unordered),
        "an exit event spelled otherwise ahead of the run"
    );
    let (rerun, log) = stopped_beside(&run, |events| {
        let [exited, other] = respelled(events, 12, "12", "12.0");
        let [_, next] = respelled(events, 13, "13", "7");
        events.replacen(&exited, &format!("{other}\n{next}\n{exited}"), 1)
    });
    let disordered = format!(
        "the observer's log {log} does not hold the exit events of the receipt's cases in their \
         order within one run of the role"
    );
    assert_eq!(
        rerun,
        stopped_refused(&disordered),
        "an exit event spelled otherwise, a start event of the next case of another reading, \
         and the recorded exit event"
    );
    let (twice, _) = stopped_beside(&run, |events| {
        let [exited, _] = respelled(events, 12, "12", "12.0");
        events.replacen(&exited, &format!("{exited}\n{exited}"), 1)
    });
    assert_eq!(twice, credited, "the first exit line twice, byte for byte");
    let (spelled, _) = stopped_beside(&run, |events| {
        let [_, begun] = respelled(events, 11, "11", "11.0");
        let [exited, other] = respelled(events, 12, "12", "12.0");
        let events = events.replacen(&exited, &format!("{exited}\n{other}"), 1);
        format!("{begun}\n{events}")
    });
    assert_eq!(
        spelled, credited,
        "a start event and an exit event each in two spellings, with no end event among them"
    );
    let floated = read(whole(11), Value::Float(12.0));
    let (unheld, log) = stopped_beside(&floated, |events| {
        let [recorded, only] = respelled(events, 12, "12.0", "12");
        events.replacen(&recorded, &only, 1)
    });
    let lost = format!("{id} records an exit event that is not in the observer's log {log}");
    assert_eq!(
        unheld,
        stopped_refused(&lost),
        "the float of the log's only integer spelling"
    );
}

/// A release's two observations stand ahead of every exit event of the case that equals the
/// recorded one by value. The stopped owner's receipt is read with its first case declared a
/// release, which is not the role's last case: the case records the two observations of its
/// digest between its start event and its exit event, each of the four events with the word
/// of the run's directory, and the reads find no defect beside the log its run planted. With
/// an exit event of the case that equals the recorded one by value, its reading spelled
/// `120.0`, between the two observations, the reads refuse the case by its release: the
/// release's observation stands behind an exit event of the case. Reads that end the case at
/// the first exit event spelled as the copy find no defect there. The same exit event behind
/// the recorded one leaves none.
#[test]
fn a_release_s_observation_behind_an_exit_event_spelled_otherwise_earns_no_credit() {
    const WORD: &str = "0123456789abcdef0123456789abcdef";
    let text = |text: &str| Value::String(Text::from(text));
    // Every ordinal tenfold, so that two observations stand between a start and its exit.
    let mut released = retold(&stamped(10), "ordinal", &|ordinal| {
        let ordinal: u64 = json::text(ordinal).parse().expect("an ordinal is a count");
        Value::Integer((ordinal * 10).into())
    });
    let section = object(member(object(&released), "hardware")).clone();
    let Value::Object(case) = &mut cases_mut(&mut released)[0] else {
        panic!("a recorded case is an object")
    };
    let id = case.get("id").cloned().expect("the case records its id");
    let digest = member(object(member(case, "mappings")), "sha256").clone();
    let mut observed = Vec::new();
    for (name, ordinal) in [("mappings-selected", 111_u64), ("mappings-released", 112)] {
        let mut event = Object::new();
        event.insert("kind", text("observed"));
        for key in ["episode", "profile", "role"] {
            event.insert(key, member(&section, key).clone());
        }
        event.insert("case", id.clone());
        event.insert("name", text(name));
        event.insert("detail", digest.clone());
        event.insert("ordinal", Value::Integer(ordinal.into()));
        event.insert("invocation", text(WORD));
        observed.push(Value::Object(event));
    }
    case.insert("observed", Value::Array(observed));
    for key in ["start", "end"] {
        let Some(Value::Object(event)) = case.get_mut(key) else {
            panic!("the case records its {key} event")
        };
        event.insert("invocation", text(WORD));
    }
    let manifest = json::parse(manifest_text("plain")).expect("the manifest is JSON");
    let profiles = object(member(object(&manifest), "profiles"));
    let profile = object(member(profiles, "spdk-volume-stop"));
    let mut roles = object(member(profile, "roles")).clone();
    let Some(Value::Object(owner)) = roles.get_mut("owner") else {
        panic!("the profile declares its owner")
    };
    let Some(Value::Array(cases)) = owner.get_mut("cases") else {
        panic!("the owner declares its cases")
    };
    let Some(Value::Object(first)) = cases.first_mut() else {
        panic!("the owner declares a first case")
    };
    let inputs = Value::Array(vec![text("KESTRIKE_RELEASE_STATE_DIR")]);
    first.insert("inputs", inputs);
    let written = Written::new();
    let run = resolved(&written.scratch.0);
    planted(&run, &released);
    fs::write(run.join("invocation"), format!("{WORD}\n")).expect("the word is written");
    let episode = string(member(&section, "episode"));
    let log = run.join(format!("../observer/{episode}.jsonl"));
    let events = planted_log(&log);
    let section = object(member(object(&released), "hardware"));
    let read = |events: &str| {
        fs::write(&log, events).expect("the log is written");
        let place = run.join("receipt.json");
        let found =
            super::run_files::defect(&place, Some(section), Some(&roles), &mut Default::default());
        found.map(|defect| defect.to_string())
    };
    assert_eq!(read(&events), None, "the release as its run left it");
    let [exited, other] = respelled(&events, 120, "12", "12.0");
    let line = |name: &str| {
        let named = format!(r#""name": "{name}""#);
        let line = events.lines().find(|line| line.contains(&named));
        line.expect("the log holds the observation").to_owned()
    };
    let release = line("mappings-released");
    let between = events.replacen(&release, &format!("{other}\n{release}"), 1);
    let id = string(&id);
    let unreleased = format!(
        "role owner uncredited by its run's files: {id} is a release by its declared inputs: the \
         observer's log {} does not hold one observation 'mappings-released' of the case with \
         the recorded digest, the selection behind the case's start and ahead of the release, \
         and both ahead of the case's exit",
        shown(&log)
    );
    assert_eq!(
        read(&between),
        Some(unreleased),
        "an exit event spelled otherwise between the two observations"
    );
    let behind = events.replacen(&exited, &format!("{exited}\n{other}"), 1);
    assert_eq!(
        read(&behind),
        None,
        "an exit event spelled otherwise behind the recorded one"
    );
}

/// The exit event of a case whose two reads of its mappings file gave one digest holds that
/// digest as `mappings_unchanged`, and the judge holds the entry's two digests to it. The
/// stopped owner's file stood at its recorded digest through the first case and at another
/// through the second, so each exit event holds its own case's digest. The receipt as such a
/// lane leaves it, each entry with the digest of its case, is refused by the pass, whose two
/// cases record two mappings files. With the second entry's `mappings.sha256` and its
/// `mappings_after` set to the first digest in the receipt alone, the pass finds one file and
/// two equal digests, and the judge refuses by the second case's exit event, which the log
/// holds with the second digest. A judge that takes the entries' digests, or that refuses only
/// an exit event with `mappings_changed`, credits that receipt. The receipt of a run whose file
/// stood at the one digest through both cases credits, each exit event with that digest.
#[test]
fn a_case_s_two_digests_set_in_the_receipt_alone_earn_no_credit_beside_its_exit_event_s_digest() {
    let recorded = ended(receipt("stopped-owner"));
    let section = object(member(object(&recorded), "hardware"));
    let cases = array(member(section, "cases"));
    let first = object(member(object(&cases[0]), "mappings"));
    let first = string(member(first, "sha256")).to_owned();
    let last = string(member(object(&cases[1]), "id")).to_owned();
    let second = "1".repeat(64);
    let left = |entries: [&str; 2], events: [&str; 2]| {
        let mut receipt = recorded.clone();
        for (at, case) in cases_mut(&mut receipt).iter_mut().enumerate() {
            let Value::Object(case) = case else {
                panic!("a recorded case is an object")
            };
            let digest = Value::String(Text::from(entries[at]));
            let Some(Value::Object(mappings)) = case.get_mut("mappings") else {
                panic!("the case records its mappings file")
            };
            mappings.insert("sha256", digest.clone());
            case.insert("mappings_after", digest);
            let Some(Value::Object(end)) = case.get_mut("end") else {
                panic!("the case records its exit event")
            };
            let held = Value::String(Text::from(events[at]));
            end.insert("mappings_unchanged", held);
        }
        receipt
    };
    let judged = |args: &[OsString]| {
        let judged = run_judge(args, |_: &Value| Ok(()), "", &Cell::new(0));
        (judged.code, judged.out, judged.err)
    };
    let mut written = Written::new();
    let events = [first.as_str(), second.as_str()];
    let args = stopped_args(&mut written, &left(events, events));
    let by_the_pass = "spdk-volume-stop: not credited: role owner uncredited by its evidence: the \
                       role's cases record different values for ['mappings']\n";
    assert_eq!(
        judged(&args),
        (1, by_the_pass.to_owned(), String::new()),
        "the receipt as the lane left it"
    );
    let own = PathBuf::from(args.last().expect("the receipt's path"));
    let set_back = left([&first, &first], events);
    fs::write(&own, json::text(&set_back)).expect("the receipt is written");
    let by_the_event = stopped_refused(&format!(
        "{last} records another mappings digest than the lane read: its exit event holds \
         '{second}'"
    ));
    assert_eq!(
        judged(&args),
        by_the_event,
        "the second entry's two digests set to the first"
    );
    let mut written = Written::new();
    let stable = [first.as_str(), first.as_str()];
    let args = stopped_args(&mut written, &left(stable, stable));
    let credited = (0, STOPPED_CREDITED.to_owned(), String::new());
    assert_eq!(judged(&args), credited, "one digest through both cases");
}

/// A receipt copied out of its run directory has no transcript beside it, and the judge refuses it
/// by the first transcript of its first case. The log is found from each receipt's own place as
/// well: with the pair under two artifacts directories, each receipt beside its transcripts and a
/// log of both roles' events, the profile credits, and with the second directory's log gone the
/// judge refuses the client alone, by that log, though the first directory's log still holds the
/// client's event.
#[test]
fn a_receipt_handed_over_away_from_its_run_directory_is_uncredited() {
    let mut written = Written::new();
    let owner = written.token("@receipt:paired-owner");
    let away = Scratch::under(&written.scratch.0, "away");
    let moved = away.0.join("receipt.json");
    fs::copy(&owner, &moved).expect("the receipt is copied");
    let args = credited_args(&mut written, moved.into_os_string());
    let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
    let at = shown(&resolved(&away.0).join(OWNER_STDOUT));
    let defect = format!("has no standard output transcript at {at}: {GONE}");
    let line = format!(
        "host-pair: not credited: {}\n",
        uncredited("owner", OWNER_CASE, &defect)
    );
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (1, line.as_str(), "")
    );

    let mut first = Written::new();
    let second = Written::new();
    let words = ["--profile", "host-pair", "--manifest", "@manifest:plain"];
    let mut args: Vec<OsString> = words.into_iter().map(|token| first.token(token)).collect();
    args.extend([OsString::from("--revision"), paired_revision().into()]);
    args.push(first.token("@receipt:paired-owner"));
    for (written, role) in [(&first, "paired-client"), (&second, "paired-owner")] {
        planted(&written.scratch.0, receipt(role));
    }
    let client = laid(&second.scratch.0, "receipt.json", receipt("paired-client"));
    args.push(client.into_os_string());
    let judged = || run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
    let credited = judged();
    assert_eq!(
        (credited.code, credited.out.as_str(), credited.err.as_str()),
        (0, CREDITED, "")
    );
    let log = resolved(&second.scratch.0).join("../observer/e1.jsonl");
    fs::remove_file(&log).expect("the second directory's log stood");
    let cause = format!("the observer's log {} cannot be read: {GONE}", shown(&log));
    let defect = format!("has no exit event: {cause}");
    let line = format!(
        "host-pair: not credited: {}\n",
        uncredited("client", CLIENT_CASE, &defect)
    );
    let refused = judged();
    assert_eq!(
        (refused.code, refused.out.as_str(), refused.err.as_str()),
        (1, line.as_str(), "")
    );
}

/// The stopped owner's receipt records no exit event, so the case's arguments write it with the
/// exit events [`ended`] gives its cases and plant the same events in the log of its episode: the
/// judge credits the receipt with those events, and not the receipt as recorded. Naming the
/// episode `../observer/<its episode>`, which joined as a path would reach the log planted for its
/// own episode, leaves it uncredited: an episode that is no single file name names no log, and the
/// judge opens none.
#[test]
fn an_episode_that_is_no_file_name_names_no_observer_log() {
    let section = object(member(object(receipt("stopped-owner")), "hardware"));
    let case = string(member(object(&array(member(section, "cases"))[0]), "id"));
    let named = format!("../observer/{}", string(member(section, "episode")));
    let episode = Value::String(Text::from(named.as_str()));
    let defect =
        format!("has no exit event: the receipt's episode '{named}' names no observer log");
    let refused = uncredited("owner", case, &defect);
    for (receipt, code, line) in [
        (
            receipt("stopped-owner").clone(),
            0,
            STOPPED_CREDITED.to_owned(),
        ),
        (
            with_section("stopped-owner", "episode", episode),
            1,
            format!("spdk-volume-stop: not credited: {refused}\n"),
        ),
    ] {
        let mut written = Written::new();
        let args = stopped_args(&mut written, &receipt);
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (code, line.as_str(), "")
        );
    }
}

/// The reads rest on nothing the pass over a receipt's own values has judged. An absent section,
/// `cases` that is no array or an empty one, a case that is no object, an `id` that is no text and
/// an `id` whose stem is no single file name are each a defect of their own, ahead of any file.
#[test]
fn the_reads_refuse_a_section_the_pass_refuses() {
    let receipt = Path::new("/recorded/judged/receipt.json");
    let unlisted = "the receipt records no case";
    let unnamed = |id: &str| format!("a recorded case names no transcript by its id {id}");
    assert_eq!(
        super::run_files::defect(receipt, None, None, &mut Default::default())
            .map(|defect| defect.to_string()),
        Some(format!(
            "role None uncredited by its run's files: {unlisted}"
        ))
    );
    for (cases, defect) in [
        ("5", unlisted.to_owned()),
        ("[]", unlisted.to_owned()),
        ("[7]", unnamed("None")),
        (r#"[{"id": 7}]"#, unnamed("7")),
        (r#"[{"id": "../x"}]"#, unnamed("'../x'")),
        (r#"[{"id": "a/b"}]"#, unnamed("'a/b'")),
    ] {
        let section = parsed(&format!(r#"{{"role": "owner", "cases": {cases}}}"#));
        let found = super::run_files::defect(
            receipt,
            Some(object(&section)),
            None,
            &mut Default::default(),
        );
        assert_eq!(
            found.map(|defect| defect.to_string()),
            Some(format!(
                "role owner uncredited by its run's files: {defect}"
            )),
            "{cases}"
        );
    }
}

/// The reads ask the pass's own rule whether a case ends as a release, and a fault of that rule is
/// a defect of the case. Over the paired owner's receipt with its run's files, the reads find no
/// defect under the roles the manifest declares. With the owner's declared case stripped of its
/// `inputs`, which the pass returns as a fault ahead of every read of a run's files, the reads
/// leave the role uncredited by that fault's sentence. Reads that took a fault for no release
/// would find no defect there.
#[test]
fn a_fault_of_the_release_rule_is_a_defect_of_the_reads() {
    let mut written = Written::new();
    let place = resolved(Path::new(&written.token("@receipt:paired-owner")));
    let section = object(member(object(receipt("paired-owner")), "hardware"));
    let manifest = json::parse(manifest_text("plain")).expect("the manifest is JSON");
    let profiles = object(member(object(&manifest), "profiles"));
    let mut roles = object(member(object(member(profiles, "host-pair")), "roles")).clone();
    let read = |roles: &Object| {
        let found =
            super::run_files::defect(&place, Some(section), Some(roles), &mut Default::default());
        found.map(|defect| defect.to_string())
    };
    assert_eq!(
        read(&roles),
        None,
        "the roles as the manifest declares them"
    );
    let Some(Value::Object(owner)) = roles.get_mut("owner") else {
        panic!("the profile declares its owner")
    };
    let Some(Value::Array(cases)) = owner.get_mut("cases") else {
        panic!("the owner declares its cases")
    };
    let [Value::Object(case)] = cases.as_mut_slice() else {
        panic!("the owner declares one case")
    };
    assert!(
        case.remove("inputs").is_some(),
        "the case declares its inputs"
    );
    assert_eq!(
        read(&roles),
        Some(format!(
            "role owner uncredited by its run's files: {OWNER_CASE} has a release that cannot be \
             judged: the declared case holds no `inputs`"
        ))
    );
}

/// A receipt is read from a regular file alone, and its open waits for no writer. A FIFO with no
/// writer at the receipt's name and a directory there are each refused by the words of an entry
/// that is no regular file, inside the case's bound: a reader that opens the name with a blocking
/// open waits for the FIFO's writer, and the bound fails the case. A receipt named by a descriptor
/// of a regular file is read, and its place is the file's own path, so the run's files are read
/// beside the file: a reader that follows no link at the name refuses it, and one that keeps the
/// descriptor's path as the place looks for the run's files under `/proc`.
#[cfg(target_os = "linux")]
#[test]
fn a_receipt_is_read_from_a_regular_file_alone_and_its_open_waits_for_no_writer() {
    use std::os::fd::AsRawFd;

    let scratch = Scratch::new("hardware-lane-receipt-kind");
    let (pipe, directory) = (scratch.0.join("fifo.json"), scratch.0.join("held.json"));
    crate::control_text::roots_tests::fifo(&pipe);
    fs::create_dir(&directory).expect("the directory is made");
    for path in [pipe, directory] {
        let named = path.clone().into_os_string();
        let read = crate::gameday::test_support::within_deadline("a receipt's read", move || {
            super::read_receipt(&named, 64).map_err(|sentence| sentence.to_string())
        });
        let at = shown(&path);
        let refused = format!("the receipt {at} cannot be read: the entry is no regular file");
        assert_eq!(read.map(drop), Err(refused));
    }
    let receipt = scratch.0.join("receipt.json");
    fs::write(&receipt, r#"{"hardware": {}}"#).expect("the receipt is written");
    let held = fs::File::open(&receipt).expect("the receipt opens");
    let descriptor = OsString::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    let read = super::read_receipt(&descriptor, 16);
    let (place, document) = read.expect("the descriptor's file reads");
    assert_eq!(place, resolved(&receipt));
    let written = json::parse(r#"{"hardware": {}}"#).expect("the receipt is JSON");
    assert_eq!(document, written);
}

/// The judge's sentence for a receipt it cannot open. An entry that is no regular file is refused
/// by the words of such an entry also where its open would fail: a socket at the receipt's name,
/// whose open fails with `ENXIO`. A path that holds no entry keeps the kernel's own sentence for
/// it, which the opener's one answer for an absent path does not carry: a missing file, a path
/// through a regular file and a link to itself each read their own. A judge that gives the
/// open's error for a socket fails the first row, and one that gives every absent path one
/// sentence fails the last two.
#[cfg(target_os = "linux")]
#[test]
fn a_receipt_that_does_not_open_is_refused_by_what_stands_at_its_name() {
    let scratch = Scratch::new("hardware-lane-receipt-absent");
    let socket = scratch.0.join("socket.json");
    let _bound = std::os::unix::net::UnixListener::bind(&socket).expect("the socket is bound");
    let file = scratch.0.join("file");
    fs::write(&file, "").expect("the file is written");
    let looped = scratch.0.join("loop.json");
    std::os::unix::fs::symlink(&looped, &looped).expect("the link is made");
    for (path, cause) in [
        (socket, "the entry is no regular file"),
        (scratch.0.join("missing.json"), GONE),
        (file.join("receipt.json"), "Not a directory (os error 20)"),
        (looped, "Too many levels of symbolic links (os error 40)"),
    ] {
        let read = super::read_receipt(&path.clone().into_os_string(), 64);
        let refused = format!("the receipt {} cannot be read: {cause}", shown(&path));
        assert_eq!(
            read.map(drop).map_err(|sentence| sentence.to_string()),
            Err(refused)
        );
    }
}

/// The judge reads no file of a run past its budget of bytes, and a longer file is a defect in
/// words of its own, with no part of it judged. A receipt of 16 bytes reads at a budget of 16 and
/// is a rejected input at 15, by a sentence with the budget. The owner's standard output
/// transcript, lengthened by one byte past the budget of a transcript, and the log, lengthened
/// one byte past its own, each leave the profile uncredited by the sentence of a file that is
/// longer than its budget: a judge that reads a file to its end credits the transcript, whose
/// added bytes are no line, and names the log by the bytes behind its last line. The three
/// budgets are the host module's, which the lane and the fault controller read by. The whole
/// `judge` hands the receipt's read the budget of a receipt: a receipt of one byte more than
/// 16,777,216, a hole, is a rejected input by the sentence with that number. A judge whose call
/// names a larger bound, or none, reads the hole whole and refuses it as no JSON document, and
/// one whose call names a smaller bound prints another number.
#[cfg(target_os = "linux")]
#[test]
fn a_file_of_a_run_past_the_judge_s_budget_is_a_defect_and_no_part_of_it_is_judged() {
    use super::run_files::{LOG_BYTES, RECEIPT_BYTES, TRANSCRIPT_BYTES};
    use crate::hardware_host as host;

    let budgets = [RECEIPT_BYTES, LOG_BYTES, TRANSCRIPT_BYTES];
    let hosts = [host::RECEIPT_BYTES, host::LOG_BYTES, host::TRANSCRIPT_BYTES];
    assert_eq!(budgets, hosts);
    assert_eq!(budgets, [16_777_216, 67_108_864, 67_108_864]);
    let scratch = Scratch::new("hardware-lane-receipt-budget");
    let receipt = scratch.0.join("receipt.json");
    fs::write(&receipt, r#"{"hardware": {}}"#).expect("the receipt is written");
    let named = receipt.clone().into_os_string();
    let read = |most: usize| {
        let read = super::read_receipt(&named, most);
        read.map(drop).map_err(|sentence| sentence.to_string())
    };
    assert_eq!(read(16), Ok(()));
    let at = shown(&receipt);
    let long = format!("the receipt {at} is longer than 15 bytes");
    assert_eq!(read(15), Err(long));
    let mut written = Written::new();
    let hole = written.at("hole.json");
    let made = fs::File::create(&hole).expect("the hole is made");
    crate::hit_gate::test_support::sparse(&made, 16_777_217);
    let mut args: Vec<OsString> = ["--profile", "host-pair", "--manifest", "@manifest:plain"]
        .into_iter()
        .chain(["--revision", "f"])
        .map(|token| written.token(token))
        .collect();
    let line = format!(
        "rejected input: the receipt {} is longer than 16777216 bytes\n",
        shown(&hole)
    );
    args.push(hole.into_os_string());
    let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (2, line.as_str(), "")
    );
    let lengthened = |path: &Path, budget: usize| {
        let past = u64::try_from(budget).expect("the budget fits") + 1;
        let file = fs::OpenOptions::new().write(true).open(path);
        crate::hit_gate::test_support::sparse(&file.expect("the file opens"), past);
    };
    refuses(
        "the standard output transcript is longer than the budget of a transcript",
        |run, _| lengthened(&run.join(OWNER_STDOUT), TRANSCRIPT_BYTES),
        |run, _| {
            let at = shown(&run.join(OWNER_STDOUT));
            let long = format!(
                "has a standard output transcript at {at} that is longer than 67108864 bytes"
            );
            vec![uncredited("owner", OWNER_CASE, &long)]
        },
    );
    refuses(
        "the log is longer than the budget of a log",
        |_, log| lengthened(log, LOG_BYTES),
        |_, log| {
            let log = shown(log);
            let long = format!(
                "has no exit event: the observer's log {log} is longer than 67108864 bytes"
            );
            let client = uncredited("client", CLIENT_CASE, &long);
            vec![uncredited("owner", OWNER_CASE, &long), client]
        },
    );
}
