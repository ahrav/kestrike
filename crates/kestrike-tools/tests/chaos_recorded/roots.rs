//! The validator starts under each recorded locale whose codec the interpreter refuses.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::os::fd::AsRawFd as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::Object;

use super::command::{ENVIRONMENT, TOOLS};
use super::contract_host::installed;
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
pub(super) fn end<'a>(row: &'a Object, name: &str) -> &'a str {
    let start = row.get("start").and_then(object);
    match start.and_then(|start| start.get(name)).map(string) {
        None => "",
        Some(Some(end @ ("closed" | "broken" | "full"))) => end,
        other => panic!("a stream is closed, broken or full: {other:?}"),
    }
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
pub(super) fn stream(row: &Object, kept: &Path, name: &str) -> (File, Option<std::path::PathBuf>) {
    match end(row, name) {
        "broken" => {
            let (reader, writer) = std::io::pipe().expect("a pipe is made");
            drop(reader);
            let writer = File::from(std::os::fd::OwnedFd::from(writer));
            unread(&writer);
            (writer, None)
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

pub(super) fn read(path: Option<&Path>) -> Vec<u8> {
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
    let mut command = Command::new(executable_on("sh", &search));
    command
        .args(["-c", &script, "sh", env!("CARGO_BIN_EXE_kestrike-tools")])
        .arg(&tree.root)
        .arg(tool_of(row))
        .args(words.map(|word| tree.fill(string(word).expect("an argument is text"))))
        .current_dir(&tree.root)
        .env_clear()
        .envs(environment(row))
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr);
    // The tool finds the locale where `installed` found it.
    for name in ["LOCPATH", "GCONV_PATH"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let mut child = command.spawn().expect("the tool starts");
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

/// `unread` returns once `poll` reports `POLLERR` for `writer`, the state of a pipe whose every
/// reading end is closed. A child that another test thread forked holds a copy of the reading
/// end until its `execve`. `unread` panics after ten seconds without that report.
fn unread(writer: &File) {
    let begun = Instant::now();
    loop {
        let mut state = libc::pollfd {
            fd: writer.as_raw_fd(),
            events: 0,
            revents: 0,
        };
        // SAFETY: `state` is one initialized `pollfd` that outlives the call, and the count is 1.
        let polled = unsafe { libc::poll(&raw mut state, 1, 10) };
        if polled >= 0 && state.revents & libc::POLLERR != 0 {
            return;
        }
        assert!(
            begun.elapsed() < Duration::from_secs(10),
            "the pipe keeps a reader"
        );
    }
}

/// `threaded` replaces every `<thread>` in `recorded` with the sixteen characters behind the
/// first `Current thread 0x` in `gave` if each matches `[0-9a-f]`.
///
/// # Errors
///
/// `threaded` returns an error if `recorded` holds `<thread>` and that match fails.
fn threaded(recorded: String, gave: &[u8]) -> Result<String, String> {
    const MARK: &str = "Current thread 0x";
    let text = String::from_utf8_lossy(gave);
    let digits: Option<String> = text
        .split_once(MARK)
        .map(|(_, rest)| rest.chars().take(16).collect());
    let hexadecimal = |digit: char| digit.is_ascii_digit() || ('a'..='f').contains(&digit);
    match digits {
        Some(digits) if digits.len() == 16 && digits.chars().all(hexadecimal) => {
            Ok(recorded.replace("<thread>", &digits))
        }
        _ if recorded.contains("<thread>") => {
            Err(String::from("owed a thread of sixteen hexadecimal digits"))
        }
        _ => Ok(recorded),
    }
}

fn differences(document: &Document, row: &Object) -> Vec<String> {
    let tree = Tree::build(document, row);
    let adapt = |_: &Object, part: Part<'_>, recorded: String, gave: &[u8]| match part {
        Part::Stderr => threaded(recorded, gave),
        Part::Stdout | Part::File(_) => Ok(recorded),
    };
    let before = snapshot(&tree.root);
    started(&tree, row).differs(&tree, &before, row, &adapt)
}

fn replay() -> usize {
    let (document, _) = document(NAME);
    let mut faults = Vec::new();
    let mut ran = 0;
    for row in document.rows() {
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
    assert_eq!(replay(), 11);
}

#[test]
fn an_altered_stream_and_an_altered_exit_make_the_replay_fail() {
    let (document, _) = document(NAME);
    let row = |id: &str| {
        let found = document.rows().find(|row| text_of(row, "id") == id);
        found.unwrap_or_else(|| panic!("{id} stands"))
    };
    let codec = row("codec.contract.armscii-8");
    let renamed = text_of(codec, "stderr").replace("ARMSCII-8", "ARMSCII-9");
    let found = differences(&document, &with_text(codec, "stderr", &renamed));
    assert!(found.iter().any(|fault| fault.starts_with("stderr: ")));
    let found = differences(&document, &with_exit(codec, 3));
    assert!(found.iter().any(|fault| fault.starts_with("exit: ")));
}
