//! The built word `native-install lookups` on the rows of this directory's filters, and under a
//! real signal. A role of the test executable starts the word beneath a seccomp filter that
//! answers `waitid` on a process descriptor for the word as it does for the library's start, and
//! reads what the word left behind as a subreaper reads it: a process that the word started and
//! did not reap falls to the role when the word ends. The signal's case starts the word itself
//! and signals it through a process descriptor of the child it holds.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::binary::DEFAULTS;
use super::support::{
    FILTERS, PIDFD_REFUSED, SIGNALLED, Stage, WAIT_BY_ID_REFUSED, WAIT_CHILDLESS, WAIT_INTERRUPTED,
    WAIT_REFUSED, WAIT_RUNNING, refused, tool,
};
use crate::pre_push_checks::push::{BINARY, Tool, finished, top};
use crate::process_support::{Pinned, marker};
use crate::restart::{Start, shell_word, started_again};

/// The variable that names the directory of a started role, which holds its request and what
/// the word gave.
const PLACE: &str = "BOUNDED_START_LOOKUPS_PLACE";

const ROLE: &str = "bounded_start::lookups::a_started_role_starts_the_built_word_its_request_names";

/// The longest run the role gives the word: the witness's two waits of ten seconds each, for
/// its child's end and for its reap, and ten seconds more. A word that is still running then is
/// killed by the role, which holds it unreaped.
const BOUND: Duration = Duration::from_secs(30);

/// The frame of the word's refusal ahead of its first probe, around the witness's sentence.
const REFUSAL: [&str; 2] = [
    "native-install: this host does not let the word end a probe's process group, so no probe \
     was started: ",
    "; the group's stop needs Linux 5.4 or later and a process that may open a process \
     descriptor and wait through it\n",
];

/// The words of the word behind the tool's name: one header, no library and no package, so the
/// one probe is a start of the compiler. The link's output is a name that no probe of these
/// words writes.
const WORDS: [&str; 6] = [
    "native-install",
    "lookups",
    "unwritten",
    "one.h",
    "--libraries",
    "--packages",
];

/// What a role read of the word it started.
struct Word {
    /// The exit code, `None` for a word that a signal ended, the role's SIGKILL at [`BOUND`]
    /// included.
    code: Option<i32>,
    stdout: String,
    stderr: String,
    /// Whether the word ended by itself inside [`BOUND`].
    returned: bool,
    /// What the kernel held of a child of the role once the role had reaped the word: the
    /// empty text where it held none, and the role's sentence where the word left a process.
    left: String,
}

/// `under` starts a role with `settings` on a stage whose stand-in compiler writes the marker
/// `ran` as its first act, and returns what the role read of the word beside whether the
/// marker stands.
fn under(settings: &[&str]) -> (Word, bool) {
    let scratch = Stage::new();
    let ran = scratch.path().join("ran");
    let body = format!("printf ran > {}\ncat > /dev/null\n", shell_word(&ran));
    scratch.stand_in("cc", &body);
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command
        .args(["--exact", ROLE, "--test-threads", "1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let start = Start::of(&mut command, PLACE);
    let stage = scratch.path().to_str().expect("a UTF-8 path");
    let request = format!("{}\n{stage}\n", settings.join(" "));
    fs::write(start.place().join("request"), request).expect("the request is written");
    let role = finished(Tool::from(command.spawn().expect("the role starts")));
    let shown = format!("{role:?}");
    assert_eq!(role.code, Some(0), "the role ran: {shown}");
    let read = |name: &str| {
        let path = start.place().join(name);
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{name}: {error}: {shown}"))
    };
    let code = read("code");
    let word = Word {
        code: code.parse().ok(),
        stdout: read("stdout"),
        stderr: read("stderr"),
        returned: read("returned") == "yes",
        left: read("left"),
    };
    let started = match marker(&ran) {
        Ok(bytes) => {
            assert_eq!(bytes, b"ran", "the marker of the stand-in compiler");
            true
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => panic!("the marker {}: {error}", ran.display()),
    };
    (word, started)
}

/// The word starts no probe on a host where a wait through a process descriptor does not show
/// that an unreaped child has ended, and it returns there inside its bound with nothing of its
/// own left behind. The rows are the filters of this directory's start: `wait-childless`
/// answers `waitid` on a process descriptor with `ECHILD`, the answer that the group's stop
/// reads as a reap by another waiter and then sends no signal on, and `wait-interrupted`
/// answers it with `EINTR` at every call. On each the word exits 1 with the witness's sentence
/// on standard error and nothing on standard output, the stand-in compiler has written no
/// marker, the word ended by itself inside [`BOUND`], and the kernel holds no child of the
/// role, which is the subreaper that a witness or a compiler the word did not reap falls to.
/// A third row is `wait-interrupted` with SIGTERM recorded ahead of the witness: the signal
/// is pending and blocked at the word's start, and the word's handlers record it when they
/// unblock it, ahead of the witness. The word's one sentence on that row is the witness's,
/// and the case takes no other: the word asks the witness ahead of its look at the record,
/// which stands directly ahead of each probe's start, as the library's start asks its witness
/// ahead of its last look at the record (the row `signalled-and-refused` of `ends.rs`). A
/// word that looked at the record first gives the signal's sentence there.
///
/// Two rows are controls. With no filter the word exits 0 and the compiler has written its
/// marker, so a marker that is absent is a compiler that did not start. With the signal alone
/// the word passes the witness and stops at its first probe with the signal's sentence, so the
/// signal of the third row is recorded when the witness runs.
///
/// A word that took `ECHILD` for its own process as the host's pass starts the compiler on
/// `wait-childless`, cannot stop it, and leaves it to the role. A word that asks again at
/// every `EINTR` is still running at [`BOUND`] on both `wait-interrupted` rows.
///
/// Each wait has a bound: the role holds the word for at most [`BOUND`], the case holds the
/// role for the two minutes of `finished`, and the role's look for a child waits for none.
/// The case lets one wrong word pass: one that starts a compiler and ends and reaps it ahead
/// of the stand-in's first act, the write of its marker.
///
/// The four further rows are the other filters of the library's start that the role can run
/// under, each with the sentence of the witness's step that it fails: the open of the
/// descriptor, the wait through it with an error and with no status, and the wait by the
/// child's id. They hold the word's witness to the rows that hold the start's, of which it is
/// a copy. The start's row `waitpid-refused` is none of them: its filter fails the role's own
/// wait for the word.
#[test]
fn the_built_word_starts_no_probe_where_a_descriptor_wait_shows_no_ended_child() {
    let denied = io::Error::from_raw_os_error(libc::EPERM);
    let unstoppable = "so no stop could signal a probe";
    let through = "waitid on a process descriptor";
    let childless = format!(
        "{through} answered ECHILD for an ended child that is held unreaped, {unstoppable}"
    );
    let interrupted = format!(
        "{through} failed, {unstoppable}: {}",
        io::Error::from_raw_os_error(libc::EINTR)
    );
    let unopened = format!("a process descriptor cannot be opened, {unstoppable}: {denied}");
    let unwaited = format!("{through} failed, {unstoppable}: {denied}");
    let running = format!("{through} reported a running child for an ended one, {unstoppable}");
    let unasked = format!("the wait for the witness failed: {denied}");
    let refusal = |why: &str| Some(format!("{}{why}{}", REFUSAL[0], REFUSAL[1]));
    let signalled = "native-install: signal 15 ended the wait for the probe cc\n";
    let rows: [(&str, &[&str], Option<String>); 9] = [
        ("control", &[], None),
        ("signalled", &[SIGNALLED], Some(signalled.to_owned())),
        ("wait-childless", &[WAIT_CHILDLESS], refusal(&childless)),
        (
            "wait-interrupted",
            &[WAIT_INTERRUPTED],
            refusal(&interrupted),
        ),
        (
            "wait-interrupted-and-signalled",
            &[WAIT_INTERRUPTED, SIGNALLED],
            refusal(&interrupted),
        ),
        ("refused", &[PIDFD_REFUSED], refusal(&unopened)),
        ("wait-refused", &[WAIT_REFUSED], refusal(&unwaited)),
        ("wait-running", &[WAIT_RUNNING], refusal(&running)),
        (
            "wait-by-id-refused",
            &[WAIT_BY_ID_REFUSED],
            refusal(&unasked),
        ),
    ];
    let mut faults = Vec::new();
    for (name, settings, refused) in rows {
        let (word, started) = under(settings);
        let mut fault = |holds: bool, what: String| {
            if !holds {
                faults.push(format!("{name}: {what}"));
            }
        };
        fault(word.returned, format!("the word ran past {BOUND:?}"));
        fault(word.left.is_empty(), format!("the word left {}", word.left));
        let ended = (word.code, word.stdout.as_str(), word.stderr.as_str());
        let (expected, starts) = match &refused {
            None => ((Some(0), "", ""), true),
            Some(line) => ((Some(1), "", line.as_str()), false),
        };
        fault(ended == expected, format!("the word gave {ended:?}"));
        let compiler = if started { "started" } else { "did not start" };
        fault(started == starts, format!("the compiler {compiler}"));
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

/// What the kernel holds of a child of this process, the empty text where it holds none. `left`
/// reaps each ended child it finds and names it, and names a child that runs without a wait
/// for its end.
fn left() -> String {
    let mut found = Vec::new();
    loop {
        // SAFETY: zero bytes are a valid `siginfo_t`, which `waitid` writes during the call
        // alone; `P_ALL` reads no id, and `si_pid` reads the id `waitid` set for a reaped child
        // or the zero it left where no child had ended.
        let (asked, id) = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let asked = libc::waitid(libc::P_ALL, 0, &mut info, libc::WEXITED | libc::WNOHANG);
            (asked, info.si_pid())
        };
        if asked == -1 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ECHILD) {
                found.push(format!("the wait for any child failed: {error}"));
            }
            break;
        }
        if id == 0 {
            found.push("a child that runs".to_owned());
            break;
        }
        found.push(format!("the ended child {id}"));
    }
    found.join("; ")
}

/// In a process that [`under`] started, the role reads its request, makes itself the
/// subreaper of its descendants, installs each filter of [`FILTERS`] that the request names in
/// its thread, and starts the built word on the request's stage with both streams into files
/// of its place. The word starts with SIGHUP, SIGINT and SIGTERM at their default actions, so
/// its handlers stand whatever the case was started under, and for [`SIGNALLED`] with SIGTERM
/// blocked and pending, which the word's handlers record once they unblock it. The role holds
/// the word unreaped for at most [`BOUND`], kills a word that still runs then, and writes what
/// [`left`] finds behind the word's reap. In every other process it returns at once.
#[test]
fn a_started_role_starts_the_built_word_its_request_names() {
    let Some(place) = started_again(PLACE) else {
        return;
    };
    let request = fs::read_to_string(place.join("request")).expect("the request reads");
    let mut lines = request.lines();
    let settings = lines.next().expect("the settings");
    let settings: Vec<&str> = settings.split_whitespace().collect();
    let stage = Path::new(lines.next().expect("a stage"));
    const ZERO: libc::c_ulong = 0;
    // SAFETY: `prctl` reads four `c_ulong` words, and reads them as integers alone for
    // `PR_SET_CHILD_SUBREAPER`.
    let adopts = unsafe {
        libc::prctl(
            libc::PR_SET_CHILD_SUBREAPER,
            1 as libc::c_ulong,
            ZERO,
            ZERO,
            ZERO,
        )
    };
    assert_eq!(adopts, 0, "{}", io::Error::last_os_error());
    for (name, call, first, errno) in FILTERS {
        if settings.contains(&name) {
            refused(call, first, errno);
        }
    }
    let file = |name: &str| File::create_new(place.join(name)).expect("a file of the place");
    let mut command = Command::new(BINARY);
    command
        .arg(top())
        .args(WORDS)
        .env("PATH", format!("{}:/usr/bin:/bin", stage.display()))
        .env_remove("CC")
        .current_dir(stage)
        .stdin(Stdio::null())
        .stdout(file("stdout"))
        .stderr(file("stderr"));
    let pending = settings.contains(&SIGNALLED);
    // SAFETY: between `fork` and `execve` the closure calls the async-signal-safe `signal`,
    // `sigemptyset`, `sigaddset`, `sigprocmask` and `raise` alone. The signal set lives on the
    // child's stack.
    unsafe {
        command.pre_exec(move || {
            for signal in [libc::SIGHUP, libc::SIGINT, libc::SIGTERM] {
                if libc::signal(signal, libc::SIG_DFL) == libc::SIG_ERR {
                    return Err(io::Error::last_os_error());
                }
            }
            if pending {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut set);
                libc::sigaddset(&mut set, libc::SIGTERM);
                if libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0
                    || libc::raise(libc::SIGTERM) != 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let begun = Instant::now();
    let mut word = command.spawn().expect("the word starts");
    let status = loop {
        if let Some(status) = word.try_wait().expect("the word is polled") {
            break Some(status);
        }
        if begun.elapsed() >= BOUND {
            word.kill().expect("the word is killed");
            word.wait().expect("the word is reaped");
            break None;
        }
        thread::sleep(Duration::from_millis(5));
    };
    let left = left();
    let code = status.and_then(|status| status.code());
    let code = code.map_or_else(|| "none".to_owned(), |code| code.to_string());
    let written = |name: &str, text: &str| {
        fs::write(place.join(name), text).unwrap_or_else(|error| panic!("{name}: {error}"));
    };
    written("left", &left);
    written("returned", if status.is_some() { "yes" } else { "no" });
    written("code", &code);
}

/// The pause of the signal's case between the end of the probe's program and its signal: the
/// word reads that end within one poll of twenty milliseconds, ends the probe's group and
/// reaps the program, and waits for the stream from then on.
const SETTLED: Duration = Duration::from_secs(2);

/// The signal's case requires the word's return within `PROMPT` of its signal, far inside the
/// minute of a probe's limit, at which a word that read no signal gives the stream up.
const PROMPT: Duration = Duration::from_secs(15);

/// A real signal that the word takes while it waits for the rest of a failed probe's standard
/// error ends that wait. The stand-in compiler starts a helper in a session of its own, so
/// outside the probe's process group, which holds the probe's standard error open; the
/// compiler waits until the helper stands in that session, then exits 1. The word ends the
/// probe's group, which does not reach the helper, and waits for the stream's end.
///
/// The case signals no process by a number: it reads the end of the probe's program from a
/// holders' FIFO that the program alone writes, and that the helper is started and holds on
/// from a second one. [`SETTLED`] behind the program's end it sends SIGTERM to the word
/// through a process descriptor of the child it holds. The word exits 1 within [`PROMPT`]
/// with the signal's sentence on standard error and nothing on standard output, and the helper
/// still holds the stream then, so the stream's end did not end the wait. The helper reads a
/// FIFO whose one write end the case holds, and ends at that descriptor's close, which the
/// case's unwinding makes as well.
///
/// A word that read no signal in that wait gives the stream up at the probe's limit, a minute
/// from the probe's start, with another sentence. A signal that the word takes ahead of the
/// wait for the stream gives the same sentence; [`SETTLED`] is what puts the signal into that
/// wait, and a case whose word was slower than that shows less and does not fail.
#[test]
fn a_signal_to_the_built_word_ends_its_wait_for_the_rest_of_a_failed_probe_s_standard_error() {
    let scratch = Stage::new();
    let (mut leader, leading) = scratch.holders("leader");
    let (mut helper, helping) = scratch.holders("helper");
    let (ready, held) = (scratch.fifo("ready"), scratch.fifo("held"));
    // One descriptor for both ends: its open waits for no reader, and it is the FIFO's one
    // write end, so the helper's read ends at its close.
    let writer = OpenOptions::new().read(true).write(true).open(&held);
    let writer = writer.expect("the helper's FIFO opens");
    let body = format!(
        "setsid /bin/sh -c 'exec 3>\"$1\"; printf x >&3; : >\"$2\"; read -r line <\"$3\"' sh \
         {helping} {ready} {held} &\nread -r line <{ready}\nexec 3>{leading}\nprintf x >&3\n\
         exit 1\n",
        helping = shell_word(&helping),
        ready = shell_word(&ready),
        held = shell_word(&held),
        leading = shell_word(&leading),
    );
    scratch.stand_in("cc", &body);
    let mut command = tool(&scratch, &DEFAULTS, &WORDS);
    command.env_remove("CC").stdin(Stdio::null());
    let child = command.spawn().expect("the word starts");
    let pinned = Pinned::child(&child);
    let word = Tool::from(child);
    assert!(leader.ended(), "the probe's program ended");
    assert!(helper.held(), "the helper holds the probe's standard error");
    thread::sleep(SETTLED);
    let signalled = Instant::now();
    assert!(pinned.signal(libc::SIGTERM).expect("SIGTERM is sent"));
    pinned.released();
    let run = finished(word);
    let behind = signalled.elapsed();
    let holds = helper.held();
    drop(writer);
    assert!(helper.ended(), "the helper ended at its FIFO's close");
    assert!(holds, "the helper held the stream when the word returned");
    let sentence = "native-install: signal 15 ended the wait for the probe cc\n";
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (Some(1), "", sentence)
    );
    assert!(behind < PROMPT, "{behind:?}");
}
