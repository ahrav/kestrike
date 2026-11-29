//! Each stand-in `git` stands alone on a `PATH` of its own directory, and each case writes its bytes in
//! a scratch directory of its own.

use std::ffi::{CString, OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, symlink};
use std::path::Path;

use super::{RevisionError, git_revision, mappings_facts};
use crate::environ::Environ;
use crate::hardware_host::probe::{alone, chosen, finished, program, sigchld, vacate};
use crate::hardware_host::within::{fifo, partner, released};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;

/// The returned `PATH` confines command lookup to the stand-in's directory. The stand-in `git` runs
/// under `/bin/sh` and sets `calls` to `<scratch>/calls` from its own path before `body` runs.
fn stand_in(scratch: &Scratch, name: &str, body: &str) -> Environ {
    let directory = scratch.0.join(name);
    fs::create_dir(&directory).expect("made");
    program(
        &directory.join("git"),
        &format!("#!/bin/sh\ncalls=\"${{0%/*}}/../calls\"\n{body}\n"),
    );
    vec![(OsString::from("PATH"), directory.into_os_string())]
}

fn quoted(path: &OsStr) -> String {
    json::text(&Value::String(Text::from_os(path)))
}

/// git starts with exactly four arguments, `-C`, `<top>/scripts`, `rev-parse` and `HEAD`, a top with a
/// space arriving whole, and with the given environment alone: `GIT_NO_REPLACE_OBJECTS` reaches git
/// only when that environment holds it, and `CARGO_MANIFEST_DIR`, which the test process holds, never
/// does. The whitespace around git's output is dropped.
#[test]
fn the_revision_is_the_stripped_output_of_rev_parse() {
    let scratch = Scratch::new("launch-revision");
    let calls = scratch.0.join("calls");
    let body = "printf '%s:' \"$#\" >> \"$calls\"; printf '[%s]' \"$@\" >> \"$calls\"; \
                printf '|%s|%s\\n' \"${GIT_NO_REPLACE_OBJECTS-unset}\" \"${CARGO_MANIFEST_DIR-unset}\" \
                >> \"$calls\"; printf '  abc123\\r\\n\\n'";
    let mut environ = stand_in(&scratch, "ok", body);
    let top = Path::new("/checkout/my top");
    assert_eq!(git_revision(top, &environ).expect("a revision"), "abc123");
    environ.push((
        OsString::from("GIT_NO_REPLACE_OBJECTS"),
        OsString::from("1"),
    ));
    git_revision(top, &environ).expect("a revision");
    assert_eq!(
        fs::read_to_string(&calls).expect("the calls were written"),
        "4:[-C][/checkout/my top/scripts][rev-parse][HEAD]|unset|unset\n\
         4:[-C][/checkout/my top/scripts][rev-parse][HEAD]|1|unset\n"
    );
}

/// An exit other than 0 gives a sentence with the code, a signal's number negated, and the standard
/// error with `\r\n` read as `\n` and stripped.
#[test]
fn a_failed_rev_parse_names_its_code_and_its_error() {
    let scratch = Scratch::new("launch-failed");
    let fails = stand_in(
        &scratch,
        "fails",
        "printf ' bad\\r\\nthing \\n' >&2; printf 'out'; exit 3",
    );
    let error = git_revision(Path::new("/top"), &fails).expect_err("the exit is refused");
    assert_eq!(error.to_string(), "git rev-parse HEAD exited 3: bad\nthing");
    let killed = stand_in(&scratch, "killed", "kill -9 $$");
    let error = git_revision(Path::new("/top"), &killed).expect_err("the signal is refused");
    assert_eq!(error.to_string(), "git rev-parse HEAD exited -9: ");
}

/// A byte outside UTF-8 on either stream refuses the revision even when git exits 0, and the same
/// streams in UTF-8 give it.
#[test]
fn a_stream_outside_utf8_refuses_the_revision() {
    let scratch = Scratch::new("launch-undecodable");
    for (name, body) in [
        ("out", "printf 'abc\\377\\n'"),
        ("err", "printf 'abc\\n'; printf '\\377' >&2"),
    ] {
        let environ = stand_in(&scratch, name, body);
        assert!(
            matches!(
                git_revision(Path::new("/top"), &environ),
                Err(RevisionError::Undecodable)
            ),
            "{name}"
        );
    }
    let control = stand_in(&scratch, "control", "printf 'abc\\n'; printf 'x' >&2");
    assert_eq!(
        git_revision(Path::new("/top"), &control).expect("a revision"),
        "abc"
    );
}

/// A `PATH` without `git` gives the start's error.
#[test]
fn a_git_that_cannot_start_is_its_own_error() {
    let scratch = Scratch::new("launch-start");
    let environ = vec![(OsString::from("PATH"), scratch.0.clone().into_os_string())];
    match git_revision(Path::new("/top"), &environ) {
        Err(RevisionError::Start(error)) => assert_eq!(error.raw_os_error(), Some(libc::ENOENT)),
        other => panic!("git cannot start: {other:?}"),
    }
}

fn facts(path: &OsStr) -> Option<String> {
    mappings_facts(path).map(|facts| json::text(&Value::Object(facts)))
}

/// The facts of a file's bytes: the first `format=` line's value, the sorted functions, the first
/// volume and address, a `\x1c` as a line boundary, and each undecodable byte replaced by U+FFFD; an
/// empty file holds no facts but its digest, and nulls. A link to the file gives its facts.
#[test]
fn the_mappings_facts_follow_the_bytes() {
    let scratch = Scratch::new("launch-mappings");
    let path = scratch.0.join("m");
    fs::write(
        &path,
        b"format=3\r\nnvme.bdf=b\neni.bdf=a\x1cnvme.volume=v=1\nnvme.volume=v2\nformat=9\n\xff\xfe=x\n\
          eni.ipv4=\xff1\neni.ipv4=z\n",
    )
    .expect("written");
    assert_eq!(
        facts(path.as_os_str()).expect("facts"),
        format!(
            r#"{{"path":{},"sha256":"6199ee948e32ca69a0d8feaeca6c555e0141ec9b159048dc9dc50dc370cc83eb","format":"3","functions":["a","b"],"volume":"v=1","address":"\ufffd1"}}"#,
            quoted(path.as_os_str())
        )
    );
    let empty = scratch.0.join("e");
    fs::write(&empty, b"").expect("written");
    assert_eq!(
        facts(empty.as_os_str()).expect("facts"),
        format!(
            r#"{{"path":{},"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855","format":null,"functions":[],"volume":null,"address":null}}"#,
            quoted(empty.as_os_str())
        )
    );
    let link = scratch.0.join("link");
    symlink("m", &link).expect("linked");
    assert!(facts(link.as_os_str()).is_some());
}

/// A regular file named with a trailing `/` or `/.` opens by its pure spelling and gives the digest of
/// its bytes, while the recorded path keeps the caller's spelling.
#[test]
fn a_redundant_spelling_opens_the_file_and_keeps_its_text() {
    let scratch = Scratch::new("launch-spelling");
    let path = scratch.0.join("m");
    fs::write(&path, b"format=1\n").expect("written");
    for suffix in ["/", "/."] {
        let mut spelled = path.as_os_str().to_owned();
        spelled.push(suffix);
        assert_eq!(
            facts(&spelled).expect("facts"),
            format!(
                r#"{{"path":{},"sha256":"f83c8ebc16969e69f7098688dbfffdb3d4c763d9e58ac89e5252638f30638f5f","format":"1","functions":[],"volume":null,"address":null}}"#,
                quoted(&spelled)
            )
        );
    }
}

/// The recorded path decodes the caller's bytes as UTF-8, each other byte held as the surrogate U+DC00
/// plus the byte.
#[test]
fn the_recorded_path_holds_each_byte_of_the_name() {
    let scratch = Scratch::new("launch-bytes");
    let mut name = scratch.0.as_os_str().as_bytes().to_vec();
    name.extend_from_slice(b"/m\xc3\xa9\xff");
    let path = OsStr::from_bytes(&name);
    fs::write(path, b"").expect("written");
    let recorded = mappings_facts(path).expect("facts");
    let scratch_text = quoted(scratch.0.as_os_str());
    let prefix = scratch_text
        .strip_suffix('"')
        .expect("a JSON string ends with a quote");
    assert_eq!(
        json::text(recorded.get("path").expect("a path")),
        format!(r#"{prefix}/m\u00e9\udcff""#)
    );
}

/// An empty path, an absent path, a name too long to look up, a directory and a FIFO give none, and
/// the FIFO's open does not wait for a writer.
#[test]
fn a_path_that_is_no_regular_file_gives_none() {
    let scratch = Scratch::new("launch-none");
    assert_eq!(mappings_facts(OsString::new().as_os_str()), None);
    assert_eq!(mappings_facts(scratch.0.join("absent").as_os_str()), None);
    assert_eq!(
        mappings_facts(scratch.0.join("n".repeat(300)).as_os_str()),
        None
    );
    assert_eq!(mappings_facts(scratch.0.as_os_str()), None);
    let pipe = scratch.0.join("fifo");
    fifo(&pipe);
    assert!(
        fs::symlink_metadata(&pipe)
            .expect("the FIFO stands")
            .file_type()
            .is_fifo()
    );
    let probe = pipe.clone();
    let none = released(
        "the FIFO's facts",
        move || mappings_facts(probe.as_os_str()).is_none(),
        || partner(&pipe),
    );
    assert!(none);
}

/// The queue of `IN_OPEN` events of one path. After a successful `open` on the watched FIFO,
/// [`Opens::seen`] can observe `IN_OPEN` immediately. Inotify may coalesce identical unread events.
struct Opens(fs::File);

impl Opens {
    fn of(path: &Path) -> Self {
        let name = CString::new(path.as_os_str().as_bytes()).expect("a path without a NUL byte");
        // SAFETY: `inotify_init1` accepts these flags by value and transfers descriptor ownership
        // to the caller on success.
        let queue = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        assert!(queue >= 0, "inotify_init1: {}", io::Error::last_os_error());
        // SAFETY: `queue` is the open descriptor that `inotify_init1` returned, owned here alone.
        let queue = unsafe { OwnedFd::from_raw_fd(queue) };
        // SAFETY: `queue` is open, and `name` is a NUL-terminated string that outlives the call.
        let watch =
            unsafe { libc::inotify_add_watch(queue.as_raw_fd(), name.as_ptr(), libc::IN_OPEN) };
        assert!(
            watch >= 0,
            "inotify_add_watch: {}",
            io::Error::last_os_error()
        );
        Self(fs::File::from(queue))
    }

    /// Each inotify record starts with a 16-byte header, whose last four bytes hold the length of
    /// the name that follows the header.
    fn seen(&mut self) -> usize {
        let mut events = 0;
        let mut buffer = [0u8; 4096];
        while let Ok(read) = self.0.read(&mut buffer) {
            let mut at = 0;
            while at < read {
                let length: [u8; 4] = buffer[at + 12..at + 16].try_into().expect("four bytes");
                at += 16 + u32::from_ne_bytes(length) as usize;
                events += 1;
            }
        }
        events
    }
}

/// The test checks two independent results: `mappings_facts` returns `None` for the FIFO, and the
/// watch records zero opens during the probe. The control, a nonblocking reader's open of the same
/// FIFO, queues one event.
#[test]
fn a_fifo_at_the_path_is_not_opened() {
    let scratch = Scratch::new("launch-fifo-open");
    let pipe = scratch.0.join("fifo");
    fifo(&pipe);
    let mut opens = Opens::of(&pipe);
    let (probe, blocked) = (pipe.clone(), pipe.clone());
    assert!(released(
        "the FIFO's facts",
        move || mappings_facts(probe.as_os_str()).is_none(),
        || partner(&blocked),
    ));
    assert_eq!(opens.seen(), 0, "the FIFO was opened");
    let reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&pipe)
        .expect("the control's reader opens");
    assert_eq!(opens.seen(), 1, "the control's open is counted");
    drop(reader);
}

/// The facts come from the bytes handed in alone: no file stands at the recorded path.
#[test]
fn the_facts_are_those_of_the_bytes_handed_in() {
    let scratch = Scratch::new("launch-bytes-alone");
    let path = scratch.0.join("absent");
    let facts = super::facts(path.as_os_str(), b"format=2\nnvme.bdf=b\nnvme.volume=v\n");
    assert_eq!(
        json::text(&Value::Object(facts)),
        format!(
            r#"{{"path":{},"sha256":"{}","format":"2","functions":["b"],"volume":"v","address":null}}"#,
            quoted(path.as_os_str()),
            crate::python::hexdigest(b"format=2\nnvme.bdf=b\nnvme.volume=v\n")
        )
    );
    assert!(!path.exists());
}

/// A name of the environment with `=` after its first byte refuses the revision with `InvalidInput`
/// before git starts, while the same stand-in under a valid name runs and logs its call.
#[test]
fn a_name_with_an_equals_sign_starts_no_git() {
    let scratch = Scratch::new("launch-equals");
    let calls = scratch.0.join("calls");
    let body = "printf 'ran\\n' >> \"$calls\"; printf 'abc\\n'";
    let mut environ = stand_in(&scratch, "ok", body);
    environ.push((OsString::from("MODE=debug"), OsString::from("1")));
    match git_revision(Path::new("/top"), &environ) {
        Err(RevisionError::Start(error)) => {
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        }
        other => panic!("the name is refused: {other:?}"),
    }
    assert!(!calls.exists());
    environ.pop();
    environ.push((OsString::from("MODE"), OsString::from("a=b")));
    assert_eq!(
        git_revision(Path::new("/top"), &environ).expect("a revision"),
        "abc"
    );
    assert_eq!(fs::read_to_string(&calls).expect("logged"), "ran\n");
}

/// The FIFO partner lets the probe finish if opening the FIFO blocks while waiting for a writer.
#[test]
fn an_opened_object_of_another_type_gives_none() {
    let scratch = Scratch::new("launch-opened");
    let pipe = scratch.0.join("fifo");
    fifo(&pipe);
    let (probe, blocked) = (pipe.clone(), pipe.clone());
    let read = released(
        "the open of a FIFO without a writer",
        move || super::regular_bytes(probe.as_os_str()),
        || partner(&blocked),
    );
    assert_eq!(read, None);
    assert_eq!(super::regular_bytes(OsStr::new("/dev/null")), None);
    assert_eq!(super::regular_bytes(scratch.0.as_os_str()), None);
    let file = scratch.0.join("m");
    fs::write(&file, b"format=1\n").expect("written");
    assert_eq!(
        super::regular_bytes(file.as_os_str()),
        Some(b"format=1\n".to_vec())
    );
}

/// [`a_revision_needs_the_standard_descriptors_and_a_sigchld_that_waits`] runs this probe in a
/// separate process to isolate changes to standard descriptors and SIGCHLD handling.
#[test]
fn start_probe() {
    let Some(directory) = chosen(
        "KESTRIKE_TOOLS_REVISION_PROBE",
        "hardware_host::launch::tests::start_probe",
    ) else {
        return;
    };
    let mode = fs::read_to_string(directory.join("mode")).expect("a mode");
    let attempt = |path: &str| {
        let environ = vec![(
            OsString::from("PATH"),
            directory.join(path).into_os_string(),
        )];
        match git_revision(Path::new("/top"), &environ) {
            Ok(revision) => format!("revision {revision}"),
            Err(RevisionError::Start(error)) => match error.raw_os_error() {
                Some(code) => format!("os error {code}"),
                None => format!("refused: {error}"),
            },
            Err(other) => format!("other: {other}"),
        }
    };
    let mut outcome = Vec::new();
    if mode == "closed" {
        outcome.push(attempt("empty"));
        vacate(0);
        vacate(1);
        outcome.push(attempt("empty"));
    } else {
        sigchld(&mode);
        outcome.push(attempt("bin"));
        let started = directory.join("calls").exists();
        outcome.push(format!("started: {started}"));
    }
    fs::write(directory.join("outcome"), outcome.join("\n")).expect("the outcome is written");
    finished(&directory);
}

/// The empty `PATH` directory makes the check order observable: closing descriptors 0 and 1 changes
/// the result from `ENOENT` to a descriptor error. `git_revision` rejects an ignored `SIGCHLD` or
/// `SA_NOCLDWAIT` before launch.
#[test]
fn a_revision_needs_the_standard_descriptors_and_a_sigchld_that_waits() {
    let run = |mode: &str| {
        let scratch = Scratch::new("launch-start");
        fs::write(scratch.0.join("mode"), mode).expect("written");
        fs::create_dir(scratch.0.join("empty")).expect("made");
        stand_in(
            &scratch,
            "bin",
            "printf 'ran\\n' >> \"$calls\"; printf 'abc\\n'",
        );
        alone(
            "hardware_host::launch::tests::start_probe",
            "KESTRIKE_TOOLS_REVISION_PROBE",
            &scratch.0,
            None,
        );
        fs::read_to_string(scratch.0.join("outcome")).expect("the probe ran")
    };
    assert_eq!(
        run("closed"),
        format!(
            "os error {}\nrefused: the standard descriptors are not all open (closed: 0, 1), so a \
             child's pipes would take a standard stream's number",
            libc::ENOENT
        )
    );
    for (mode, reason) in [
        ("ignored", crate::process::SIGCHLD_IGNORED),
        ("nocldwait", crate::process::SIGCHLD_NOCLDWAIT),
    ] {
        assert_eq!(run(mode), format!("refused: {reason}\nstarted: false"));
    }
    assert_eq!(run("default"), "revision abc\nstarted: true");
}
