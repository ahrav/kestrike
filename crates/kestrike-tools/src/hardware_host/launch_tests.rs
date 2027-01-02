//! Each stand-in `git` stands alone on a `PATH` of its own directory, and each case writes its bytes in
//! a scratch directory of its own.

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::{
    MappingsRead, MappingsRefusal, RevisionError, git_revision, git_revision_until, mappings_facts,
    mappings_read,
};
use crate::environ::Environ;
use crate::fis_controller::MAPPINGS_BYTES;
use crate::hardware_host::probe::{DIRECTORY, alone, chosen, finished, program, start_modes};
use crate::hardware_host::within::{BOUND, fifo, partner, released};
use crate::json::{self, Text, Value};
use crate::measurement_frame::test_support::Opens;
use crate::paths::tests::Scratch;
use crate::process::exited_within;
use crate::process_support::Pinned;
use crate::restart::{Start, started_again};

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

#[test]
fn a_copy_below_another_repository_has_no_revision() {
    let repository = Scratch::new("launch-copy");
    let copy = crate::kani::top::tests::copy_below_a_repository(&repository);
    let environ = crate::measurement_frame::tracked_tree::environ();
    let error = git_revision(&copy, &environ).expect_err("the copy has no commit");
    assert!(
        error
            .to_string()
            .starts_with("git rev-parse HEAD exited 128: "),
        "{error}"
    );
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

fn whole(scratch: &Scratch, name: &str) -> Option<String> {
    fs::read_to_string(scratch.0.join(name))
        .ok()
        .filter(|text| text.ends_with('\n'))
}

const WAITS: &str = "turn=0; while [ ! -e \"$state/release\" ] && [ \"$turn\" -lt 600 ]; do \
                     /usr/bin/sleep 0.1; turn=$((turn + 1)); done";

#[test]
fn a_raised_signal_kills_and_reaps_a_git_that_still_runs() {
    let scratch = Scratch::new("launch-raised");
    let body = format!(
        "state=\"${{0%/*}}/..\"; printf '%s\\n' \"$$\" > \"$state/pid\"; {WAITS}; \
         printf 'ended\\n' > \"$state/ended\"; printf 'abc123\\n'"
    );
    let blocks = stand_in(&scratch, "blocks", &body);
    let ended = git_revision_until(Path::new("/top"), &blocks, || {
        whole(&scratch, "pid").map_or(Ok(()), |_| Err(15))
    });
    assert!(matches!(ended, Err(15)), "{ended:?}");
    let child = whole(&scratch, "pid").expect("the stand-in wrote its process id");
    let record = Path::new("/proc").join(child.trim());
    assert!(
        !record.exists(),
        "git {child:?} is reaped: an unreaped child keeps its process record"
    );
    assert_eq!(
        whole(&scratch, "ended"),
        None,
        "git was killed before its own end"
    );
}

/// A `git` of a case, pinned while the case held it unreaped, so the pin names that process
/// alone. The drop makes the cleanup of [`Held::cleaned`] and reads none of its results.
struct Held(Pinned);

/// What a [`Held`] reads of its process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stands {
    Running,
    EndedUnreaped,
    Reaped,
}

impl Held {
    /// Pins `child`. Where the pin cannot be opened, `of` kills `child`, waits at most [`BOUND`]
    /// for its end and passes the panic on.
    fn of(child: &mut Child) -> Self {
        match catch_unwind(AssertUnwindSafe(|| Pinned::child(child))) {
            Ok(pinned) => Self(pinned),
            Err(panic) => {
                let _ = child.kill();
                let _ = exited_within(child, BOUND, None);
                resume_unwind(panic)
            }
        }
    }

    fn stands(&self) -> Stands {
        if !self.0.ended() {
            Stands::Running
        } else if self.0.reaped() {
            Stands::Reaped
        } else {
            Stands::EndedUnreaped
        }
    }

    /// Whether the process has ended, reaped or not, by `end`.
    fn ends_by(&self, end: Instant) -> bool {
        while !self.0.ended() && Instant::now() < end {
            thread::sleep(Duration::from_millis(1));
        }
        self.0.ended()
    }
}

impl Held {
    /// Sends SIGKILL through the pin, waits for the process's end and reaps
    /// it through the pin with a wait that returns at once, made again while a signal
    /// interrupts it, all within one [`BOUND`]. Returns whether the process then reads as
    /// reaped; a process that the wait under test reaped answers the wait with `ECHILD`.
    ///
    /// # Errors
    ///
    /// The error of a kill that a running process did not take, returned at once, of the
    /// wait, or of the last probe.
    fn cleaned(&self) -> io::Result<bool> {
        let end = Instant::now() + BOUND;
        let sent = self.0.signal(libc::SIGKILL);
        let id = libc::id_t::try_from(self.0.as_fd().as_raw_fd()).map_err(io::Error::other)?;
        if sent.is_err() && !self.0.ended() {
            return sent.map(|_| false);
        }
        if !self.ends_by(end) {
            return Ok(false);
        }
        loop {
            // SAFETY: all-zero bytes are a valid `siginfo_t`, a local that `waitid` fills and
            // nothing reads.
            let waited = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                let options = libc::WEXITED | libc::WNOHANG;
                libc::waitid(libc::P_PIDFD, id, &raw mut info, options)
            };
            if waited == 0 {
                break;
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::ECHILD) => break,
                Some(libc::EINTR) if Instant::now() < end => {}
                _ => return Err(error),
            }
        }
        self.0.signal(0).map(|took| !took)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.cleaned();
    }
}

/// How the `kill` of [`unkilled`] answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kill {
    /// The process's own kill.
    Sent,
    /// The kill sends nothing and fails.
    Refused,
    /// The kill ends `git` through the pin, sees its end without reaping it, and fails.
    RefusedBehindTheEnd,
}

/// The branch of the wait that [`unkilled`] takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Branch {
    /// The check raises 15 on its first call.
    Raised,
    /// The start of the reader threads fails, and the check raises nothing.
    NoReader,
}

/// What one run of [`unkilled`] gave.
struct Arm {
    ended: Result<Result<String, RevisionError>, i32>,
    /// What `git` read as when the wait had returned.
    stands: Stands,
    /// The count of the wait's calls of the kill.
    kills: usize,
    /// The time from the kill's return to the wait's.
    behind: Option<Duration>,
}

/// Runs the wait on a `/bin/sh` that blocks in a read of its standard input, a pipe whose
/// writing end the case holds until it has read the child's state, so the child ends by the
/// kill alone. The wait runs on a thread of its own: where it has not returned within
/// [`BOUND`], the case closes the pipe, which ends the child, and fails.
fn unkilled(branch: Branch, kill: Kill) -> Arm {
    if let Err(reason) = crate::process::refuse_ignored_sigchld() {
        panic!("the child is not started: {reason}");
    }
    let mut child = Command::new("/bin/sh")
        .args(["-c", "read gate"])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the shell starts");
    let git = Arc::new(Held::of(&mut child));
    let gate = RefCell::new(child.stdin.take());
    let held = Arc::clone(&git);
    let probe = move || {
        let (kills, at) = (Cell::new(0), Cell::new(None));
        let refused = || Err(io::Error::from_raw_os_error(libc::EPERM));
        let killed = |child: &mut Child| {
            kills.set(kills.get() + 1);
            let sent = match kill {
                Kill::Sent => child.kill(),
                Kill::Refused => refused(),
                Kill::RefusedBehindTheEnd => {
                    let took = held.0.signal(libc::SIGKILL).expect("the kill is sent");
                    assert!(
                        took && held.ends_by(Instant::now() + BOUND),
                        "git ended behind its kill"
                    );
                    refused()
                }
            };
            at.set(Some(Instant::now()));
            sent
        };
        let start_readers = |child: &mut Child| match branch {
            Branch::Raised => super::readers(child),
            Branch::NoReader => Err(io::Error::other("no reader thread")),
        };
        let raised = || match branch {
            Branch::Raised => Err(15),
            Branch::NoReader => Ok(()),
        };
        let ended = super::waited(child, raised, start_readers, killed);
        (ended, kills.get(), at.get().map(|at: Instant| at.elapsed()))
    };
    let close = || drop(gate.borrow_mut().take());
    let (ended, kills, behind) = released("the wait behind the kill", probe, close);
    let stands = git.stands();
    let cleaned = git.cleaned().expect("the case's own kill is sent");
    assert!(cleaned, "the case reaps git behind its sample: {kill:?}");
    Arm {
        ended,
        stands,
        kills,
        behind,
    }
}

/// Each arm of both cases: the kill, and what `git` reads as when the wait has returned. The
/// first arm is the control, where the wait reaps `git` behind a kill that succeeded. Behind a
/// kill that failed, `git` runs on unreaped; where it ended ahead of the failed kill's return,
/// the wait's one look reaped it. Behind a failed kill the wait returns within half of
/// [`BOUND`], the time a wait for the child's end would pass.
fn arms(branch: Branch, returned: impl Fn(&Result<Result<String, RevisionError>, i32>) -> bool) {
    for (kill, stands) in [
        (Kill::Sent, Stands::Reaped),
        (Kill::Refused, Stands::Running),
        (Kill::RefusedBehindTheEnd, Stands::Reaped),
    ] {
        let arm = unkilled(branch, kill);
        assert!(
            returned(&arm.ended),
            "{branch:?}, {kill:?}: {:?}",
            arm.ended
        );
        assert_eq!(arm.stands, stands, "{branch:?}, {kill:?}");
        assert_eq!(arm.kills, 1, "{branch:?}, {kill:?}: one call of the kill");
        if kill != Kill::Sent {
            assert!(
                arm.behind.is_some_and(|behind| behind < BOUND / 2),
                "{branch:?}, {kill:?}: the wait returned {:?} behind the failed kill",
                arm.behind
            );
        }
    }
}

#[test]
fn a_raised_signal_behind_a_kill_that_fails_is_returned_with_no_wait_for_git() {
    arms(Branch::Raised, |ended| matches!(ended, Err(15)));
}

#[test]
fn a_reader_that_cannot_start_behind_a_kill_that_fails_is_returned_with_no_wait_for_git() {
    arms(
        Branch::NoReader,
        |ended| matches!(ended, Ok(Err(RevisionError::Start(error))) if error.to_string() == "no reader thread"),
    );
}

/// The check writes the release file on its second call, so the stand-in prints its revision only
/// after the wait has called the check twice.
#[test]
fn the_revision_s_wait_calls_its_check_on_each_turn_while_git_runs() {
    let scratch = Scratch::new("launch-turns");
    let body = format!(
        "state=\"${{0%/*}}/..\"; {WAITS}; [ -e \"$state/release\" ] || exit 1; \
         printf 'abc123\\n'"
    );
    let control = stand_in(&scratch, "control", &body);
    let mut turns = 0;
    let ended = git_revision_until(Path::new("/top"), &control, || {
        turns += 1;
        if turns == 2 {
            fs::write(scratch.0.join("release"), b"").expect("the release file is written");
        }
        Ok::<(), i32>(())
    });
    assert!(
        matches!(&ended, Ok(Ok(revision)) if revision == "abc123"),
        "{ended:?}"
    );
    assert!(turns >= 2, "{turns}");
}

/// The check raises once `git`'s process record is gone, so the wait has reaped `git` by then.
#[test]
fn a_signal_raised_behind_git_s_exit_ends_the_wait_while_a_descendant_holds_a_stream() {
    let scratch = Scratch::new("launch-held");
    let body = "state=\"${0%/*}/..\"; \
                (/usr/bin/sleep 5; printf 'ended\\n' > \"$state/ended\") & \
                printf '%s\\n' \"$$\" > \"$state/pid\"; exit 0";
    let holds = stand_in(&scratch, "holds", body);
    let reaped =
        || whole(&scratch, "pid").is_some_and(|pid| !Path::new("/proc").join(pid.trim()).exists());
    let ended = git_revision_until(Path::new("/top"), &holds, || {
        if reaped() { Err(15) } else { Ok(()) }
    });
    assert!(matches!(ended, Err(15)), "{ended:?}");
    assert_eq!(
        whole(&scratch, "ended"),
        None,
        "the wait returned while the holder still held the stream"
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

/// The given `PATH` differs from the test process's, and the start tries each candidate along it.
/// When the first is a script without an interpreter line, the kernel returns `ENOEXEC`, which is
/// the start's error, and the script never runs, whatever `git` a later entry holds. The same
/// script with `#!/bin/sh` writes the marker beside itself and its output is the revision.
#[test]
fn a_git_without_an_interpreter_line_fails_the_start_and_no_shell_runs_it() {
    let scratch = Scratch::new("launch-refused");
    for (name, interpreter) in [("refused", false), ("run", true)] {
        let directory = scratch.0.join(name);
        fs::create_dir(&directory).expect("made");
        let marker = directory.join("ran");
        program(&directory.join("git"), &marking(interpreter));
        let mut path = directory.into_os_string();
        path.push(":/usr/bin:/bin");
        let environ = vec![(OsString::from("PATH"), path)];
        match git_revision(Path::new("/top"), &environ) {
            Ok(revision) if interpreter => assert_eq!(revision, "revision"),
            Err(RevisionError::Start(error)) if !interpreter => {
                assert_eq!(error.raw_os_error(), Some(libc::ENOEXEC));
            }
            other => panic!("{name}: {other:?}"),
        }
        let ran = marker.try_exists().expect("the marker's entry reads");
        assert_eq!(ran, interpreter, "{name}");
    }
}

fn marking(interpreter: bool) -> String {
    let line = if interpreter { "#!/bin/sh\n" } else { "" };
    format!("{line}echo ran > \"${{0%/*}}/ran\"\necho revision\n")
}

/// The probe passes its own environment, so the start tries each candidate along the process's
/// own `PATH`.
#[test]
fn own_path_probe() {
    let Some(directory) = chosen("hardware_host::launch::tests::own_path_probe") else {
        return;
    };
    let environ: Environ = std::env::vars_os().collect();
    let outcome = match git_revision(Path::new("/top"), &environ) {
        Ok(revision) => format!("revision {revision}"),
        Err(RevisionError::Start(error)) => format!("start {:?}", error.raw_os_error()),
        Err(other) => format!("other: {other}"),
    };
    fs::write(directory.join("outcome"), outcome).expect("the outcome is written");
    finished(&directory);
}

#[test]
fn a_git_without_an_interpreter_line_first_on_the_process_s_own_path_fails_the_start() {
    for (name, interpreter) in [("launch-own-refused", false), ("launch-own-run", true)] {
        let scratch = Scratch::new(name);
        let first = scratch.0.join("first");
        fs::create_dir(&first).expect("made");
        program(&first.join("git"), &marking(interpreter));
        let setup = format!("PATH=\"${DIRECTORY}/first:$PATH\"; export PATH");
        alone(
            "hardware_host::launch::tests::own_path_probe",
            &scratch.0,
            Some(&setup),
        );
        let outcome = fs::read_to_string(scratch.0.join("outcome")).expect("the probe ran");
        let expected = if interpreter {
            "revision revision".to_owned()
        } else {
            format!("start {:?}", Some(libc::ENOEXEC))
        };
        assert_eq!(outcome, expected, "{name}");
        let ran = first
            .join("ran")
            .try_exists()
            .expect("the marker's entry reads");
        assert_eq!(ran, interpreter, "{name}");
    }
}

fn facts(path: &OsStr) -> Option<String> {
    mappings_facts(path).map(|facts| json::text(&Value::Object(facts)))
}

/// The facts of a file's bytes: the first `format=` line's value, the sorted functions, the first
/// volume and address, and each invalid UTF-8 sequence replaced by U+FFFD. A CRLF ends its line
/// and leaves no CR. A `\x1c` is ordinary text of the value it stands in, so the `nvme.volume=v=1`
/// behind it is a part of the function `a\x1cnvme.volume=v=1` and the volume is the next line's
/// `v2`. An empty file's facts hold its path, the digest of no bytes, an empty list of functions
/// and nulls. A link to the file gives its facts.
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
            r#"{{"path":{},"sha256":"6199ee948e32ca69a0d8feaeca6c555e0141ec9b159048dc9dc50dc370cc83eb","format":"3","functions":["a\u001cnvme.volume=v=1","b"],"volume":"v2","address":"\ufffd1"}}"#,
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
}

/// The reader tells a path with no entry from each other read that gives no facts. A name the
/// directory does not hold, a name under a directory that does not stand and the record's own
/// path once the record is unlinked read as absent. A directory, a FIFO, a path through a regular
/// file, a name of `PATH_MAX` bytes, which the system takes on no file system, a link to itself
/// and a link whose target is gone read as failed: an entry stands at the path, or its lookup
/// failed for another cause than a missing entry. So does `/proc/self/mem`, which the lookup finds
/// as a regular file and whose read fails. The record and a link to it give facts. A reader that
/// takes every failed lookup for a missing entry reads the path through a file, the long name and
/// the link to itself as absent, one that asks the lookup that follows links alone reads the link
/// whose target is gone as absent, and one that answers absent where a found file gives no bytes
/// reads `/proc/self/mem` so. The FIFO is read in a thread of its own, which a writer's open
/// releases at the helper's bound, so a reader that waits on the FIFO fails the case and does not
/// hold it.
#[test]
fn the_reader_tells_a_path_with_no_entry_from_a_read_that_fails() {
    let scratch = Scratch::new("launch-absent");
    let at = |name: &str| scratch.0.join(name);
    let read = |path: &Path| mappings_read(path.as_os_str());
    let record = at("m");
    fs::write(&record, b"format=4\n").expect("written");
    symlink(&record, at("link")).expect("linked");
    symlink(at("gone"), at("dangling")).expect("linked");
    symlink(at("self"), at("self")).expect("linked");
    fifo(&at("fifo"));
    for facts in ["m", "link"] {
        assert!(
            matches!(read(&at(facts)), Ok(MappingsRead::Facts(_))),
            "{facts}"
        );
    }
    for absent in ["absent", "absent/m"] {
        assert_eq!(read(&at(absent)), Ok(MappingsRead::Absent), "{absent}");
    }
    let long = "n".repeat(libc::PATH_MAX as usize);
    // The empty name is the scratch directory itself.
    for failed in ["", "m/m", "dangling", "self", long.as_str()] {
        assert_eq!(read(&at(failed)), Ok(MappingsRead::Failed), "{failed:?}");
    }
    let (probe, blocked) = (at("fifo"), at("fifo"));
    let probe = move || format!("{:?}", mappings_read(probe.as_os_str()));
    let read_fifo = released("the FIFO's read", probe, || partner(&blocked));
    assert_eq!(read_fifo, "Ok(Failed)", "fifo");
    let memory = Path::new("/proc/self/mem");
    let found = fs::metadata(memory).is_ok_and(|found| found.is_file());
    assert!(found, "the lookup finds a regular file at {memory:?}");
    assert_eq!(read(memory), Ok(MappingsRead::Failed), "{memory:?}");
    fs::remove_file(&record).expect("unlinked");
    assert_eq!(
        read(&record),
        Ok(MappingsRead::Absent),
        "the record unlinked"
    );
    assert_eq!(
        read(&at("link")),
        Ok(MappingsRead::Failed),
        "a link to the unlinked record"
    );
}

/// The test checks two independent results: `mappings_facts` returns `None` for the FIFO, and the
/// watch of the scratch directory, which counts the opens of the test process alone, records none
/// during the probe. The control, a nonblocking reader's open of the same FIFO by the test
/// process, is an entry of the next read.
#[test]
fn a_fifo_at_the_path_is_not_opened() {
    let scratch = Scratch::new("launch-fifo-open");
    let pipe = scratch.0.join("fifo");
    fifo(&pipe);
    let mut opens = Opens::own(&scratch.0);
    let (probe, blocked) = (pipe.clone(), pipe.clone());
    assert!(released(
        "the FIFO's facts",
        move || mappings_facts(probe.as_os_str()).is_none(),
        || partner(&blocked),
    ));
    assert_eq!(opens.opened(), [""; 0], "the FIFO was opened");
    let reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&pipe)
        .expect("the control's reader opens");
    assert!(
        opens.opened().iter().any(|name| name == "fifo"),
        "the control's open is seen"
    );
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

/// A file of [`MAPPINGS_BYTES`] line feeds holds as many lines as bytes and no field the facts
/// keep: its facts are the digest `sha256sum` prints for those bytes, no function and nulls. The
/// pass asks the allocator for under 64 KiB. A row of two string slices for each line is 32 bytes
/// a line on a 64-bit target, a hundred mebibytes, and the count is of the bytes the call asks
/// for on the test's thread, whether or not it frees them, so one byte asked for each line is
/// above the bound as well.
#[test]
fn a_file_of_line_feeds_at_the_byte_limit_gives_its_facts_and_the_pass_keeps_no_line() {
    let data = vec![b'\n'; MAPPINGS_BYTES];
    let (facts, asked) = crate::heap::asked(|| super::facts(OsStr::new("m"), &data));
    assert_eq!(
        json::text(&Value::Object(facts)),
        r#"{"path":"m","sha256":"5327302fdaf78cceb18aa3fc23a01dfe6a5d9cb10ffd4695c4667a5ceb836dd3","format":null,"functions":[],"volume":null,"address":null}"#
    );
    assert!(asked < 1 << 16, "the pass asked for {asked} bytes");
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

/// The reader gives none for an entry that is no regular file, and the opener does not open what
/// its lookup finds to be none: the watch, which counts the opens of the test process alone,
/// sees no open of the FIFO, and it sees the open of the regular file behind it. The FIFO
/// partner lets the probe finish if an open of the FIFO waits for a writer.
#[test]
fn an_object_of_another_type_gives_none_and_is_not_opened() {
    let scratch = Scratch::new("launch-opened");
    let pipe = scratch.0.join("fifo");
    fifo(&pipe);
    let mut opens = Opens::own(&scratch.0);
    let (probe, blocked) = (pipe.clone(), pipe.clone());
    let read = released(
        "the read of a FIFO without a writer",
        move || super::regular_bytes(probe.as_os_str()),
        || partner(&blocked),
    );
    assert_eq!(read, Ok(None));
    assert!(
        opens.present().iter().all(|name| name != "fifo"),
        "the FIFO is opened"
    );
    assert_eq!(super::regular_bytes(OsStr::new("/dev/null")), Ok(None));
    assert_eq!(super::regular_bytes(scratch.0.as_os_str()), Ok(None));
    let file = scratch.0.join("m");
    fs::write(&file, b"format=1\n").expect("written");
    assert_eq!(
        super::regular_bytes(file.as_os_str()),
        Ok(Some(b"format=1\n".to_vec()))
    );
    assert!(
        opens.present().iter().any(|name| name == "m"),
        "the watch sees the open of a regular file"
    );
}

#[test]
fn the_type_check_reads_the_opened_descriptor_and_not_the_name() {
    let scratch = Scratch::new("launch-descriptor");
    let path = scratch.0.join("m");
    fifo(&path);
    let opened = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(&path)
        .expect("the FIFO opens with no writer");
    fs::remove_file(&path).expect("removed");
    fs::write(&path, b"format=1\n").expect("written");
    assert!(fs::metadata(&path).expect("the name resolves").is_file());
    assert_eq!(super::opened_bytes(opened), Ok(None));
    let regular = fs::File::open(&path).expect("the regular file opens");
    assert_eq!(
        super::opened_bytes(regular),
        Ok(Some(b"format=1\n".to_vec()))
    );
}

/// A second thread swaps the name between a link to the null device and a regular file for as
/// long as the case reads. Each swap is one `rename` of a new entry over the name, so the name
/// always stands, and no open of either object waits. A read that judges the object it opened
/// ends in one of two results: none for the null device, or the regular file's bytes. A read that
/// looked the name up again behind its open would, where a swap fell between the two, give the
/// empty bytes of an opened null device that the name calls regular. The case reads for one
/// second and on until it has seen both results, so swaps fell among its reads, and refuses any
/// third result.
#[test]
fn a_read_judges_the_object_it_opened_while_the_name_changes() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let scratch = Scratch::new("launch-swapped");
    let regular = scratch.0.join("regular");
    let (path, spare) = (scratch.0.join("m"), scratch.0.join("spare"));
    fs::write(&regular, b"format=1\n").expect("written");
    fs::hard_link(&regular, &path).expect("linked");
    let stop = AtomicBool::new(false);
    let (mut none, mut bytes) = (0_u64, 0_u64);
    let third = thread::scope(|scope| {
        scope.spawn(|| {
            for device in [true, false].into_iter().cycle() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                if device {
                    symlink("/dev/null", &spare).expect("the spare name links the null device");
                } else {
                    fs::hard_link(&regular, &spare).expect("the spare name links the file");
                }
                fs::rename(&spare, &path).expect("the spare name takes the place of the name");
            }
        });
        let begun = Instant::now();
        let third = loop {
            match super::regular_bytes(path.as_os_str()) {
                Ok(None) => none += 1,
                Ok(Some(read)) if read == b"format=1\n" => bytes += 1,
                other => break Some(other),
            }
            let spent = begun.elapsed();
            let both = none > 0 && bytes > 0;
            if (both && spent >= Duration::from_secs(1)) || spent >= BOUND {
                break None;
            }
        };
        stop.store(true, Ordering::SeqCst);
        third
    });
    assert_eq!(
        third, None,
        "a read gave bytes that are not the regular file's"
    );
    assert!(
        none > 0 && bytes > 0,
        "the reads met {none} null devices and {bytes} regular files within {BOUND:?}"
    );
}

/// `sized` writes a record of two lines, 31 bytes, to `<scratch>/m` and sets the file's length to
/// `len` bytes without writing the added bytes, which read as zeros. It reads the soft file size
/// limit against `len` ahead of its first write.
fn sized(scratch: &Scratch, len: usize) -> PathBuf {
    let path = scratch.0.join("m");
    crate::hit_gate::test_support::fitting(&path, len);
    fs::write(&path, b"format=4\nnvme.bdf=0000:00:1e.0\n").expect("written");
    let record = fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("the record opens");
    let len = u64::try_from(len).expect("a length fits 64 bits");
    crate::hit_gate::test_support::sparse(&record, len);
    path
}

/// A record of exactly [`MAPPINGS_BYTES`] bytes gives its facts: the format and the function of
/// its two lines, and the digest `sha256sum` prints for those lines followed by zero bytes to
/// that length. The reader opens the file once: the watch of the scratch directory counts one
/// open of it by the test process.
#[test]
fn a_mappings_file_at_the_byte_limit_gives_its_facts() {
    let scratch = Scratch::new("launch-at-limit");
    let path = sized(&scratch, MAPPINGS_BYTES);
    let mut opens = Opens::own(&scratch.0);
    assert_eq!(
        facts(path.as_os_str()).expect("facts"),
        format!(
            r#"{{"path":{},"sha256":"38c0bbd1685ff653544bf9b2caadfdb3edfdecd487b8007fdc9fab582b13b821","format":"4","functions":["0000:00:1e.0"],"volume":null,"address":null}}"#,
            quoted(path.as_os_str())
        )
    );
    assert_eq!(
        opens.counted().get("m"),
        Some(&1),
        "the reader opens the file once"
    );
}

/// The same record one byte longer than [`MAPPINGS_BYTES`] is refused: the read names the cause,
/// and the reader gives no facts of it. The reported size alone refuses it: handed that file's
/// metadata and a reader of one byte, `source_bytes` answers too long and leaves the byte unread.
#[test]
fn a_mappings_file_one_byte_past_the_limit_is_refused() {
    let scratch = Scratch::new("launch-past-limit");
    let path = sized(&scratch, MAPPINGS_BYTES + 1);
    assert_eq!(
        mappings_read(path.as_os_str()),
        Err(MappingsRefusal::TooLong)
    );
    assert_eq!(mappings_facts(path.as_os_str()), None);
    let described = fs::File::open(&path).expect("the oversized file opens");
    let mut unread: &[u8] = b"x";
    assert_eq!(
        super::source_bytes(&mut unread, |_| described.metadata()),
        Err(MappingsRefusal::TooLong),
        "the reported size alone refuses the file"
    );
    assert_eq!(unread, b"x", "a file that reports too long is not read");
}

/// The metadata read describes a regular file of nine bytes. A reader that returns those nine
/// bytes gives them; a reader that returns one byte more than that size, or one byte fewer, is
/// refused as changed. A reader that holds ten bytes more than [`MAPPINGS_BYTES`] is refused as
/// changed and too long, and the read leaves nine of them unread: it stops one byte past the
/// limit.
#[test]
fn a_reader_that_returns_more_bytes_than_its_descriptor_reported_is_refused() {
    let scratch = Scratch::new("launch-count");
    let path = scratch.0.join("m");
    fs::write(&path, b"format=4\n").expect("written");
    let described = fs::File::open(&path).expect("the described file opens");
    let read = |mut bytes: &[u8]| super::source_bytes(&mut bytes, |_| described.metadata());
    assert_eq!(read(b"format=4\n"), Ok(Some(b"format=4\n".to_vec())));
    assert_eq!(
        read(b"format=4\nx"),
        Err(MappingsRefusal::Changed),
        "one byte more than the reported size"
    );
    assert_eq!(
        read(b"format=4"),
        Err(MappingsRefusal::Changed),
        "one byte fewer than the reported size"
    );
    assert_eq!(
        MappingsRefusal::Changed.to_string(),
        "changed while it was read"
    );
    let long = vec![b'x'; MAPPINGS_BYTES + 10];
    let mut unread: &[u8] = &long;
    assert_eq!(
        super::source_bytes(&mut unread, |_| described.metadata()),
        Err(MappingsRefusal::Grown)
    );
    assert_eq!(unread.len(), 9, "the read stops one byte past the limit");
}

struct Unreadable;

impl io::Read for Unreadable {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(libc::EIO))
    }
}

/// A read that fails and a metadata read that fails each give no facts and no refusal: the lane
/// treats such a file as one it cannot read, and names no cause of the bound for it. An open that
/// fails and an empty path give the same answer.
#[test]
fn a_read_or_a_metadata_read_that_fails_gives_no_bytes_and_no_refusal() {
    let scratch = Scratch::new("launch-unreadable");
    let path = scratch.0.join("m");
    fs::write(&path, b"format=4\n").expect("written");
    let described = fs::File::open(&path).expect("the described file opens");
    assert_eq!(
        super::source_bytes(&mut Unreadable, |_| described.metadata()),
        Ok(None),
        "a read that fails"
    );
    let mut bytes: &[u8] = b"format=4\n";
    assert_eq!(
        super::source_bytes(&mut bytes, |_| Err(io::Error::from_raw_os_error(libc::EIO))),
        Ok(None),
        "a metadata read that fails"
    );
    assert_eq!(
        super::regular_bytes(scratch.0.join("absent").as_os_str()),
        Ok(None),
        "an open that fails"
    );
    assert_eq!(
        mappings_read(OsStr::new("")),
        Ok(MappingsRead::Failed),
        "an empty path"
    );
}

/// [`a_revision_needs_the_standard_descriptors_and_a_sigchld_that_waits`] runs this probe in a
/// separate process to isolate changes to standard descriptors and SIGCHLD handling.
#[test]
fn start_probe() {
    let Some(directory) = chosen("hardware_host::launch::tests::start_probe") else {
        return;
    };
    let attempt = |present: bool| {
        let path = if present { "bin" } else { "empty" };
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
    let outcome = start_modes(&directory, &directory.join("calls"), attempt);
    fs::write(directory.join("outcome"), outcome.join("\n")).expect("the outcome is written");
    finished(&directory);
}

/// The empty `PATH` directory makes the check order observable: closing descriptors 0 and 1 changes
/// the result from `ENOENT` to a descriptor error. For each of descriptors 0, 1 and 2,
/// `git_revision` refuses the descriptor while it is close-on-exec and gives the revision once the
/// flag is clear, and a read leaves a record lock held through the descriptor in place, where
/// closing a duplicate of it frees the lock. `git_revision` rejects an ignored `SIGCHLD` or
/// `SA_NOCLDWAIT` before launch. Each `started: false` is a probe with no child and no line of
/// the stand-in in `calls`; each `started: true` is that line, written before the read returned.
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
            &scratch.0,
            (mode == "full").then_some("ulimit -n 64"),
        );
        fs::read_to_string(scratch.0.join("outcome")).expect("the probe ran")
    };
    let refusal = |found: &str| {
        format!(
            "refused: the standard descriptors are not all open and inheritable ({found}), so no \
             child is started"
        )
    };
    let closed = refusal("closed: 0, 1");
    assert_eq!(
        run("closed"),
        format!(
            "os error {}\n{closed}\n{closed}\nstarted: false",
            libc::ENOENT
        )
    );
    assert_eq!(
        run("full"),
        format!("{}\nstarted: false", refusal("closed: 0"))
    );
    for number in 0..=2 {
        assert_eq!(
            run(&format!("close-on-exec {number}")),
            format!(
                "{}\nstarted: false\nrevision abc\nstarted: true",
                refusal(&format!("close-on-exec: {number}"))
            ),
            "descriptor {number}"
        );
        assert_eq!(
            run(&format!("record-lock {number}")),
            "before: held\nrevision abc\nafter: held\nafter a closed duplicate: free",
            "descriptor {number}"
        );
    }
    for (mode, reason) in [
        ("ignored", crate::process::SIGCHLD_IGNORED),
        ("nocldwait", crate::process::SIGCHLD_NOCLDWAIT),
    ] {
        assert_eq!(run(mode), format!("refused: {reason}\nstarted: false"));
    }
    assert_eq!(run("default"), "revision abc\nstarted: true");
}

/// Names the start of the role that
/// [`a_signal_raised_on_the_turn_that_sees_git_s_end_stands_ahead_of_the_revision`] runs.
const LAST_TURN: &str = "KESTRIKE_TOOLS_LAUNCH_LAST_TURN";
/// Names the directory in which the role makes its stand-in.
const LAST_TURN_DIRECTORY: &str = "KESTRIKE_TOOLS_LAUNCH_LAST_TURN_DIRECTORY";
const LAST_TURN_CASE: &str =
    "a_signal_raised_on_the_turn_that_sees_git_s_end_stands_ahead_of_the_revision";
/// The longest wait for the role's exit.
const LAST_TURN_LIMIT: Duration = Duration::from_secs(120);

/// The role of the last-turn case. The drop sends SIGKILL to a role that still runs and waits for
/// its end for at most [`crate::process::GRACE`], so an unwinding case returns where the role's
/// end is late.
struct LastTurnRole(Child);

impl Drop for LastTurnRole {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = exited_within(&mut self.0, crate::process::GRACE, None);
    }
}

/// Makes `<directory>/ends/git`, which prints a revision and leaves a descendant that holds both
/// streams. The descendant ends once `<directory>/release` exists, once `<directory>/ends` is
/// gone, which the removal of the case's scratch directory brings, or after 1,500 turns of 0.1
/// seconds, exceeding [`LAST_TURN_LIMIT`].
fn last_turn_stand_in(directory: &Path) {
    fs::create_dir(directory.join("ends")).expect("the stand-in's directory is made");
    let holds = "turn=0; while [ ! -e \"$state/release\" ] && [ -d \"$state/ends\" ] && \
                 [ \"$turn\" -lt 1500 ]; do /usr/bin/sleep 0.1; turn=$((turn + 1)); done";
    let body = format!("#!/bin/sh\nstate=\"${{0%/*}}/..\"; ({holds}) & printf 'abc123\\n'\n");
    program(&directory.join("ends").join("git"), &body);
}

/// Whether this process has no child, by a wait that returns at once and takes no status: it
/// leaves an ended child unreaped for its waiter and fails with `ECHILD` where there is none.
///
/// # Panics
///
/// `waitid` fails other than with `ECHILD` or `EINTR`.
fn no_child() -> bool {
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    loop {
        // SAFETY: all-zero bytes are a valid `siginfo_t`, a local that `waitid` fills and
        // nothing reads.
        let waited = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(libc::P_ALL, 0, &raw mut info, options)
        };
        if waited == 0 {
            return false;
        }
        let error = std::io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ECHILD) => return true,
            Some(libc::EINTR) => {}
            _ => panic!("waitid: {error}"),
        }
    }
}

/// Runs the wait on the stand-in of `directory` in a process whose one child is `git`. The check
/// counts the turns on which the process has no child: the wait has reaped `git` by the first of
/// them, and the check acts on the second, a turn behind the reap on which both streams are
/// still open. The wait runs on a thread named `WAITER`, and the two reader threads inherit that
/// name. On that call the check gathers the ids of the threads that carry the name, from
/// listings of the process's tasks repeated until they have given three ids, and then reads each
/// of the three by its own id: `gated` is how many of them stand. Then it makes the release file
/// and returns only when, read by their ids, one of the three still stands, so both readers have
/// ended before the next turn starts. That turn's call gives the signal, once: a later call
/// gives none, so a wait that read the signal and dropped it returns the revision.
///
/// # Panics
///
/// Fewer than three threads stood behind the gate, or the wait gave anything but the signal.
fn last_turn(directory: &Path) {
    use std::collections::BTreeSet;

    const WAITER: &str = "last-turn-wait";
    let ends = vec![(
        OsString::from("PATH"),
        directory.join("ends").into_os_string(),
    )];
    let listed = || -> BTreeSet<String> {
        fs::read_dir("/proc/self/task")
            .expect("the process lists its threads")
            .filter_map(Result::ok)
            .filter(|task| {
                fs::read_to_string(task.path().join("comm"))
                    .is_ok_and(|name| name.trim_end() == WAITER)
            })
            .map(|task| task.file_name().to_string_lossy().into_owned())
            .collect()
    };
    let stands = |id: &String| match fs::read_to_string(format!("/proc/self/task/{id}/comm")) {
        Ok(name) => name.trim_end() == WAITER,
        Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH)) => false,
        Err(error) => panic!("the name of the thread {id} reads: {error}"),
    };
    let standing = |ids: &BTreeSet<String>| ids.iter().filter(|id| stands(id)).count();
    let (mut behind, mut gated, mut complete, mut given) = (0, 0, false, false);
    let wait = || {
        git_revision_until(Path::new("/top"), &ends, || {
            if complete {
                return if std::mem::replace(&mut given, true) {
                    Ok(())
                } else {
                    Err(15)
                };
            }
            if no_child() {
                behind += 1;
            }
            if behind == 2 {
                let mut ids = listed();
                while ids.len() < 3 {
                    thread::sleep(Duration::from_millis(1));
                    ids.extend(listed());
                }
                gated = standing(&ids);
                fs::File::create_new(directory.join("release")).expect("the release file is made");
                eprintln!("{gated} threads stood behind the gate; the release file is made");
                while standing(&ids) > 1 {
                    thread::sleep(Duration::from_millis(1));
                }
                eprintln!("both reader threads have ended");
                complete = true;
            }
            Ok(())
        })
    };
    let found = thread::scope(|scope| {
        thread::Builder::new()
            .name(WAITER.into())
            .spawn_scoped(scope, wait)
            .expect("the waiting thread starts")
            .join()
            .expect("the wait returns")
    });
    assert_eq!(
        gated, 3,
        "the waiter and its two readers stood behind the gate a turn behind the reap"
    );
    assert!(matches!(found, Err(15)), "{found:?}");
}

/// A reader of the wait ends once every copy of its stream's write end is closed. The process
/// that starts `git` holds those write ends until the start returns, and a child that another
/// of its threads forks in that time keeps a copy of both until it runs its program. The wait
/// therefore runs in a role, a process of its own that reruns this case alone. The role makes
/// the stand-in and starts `git` as its only child, so after `git` exits the stand-in's
/// descendant alone holds the streams. The role's two output streams are one regular file, and
/// the case waits up to [`LAST_TURN_LIMIT`] for its sole child, the role, to exit. The role
/// exits 0 only if [`last_turn`] returns: the waiter and its two readers stood a turn behind
/// the reap, and the signal that the check gave on the turn that saw both readers ended is the
/// wait's result, ahead of the revision `git` wrote. A role that ends otherwise fails the case
/// with the first 64 KiB of its output, read through the descriptor the case kept, once the
/// role is killed and waited for.
#[test]
fn a_signal_raised_on_the_turn_that_sees_git_s_end_stands_ahead_of_the_revision() {
    use std::os::unix::fs::FileExt;

    if started_again(LAST_TURN).is_some() {
        let named = std::env::var_os(LAST_TURN_DIRECTORY).expect("the role's directory is named");
        let directory = Path::new(&named);
        last_turn_stand_in(directory);
        last_turn(directory);
        return;
    }
    if let Err(reason) = crate::process::refuse_ignored_sigchld() {
        panic!("the role is not started: {reason}");
    }
    let scratch = Scratch::new("launch-last-turn");
    let log = fs::File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(scratch.0.join("shown"))
        .expect("the role's output file is made");
    let streams = || Stdio::from(log.try_clone().expect("the output file is duplicated"));
    let id = format!("hardware_host::launch::tests::{LAST_TURN_CASE}");
    let mut role = Command::new(std::env::current_exe().expect("the test executable"));
    role.args([id.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(LAST_TURN_DIRECTORY, &scratch.0)
        .stdin(Stdio::null())
        .stdout(streams())
        .stderr(streams());
    let start = Start::of(&mut role, LAST_TURN);
    let mut role = LastTurnRole(role.spawn().expect("the role starts"));
    let status = exited_within(&mut role.0, LAST_TURN_LIMIT, None).expect("the role is looked at");
    if !status.is_some_and(|status| status.success()) {
        drop(role);
        let mut shown = vec![0; 65_536];
        let shown = match log.read_at(&mut shown, 0) {
            Ok(read) => String::from_utf8_lossy(&shown[..read]).into_owned(),
            Err(error) => format!("the role's output file reads: {error}"),
        };
        panic!("the role ended {status:?} within {LAST_TURN_LIMIT:?}\n{shown}");
    }
    start.expect_taken();
}

#[test]
fn the_last_turn_role_runs_only_with_the_token_of_its_start() {
    crate::restart::role_needs_its_token(
        module_path!(),
        LAST_TURN_CASE,
        LAST_TURN,
        &[LAST_TURN_DIRECTORY],
        &|_| {},
        "the stand-in's directory is made",
    );
    crate::restart::runs_its_own_rows(
        module_path!(),
        LAST_TURN_CASE,
        LAST_TURN,
        &[LAST_TURN_DIRECTORY],
        1,
    );
}

/// The descriptor reports a regular file of exactly [`MAPPINGS_BYTES`] bytes, and the read
/// returns one byte more: the file changed under the read and is past the limit. The refusal
/// says both, the change among them. A reader that tests the excess ahead of the inequality
/// says too long alone, as for a file whose descriptor reported that length.
#[test]
fn a_read_of_one_byte_more_than_a_reported_size_at_the_limit_is_refused_as_changed() {
    let scratch = Scratch::new("launch-grown");
    let path = sized(&scratch, MAPPINGS_BYTES);
    let described = fs::File::open(&path).expect("the described file opens");
    let grown = vec![b'x'; MAPPINGS_BYTES + 1];
    let mut bytes: &[u8] = &grown;
    let refused = super::source_bytes(&mut bytes, |_| described.metadata())
        .expect_err("a read of one byte more than the reported size is refused");
    assert_eq!(
        refused.to_string(),
        "changed while it was read and is longer than 3276766 bytes"
    );
    assert_eq!(bytes, b"", "the read took every byte");
}
