//! `roots_command_recorded.json` records frozen-script outcomes for codec startup failures and
//! judge allocation failures.
//!
//! A `codec.` row starts a script under a locale whose codeset has no codec in the script's
//! interpreter. The interpreter writes its diagnostic to standard error and exits 1. The replay
//! starts the built tool as `<binary> <tree> <tool> <arguments>` from the tree's top under the
//! row's environment and compares both streams and the exit status. The diagnostic includes a
//! numeric thread ID. The row uses `<thread>` to match exactly sixteen hexadecimal digits. The
//! replay fails with the locale's name on a host that lacks a locale of [`LOCALES`].
//!
//! An `armed.` row records a judge script's result for a `MemoryError` raised in the stage that
//! `stage` names, under the address space limit and the output streams that `start` names.
//! `broken` is the writing end of a pipe with no reader, `full` is `/dev/full`, and `closed` is
//! a descriptor absent at startup. `grow` names a file the recorder replaced before startup with
//! a single list of `integers` zeros. The tool and the script fail on different allocations
//! under the same address space limit, so the replay exercises the tool's stage-specific failure
//! path directly. It judges the row's tree with `judge_armed` and keeps the descriptor, line and
//! exit status the judgement arms for the stage. A child process arms a line on descriptor 2
//! with `arm_on` or a line on descriptor 1 with `arm_reported`, whose report head is the line
//! the judgement arms last without its class. The child then requests a block from a `Refusing`
//! over a heap that refuses every request. The replay compares the child's streams and exit
//! status with the row. The child holds the null device on a `closed` stream, as the tool's
//! runtime does. The replay calls the arming functions directly to test the allocator's
//! failure paths. The judge root's tests check which arming function the root calls at each
//! stage.

use std::alloc::{GlobalAlloc, Layout};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::{CString, OsString};
use std::fs::{self, File};
use std::os::fd::AsRawFd as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::chaos_judges::core::judge::{Stage, judge_armed};
use kestrike_tools::chaos_judges::core::{Start, Validity};
use kestrike_tools::json::{Object, Value};
use kestrike_tools::tools::chaos_validate_contract::{Refusing, arm_on, arm_reported};

use super::command::{ENVIRONMENT, TOOLS};
use super::support::{
    Document, Outcome, Part, Tree, document, items_of, object, snapshot, string, text_of,
    with_exit, with_text,
};
use crate::scratch_support::executable_on;

const NAME: &str = "roots_command_recorded.json";

/// The locales of the `codec.` rows. The script's interpreter has no codec for their codesets.
const LOCALES: [&str; 3] = ["hy_AM.ARMSCII-8", "zh_TW.EUC-TW", "ka_GE.GEORGIAN-PS"];

/// The replay treats a tool still running after 120 seconds as hung.
const LIMIT: Duration = Duration::from_secs(120);

fn tool_of(row: &Object) -> &'static str {
    let script = text_of(row, "tool");
    let found = TOOLS.iter().find(|(path, _)| *path == script);
    found.unwrap_or_else(|| panic!("{script} has no tool")).1
}

/// `end` gives the state the row's `start` names for the stream `name`: `closed`, `broken`,
/// `full`, or the empty text for a stream that stays a file beside the tree.
fn end<'a>(row: &'a Object, name: &str) -> &'a str {
    let start = row.get("start").and_then(object);
    match start.and_then(|start| start.get(name)).map(string) {
        None => "",
        Some(Some(end @ ("closed" | "broken" | "full"))) => end,
        other => panic!("a stream is closed, broken or full: {other:?}"),
    }
}

/// `installed` holds where the C library builds a locale object for `name`.
fn installed(name: &str) -> bool {
    let name = CString::new(name).expect("a locale name holds no NUL");
    // SAFETY: `newlocale` reads the NUL-terminated `name`, which lives through the call, and
    // takes a null base. A locale object it returns is freed once, here, and used nowhere else.
    unsafe {
        let locale = libc::newlocale(libc::LC_CTYPE_MASK, name.as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            return false;
        }
        libc::freelocale(locale);
    }
    true
}

/// `environment` gives the recorder's variables with the row's, a row's value taking the place
/// of the recorder's under the same name.
fn environment(row: &Object) -> BTreeMap<OsString, OsString> {
    let mut environ: BTreeMap<OsString, OsString> = ENVIRONMENT
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
    let own = row.get("env").and_then(object);
    for (name, value) in own.into_iter().flat_map(Object::iter) {
        let value = string(value).expect("a variable's value is text");
        environ.insert(name.to_os().expect("a variable's name"), value.into());
    }
    environ
}

/// `stream` opens what the row's `start` names for the stream `name`: a new file `name` in
/// `kept`, the writing end of a pipe whose reading end is closed, `/dev/full`, or the null
/// device for a `closed` stream. The second member is `Some(kept.join(name))` for a new file
/// and `None` for a pipe or device.
fn stream(row: &Object, kept: &Path, name: &str) -> (File, Option<std::path::PathBuf>) {
    match end(row, name) {
        "broken" => {
            let (reader, writer) = std::io::pipe().expect("a pipe is made");
            drop(reader);
            (File::from(std::os::fd::OwnedFd::from(writer)), None)
        }
        "full" => {
            let full = File::options().write(true).open("/dev/full");
            (full.expect("/dev/full opens"), None)
        }
        "closed" => {
            let null = File::options().write(true).open("/dev/null");
            (null.expect("the null device opens"), None)
        }
        _ => {
            let path = kept.join(name);
            let file = File::create_new(&path).expect("a stream's file is made");
            (file, Some(path))
        }
    }
}

fn read(path: Option<&Path>) -> Vec<u8> {
    path.map_or_else(Vec::new, |path| {
        fs::read(path).expect("a stream's file reads")
    })
}

/// `started` runs the built binary for `row` from the tree's top with the null device as
/// standard input. A shell closes each output stream marked `closed` before it executes the
/// binary. `started` kills a tool that runs past [`LIMIT`], waits for it and panics, and panics
/// where a signal ends the tool.
fn started(tree: &Tree, row: &Object) -> Outcome {
    assert_eq!(row.get("cwd").and_then(string), Some("<scratch>"));
    let search = std::env::var_os("PATH").expect("the test process has a search path");
    let kept = tree.root.parent().expect("a tree stands in its scratch");
    let ((stdout, out), (stderr, err)) = (stream(row, kept, "stdout"), stream(row, kept, "stderr"));
    let mut script = String::from("exec \"$@\"");
    for (number, name) in [(1, "stdout"), (2, "stderr")] {
        if end(row, name) == "closed" {
            script.push_str(&format!(" {number}>&-"));
        }
    }
    let words = items_of(row, "args").iter();
    let mut child = Command::new(executable_on("sh", &search))
        .args(["-c", &script, "sh", env!("CARGO_BIN_EXE_kestrike-tools")])
        .arg(&tree.root)
        .arg(tool_of(row))
        .args(words.map(|word| tree.fill(string(word).expect("an argument is text"))))
        .current_dir(&tree.root)
        .env_clear()
        .envs(environment(row))
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .expect("the tool starts");
    let begun = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the start is waited for") {
            break status;
        }
        if begun.elapsed() > LIMIT {
            let killed = child.kill();
            let ended = child.wait();
            panic!(
                "{}: the tool ran past {LIMIT:?}: {killed:?}, {ended:?}",
                text_of(row, "id")
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let code = status.code().and_then(|code| u8::try_from(code).ok());
    Outcome {
        stdout: read(out.as_deref()),
        stderr: read(err.as_deref()),
        exit: code.unwrap_or_else(|| panic!("{}: the tool ended by {status}", text_of(row, "id"))),
    }
}

/// `threaded` replaces every `<thread>` in `recorded` with the sixteen characters behind the
/// first `Current thread 0x` in `gave` if each matches `[0-9a-f]`. If that match fails,
/// `threaded` returns `recorded` unchanged.
fn threaded(recorded: String, gave: &[u8]) -> String {
    const MARK: &str = "Current thread 0x";
    let text = String::from_utf8_lossy(gave);
    let digits: Option<String> = text
        .split_once(MARK)
        .map(|(_, rest)| rest.chars().take(16).collect());
    let hexadecimal = |digit: char| digit.is_ascii_digit() || ('a'..='f').contains(&digit);
    match digits {
        Some(digits) if digits.len() == 16 && digits.chars().all(hexadecimal) => {
            recorded.replace("<thread>", &digits)
        }
        _ => recorded,
    }
}

/// A heap that refuses every request.
struct Null;

// SAFETY: `alloc` returns null, which reports a refused request, and no caller holds a block
// of this heap for `dealloc` to free.
unsafe impl GlobalAlloc for Null {
    unsafe fn alloc(&self, _: Layout) -> *mut u8 {
        std::ptr::null_mut()
    }

    unsafe fn dealloc(&self, _: *mut u8, _: Layout) {}
}

/// The descriptor, line and exit status of one `Stage::Fault`.
type Fault = (libc::c_int, String, u8);

/// `faults` judges the row's tree in this process with `judge_armed` and returns each
/// `Stage::Fault` the judgement passed its handler, in order. It copies the judges' sources
/// into the tree and names the evidence directory below the tree's top.
fn faults(tree: &Tree, row: &Object) -> Vec<Fault> {
    assert_eq!(text_of(row, "tool"), "chaos/judges/core/validity.py");
    tree.sources("chaos_judges");
    let start = Start {
        top: &tree.root,
        tool: tool_of(row),
    };
    let mut args: Vec<OsString> = Vec::new();
    for word in items_of(row, "args") {
        let word = string(word).expect("an argument is text");
        let below = args.last().is_some_and(|last| last == "--evidence");
        args.push(if below {
            tree.root.join(word).into_os_string()
        } else {
            OsString::from(word)
        });
    }
    let kept = RefCell::new(Vec::new());
    let arming = |stage: Stage<'_>| {
        if let Stage::Fault {
            descriptor,
            line,
            exit,
            ..
        } = stage
        {
            kept.borrow_mut().push((descriptor, line, exit));
        }
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut family = Validity;
    judge_armed(
        &start,
        &args,
        &mut family,
        &mut out,
        &mut err,
        None,
        &arming,
    );
    kept.into_inner()
}

/// `ended` forks. The child puts the row's streams on descriptors 1 and 2, arms `fault` and
/// requests a page from a `Refusing` over [`Null`]. It arms a line on descriptor 1 with
/// `arm_reported` and `cannot`, and every other line with `arm_on`. `ended` returns what the
/// child wrote to the streams that are files and its exit status: the armed ending's, 97 if
/// either `dup2` fails and 98 if the allocator returns null to its caller.
fn ended(tree: &Tree, row: &Object, fault: &Fault, cannot: &str) -> Outcome {
    let kept = tree.root.parent().expect("a tree stands in its scratch");
    let ((stdout, out), (stderr, err)) = (stream(row, kept, "stdout"), stream(row, kept, "stderr"));
    let heap = Refusing(Null);
    let page = Layout::from_size_align(4096, 8).expect("a layout");
    let line: &'static str = Box::leak(fault.1.clone().into_boxed_str());
    let cannot: &'static str = Box::leak(cannot.to_owned().into_boxed_str());
    let (descriptor, exit) = (fault.0, fault.2);
    // SAFETY: the child calls `dup2`, an arming function, which allocates one record, the
    // allocator's refusal path, which allocates nothing, and `_exit`. `page` has a nonzero
    // size.
    let child = unsafe {
        let child = libc::fork();
        if child == 0 {
            if libc::dup2(stdout.as_raw_fd(), 1) != 1 || libc::dup2(stderr.as_raw_fd(), 2) != 2 {
                libc::_exit(97);
            }
            if descriptor == libc::STDOUT_FILENO {
                arm_reported(line, exit, cannot);
            } else {
                arm_on(descriptor, line, exit);
            }
            let got = heap.alloc(page);
            libc::_exit(if std::hint::black_box(got).is_null() {
                98
            } else {
                99
            });
        }
        child
    };
    assert!(child > 0, "the fork");
    let mut status = 0;
    loop {
        // SAFETY: `waitpid` writes one integer behind the pointer, which points to `status`.
        let waited = unsafe { libc::waitpid(child, &raw mut status, 0) };
        if waited == child {
            break;
        }
        let error = std::io::Error::last_os_error();
        assert_eq!(error.raw_os_error(), Some(libc::EINTR), "the wait: {error}");
    }
    let id = text_of(row, "id");
    assert!(libc::WIFEXITED(status), "{id}: the child ended by {status}");
    Outcome {
        stdout: read(out.as_deref()),
        stderr: read(err.as_deref()),
        exit: u8::try_from(libc::WEXITSTATUS(status)).expect("an exit status fits a byte"),
    }
}

fn kind(row: &Object) -> &str {
    let id = text_of(row, "id");
    id.split('.').next().unwrap_or(id)
}

/// `differences` builds the row's tree, runs the row's replay and lists what differs from the
/// row. For an `armed.` row, `stage` selects one of the faults the judgement arms when its
/// arguments ask for no receipt: for `decision` the first on descriptor 1, and for `digest` the
/// first with exit status 1 at or after the first fault on descriptor 1. The head
/// `<row>: cannot report the verdict: ` comes from the last fault, whose line ends with
/// `MemoryError` and a line feed.
fn differences(document: &Document, row: &Object) -> Vec<String> {
    let tree = Tree::build(document, row);
    let adapt = |_: &Object, part: Part<'_>, recorded: String, gave: &[u8]| match part {
        Part::Stderr => Ok(threaded(recorded, gave)),
        Part::Stdout | Part::File(_) => Ok(recorded),
    };
    if kind(row) == "codec" {
        let before = snapshot(&tree.root);
        return started(&tree, row).differs(&tree, &before, row, &adapt);
    }
    let armed = faults(&tree, row);
    let verdict = armed
        .iter()
        .position(|fault| fault.0 == libc::STDOUT_FILENO);
    let verdict = verdict.unwrap_or_else(|| panic!("no fault on descriptor 1: {armed:?}"));
    let fault = match text_of(row, "stage") {
        "decision" => &armed[verdict],
        "digest" => {
            let traced = armed[verdict..].iter().find(|fault| fault.2 == 1);
            traced.unwrap_or_else(|| panic!("no fault of status 1: {armed:?}"))
        }
        other => panic!("{other} names no stage"),
    };
    let last = &armed.last().expect("a fault").1;
    let cannot = last.strip_suffix("MemoryError\n");
    let cannot = cannot.unwrap_or_else(|| panic!("the last fault is no report: {armed:?}"));
    assert!(
        cannot.ends_with(": cannot report the verdict: "),
        "{cannot}"
    );
    let before = snapshot(&tree.root);
    ended(&tree, row, fault, cannot).differs(&tree, &before, row, &adapt)
}

/// `replay` runs each row for which `kind(row) == of` and returns the count. A single panic
/// reports the ID of each row that differs, with its differences.
fn replay(of: &str) -> usize {
    let (document, _) = document(NAME);
    let mut faults = Vec::new();
    let mut ran = 0;
    for row in document.rows().filter(|row| kind(row) == of) {
        ran += 1;
        let found = differences(&document, row);
        if !found.is_empty() {
            faults.push(format!("{}: {}", text_of(row, "id"), found.join("; ")));
        }
    }
    assert!(
        faults.is_empty(),
        "{} rows differ\n{}",
        faults.len(),
        faults.join("\n")
    );
    ran
}

#[test]
fn each_root_ends_as_the_script_s_interpreter_under_a_codeset_it_has_no_codec_for() {
    for locale in LOCALES {
        assert!(installed(locale), "the host installs no locale {locale}");
    }
    assert_eq!(replay("codec"), 11);
}

#[test]
fn an_armed_judge_line_that_cannot_be_written_ends_as_the_script_s_stage_does() {
    assert_eq!(replay("armed"), 11);
}

#[test]
fn the_rows_name_each_root_under_each_locale_and_each_stage_under_each_stream() {
    let (document, rows) = document(NAME);
    assert_eq!(document.rows().count(), rows);
    let exit = |row: &Object| match row.get("exit") {
        Some(Value::Integer(code)) => code.to_string(),
        other => panic!("a row's exit is an integer: {other:?}"),
    };
    let mut roots = BTreeMap::new();
    for row in document.rows().filter(|row| kind(row) == "codec") {
        let locale = row.get("env").and_then(object).expect("a codec row's env");
        let locale = locale.get("LC_ALL").and_then(string).expect("a locale");
        assert!(LOCALES.contains(&locale), "{locale}");
        assert_eq!(exit(row), "1", "{}", text_of(row, "id"));
        let named: &mut Vec<&str> = roots.entry(text_of(row, "tool")).or_default();
        if !named.contains(&locale) {
            named.push(locale);
        }
    }
    assert_eq!(roots.len(), 3, "{roots:?}");
    assert!(roots.values().all(|named| named.len() == LOCALES.len()));
    let mut shapes = BTreeMap::new();
    for row in document.rows().filter(|row| kind(row) == "armed") {
        let unwritable = |name: &str| matches!(end(row, name), "broken" | "full");
        let shape = (unwritable("stdout"), unwritable("stderr"));
        let seen: &mut Vec<String> = shapes.entry(text_of(row, "stage")).or_default();
        seen.push(format!("{shape:?} {}", exit(row)));
    }
    let named: Vec<&str> = shapes.keys().copied().collect();
    assert_eq!(named, ["decision", "digest"]);
    let has = |stage: &str, shape: &str| shapes[stage].iter().any(|seen| seen == shape);
    assert!(has("decision", "(true, false) 2") && has("decision", "(false, true) 2"));
    assert!(has("digest", "(false, true) 120") && has("digest", "(false, false) 1"));
}

#[test]
fn an_altered_stream_and_an_altered_exit_make_the_replay_fail() {
    let (document, _) = document(NAME);
    let row = |id: &str| {
        let found = document.rows().find(|row| text_of(row, "id") == id);
        found.unwrap_or_else(|| panic!("{id} stands"))
    };
    let codec = row("codec.probe.armscii-8");
    let renamed = text_of(codec, "stderr").replace("ARMSCII-8", "ARMSCII-9");
    let found = differences(&document, &with_text(codec, "stderr", &renamed));
    assert!(found.iter().any(|fault| fault.starts_with("stderr: ")));
    let found = differences(&document, &with_exit(codec, 3));
    assert!(found.iter().any(|fault| fault.starts_with("exit: ")));
    let armed = row("armed.decision.plain");
    let found = differences(&document, &with_text(armed, "stdout", ""));
    assert!(found.iter().any(|fault| fault.starts_with("stdout: ")));
    let found = differences(&document, &with_exit(armed, 120));
    assert_eq!(found, ["exit: owed 120, gave 2"]);
}
