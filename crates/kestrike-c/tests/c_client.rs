//! The C program of the hosted client's exercise and its reload host build
//! from the one header, load, refuse their words and reach the library's
//! start.
//!
//! The target is the two programs' build: it compiles `native/c_client.c`
//! and `native/c_reload.c` against `include/kestrike.h` under [`BUILD`] and
//! places each beside the library [`shipped::library`] builds. The service
//! is linked against that library; the reload host names none and loads it
//! through `dlopen`.
//!
//! No case starts a runtime: each holds what a process shows without one,
//! as its own comment states. The ready line's case and the signals' case
//! each run a `serve` to its end over `c_client/scripted.c`, a stand-in for
//! the library whose start answers with no runtime behind it, and the hold's
//! case runs one to its hold behind a stop that the stand-in reports as
//! contained. The two peers' case reads from the stand-in what the start of
//! a line with a second `--peer` was given, and the peers' fact's case asks
//! a `serve` over the stand-in its `status` and reads the rows the
//! stand-in's script gives. The lock's case reads from the stand-in what an
//! ask for the hosted program's lock meets ahead of a `serve`'s look at an
//! earlier start's `end` record, ahead of each of its removals
//! and at its start, the refusal's case asks for that lock from outside
//! while a refused start's line stands on an error stream with no room,
//! and the end record's case reads each of its
//! refusals a second time from a `serve` over the stand-in under its script
//! `told`, by which its start writes a line where it is entered. The exercise's case, the sessions' case, the
//! put's case, the unread session's case and the late wake's case run
//! the request steps over the stand-in's scripted owner, which keeps what a
//! put published and takes an owner change between two lines, and the
//! exercise's case has the hosted program's `check requests` read the
//! service, in a child of this executable. The scripted owner is no
//! runtime: the request driver, a session's opening and the threaded step
//! over more than one thread are shown against a started runtime alone,
//! on the lab's host pair.
//! Over the stand-in with no scripted owner the one `miss` of the peers'
//! fact's case fails and leaves its fact.
//!
//! The cases need `cc`, `readelf`, `sha256sum`, `/bin/sh` with `flock`, `kill` and `sleep`
//! on its default path, a procfs at `/proc`, and the native install, and a
//! target directory on a file system of the rule of owner's list that no
//! other user can write, with the directories above it, under a mask that
//! makes a directory so, and with no link in its path: the programs hold a
//! key file and a state directory to that rule.
//! They have no skip. The start's answer also needs a CPU below the native
//! environment's limit on a core's number for the polling thread, as the
//! `header` target's first program does, and the `stop` case a host whose
//! free hugepages of its least pool by name stand still through the case.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

#[expect(
    dead_code,
    reason = "the target places each program beside the library and runs it there, so the helper's own run of a program stays unused"
)]
mod shipped;

use std::collections::BTreeSet;
use std::env;
use std::ffi::OsString;
use std::fs::{self, TryLockError};
use std::io::{self, BufRead, BufReader, ErrorKind, PipeReader, PipeWriter, Read, Write};
use std::os::fd::AsRawFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::net::{SocketAddr, UnixDatagram, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, Output, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

/// The words each program compiles and links under: C11, pedantic, each
/// warning an error, `-O2`, a run path of the program's own directory, and
/// every symbol bound at the load, where a first call cannot fail.
const BUILD: &str = "-std=c11 -pedantic -Wall -Wextra -Werror -O2 -Wl,-rpath,$ORIGIN -Wl,-z,now";

/// Compiles `native/<name>.c` against the header with `link`'s words and
/// places the program beside the shipped library, under `name`. The
/// compiler writes into a directory of this call's own, and one rename then
/// puts the program in place, so a test process that runs the program
/// meanwhile keeps the file it started.
fn built(name: &str, link: &[&str]) -> PathBuf {
    let library = shipped::library();
    let directory = library.parent().expect("the library has a directory");
    let (own, placed) = (shipped::own_dir("c_client"), directory.join(name));
    let mut compile = Command::new("cc");
    compile.args(BUILD.split(' ')).arg("-I");
    compile.arg(shipped::crate_dir().join("include"));
    compile.arg(shipped::crate_dir().join(format!("native/{name}.c")));
    compile.arg("-o").arg(own.join(name)).arg("-L");
    shipped::output(compile.arg(directory).args(link));
    fs::rename(own.join(name), &placed).expect("the program is put in place");
    fs::remove_dir(own).expect("the compiler's directory is removed");
    placed
}

/// The service, linked against the shipped library, built once a process.
fn client() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| built("c_client", &["-lkestrike_c", "-pthread"]))
}

/// The reload host, which names no library at link time, built once.
fn reload() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| built("c_reload", &["-ldl"]))
}

/// The variable under which this test executable is started as the hosted
/// client's `check requests`, a process apart: its value is that step's
/// words behind its two names, a line feed apart. [`asked`] starts such a
/// child for a line that opens with `?`, as the one case [`CHECKER`] alone,
/// and that case's body is the check where the variable stands. The check
/// is the cache crate's own, `run_client`, which the program
/// `kestrike-client` calls and nothing else: the function the exercise runs
/// against this service, at no build of that program.
const CHECKING: &str = "KESTRIKE_C_CLIENT_CHECKS";

/// The case whose body is the hosted check in a child of [`CHECKING`].
const CHECKER: &str = "program::the_exercise_s_steps_put_again_behind_a_restart_and_a_takeover_and_status_states_both";

/// The words of the hosted program's `check requests` behind its state
/// directory, for the exercise's case: the case's seed and cycle and the
/// shape of its threaded step.
const CHECK: &str = "--seed 7 --cycle 2 --threads 1 --gets 4";

/// Runs the hosted program's `check requests` with the words of
/// [`CHECKING`] and ends the process with its status, where the variable
/// stands; returns where it does not.
fn checked() {
    let Some(words) = env::var_os(CHECKING) else {
        return;
    };
    let words = words.into_string().expect("the words are text");
    let step = ["check", "requests"].into_iter().chain(words.lines());
    let status = kestrike::native::hosted::run_client(step.map(OsString::from), None);
    process::exit(status.into());
}

/// What `program` did with `words`, started with an empty environment, so
/// with no library path but its own run path and no notify socket: its
/// status, its standard output and its error stream. It runs under
/// `timeout`, which kills a program that is still up two minutes on.
fn ran(program: &Path, words: &[String]) -> (Option<i32>, String, String) {
    ran_under(program, words, &[])
}

/// [`ran`] with `scripts` as the program's whole environment: the scripts
/// of the stand-in the program is linked against, each the name of its
/// environment variable and its word.
fn ran_under(
    program: &Path,
    words: &[String],
    scripts: &[(&str, &str)],
) -> (Option<i32>, String, String) {
    let mut run = Command::new("timeout");
    let run = run.args(["-s", "KILL", "120"]).arg(program).args(words);
    let run = run.env_clear().envs(scripts.iter().copied()).output();
    let run: Output = run.unwrap_or_else(|error| panic!("{program:?} did not start: {error}"));
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (run.status.code(), text(&run.stdout), text(&run.stderr))
}

/// Linux's `O_NONBLOCK` in its generic table of open flags, which AArch64
/// and x86-64 use.
const NONBLOCK: i32 = 0o4000;

/// An open of the pipe that `room` writes to, of this call's own, that does
/// not block and so leaves `room` as it stood.
fn unwaiting(room: &PipeWriter) -> fs::File {
    let own = format!("/proc/self/fd/{}", room.as_raw_fd());
    let mut second = fs::OpenOptions::new();
    let second = second.write(true).custom_flags(NONBLOCK).open(own);
    second.expect("the pipe is opened a second time")
}

/// Fills the pipe that `room` writes to, through an open of this call's own
/// that does not block and so leaves `room` as it stood: line feeds, in
/// portions that halve where the pipe turns one back, until it turns back
/// one byte. A write to `room` then waits for the pipe's reader.
fn brimmed(room: &PipeWriter) {
    let mut second = unwaiting(room);
    let feeds = [b'\n'; 4096];
    let mut portion = feeds.len();
    while portion > 0 {
        match second.write(&feeds[..portion]) {
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock => portion /= 2,
            Err(error) => panic!("the pipe could not be filled: {error}"),
        }
    }
}

/// Whether the pipe that `room` writes to has no room: a write of one byte
/// that does not wait, through an open of this call's own, is turned back.
fn brimful(room: &PipeWriter) -> bool {
    let turned = unwaiting(room).write(b"\n");
    matches!(turned, Err(error) if error.kind() == ErrorKind::WouldBlock)
}

/// Starts `program` with `words` over an error stream that is a pipe with
/// no room, so the first line it writes there stands until this call reads.
/// The pipe is shown to have no room ahead of the start, and the program
/// runs under `timeout`, which kills one that is still up six minutes on,
/// so each wait of this call has its bound.
/// It waits until the scene's state directory holds the program's own
/// lock's entry, `c_client.lock`, which a `serve` makes behind its look at
/// the hosted program's lock, and then asks for the lock of the entry
/// `bind.lock` every [`TURN`], through an open of its own and without a
/// wait, until an ask takes it or [`LIMIT`] has passed. It reads whether the
/// program is still up behind the asks, gives the lock back, reads the pipe
/// to its end and waits for the program. Returns whether an ask took the
/// lock with the program still up, so while its line's write stood, the
/// program's status, and what it wrote behind the pipe's filling.
///
/// # Panics
///
/// Panics where a step of the run fails, and where the program ended or
/// [`LIMIT`] passed with no entry of the program's own lock, which ends it.
fn stalled(scene: &Scene, program: &Path, words: &[String]) -> (bool, Option<i32>, String) {
    stalled_beside(scene, program, words, || ()).0
}

/// [`stalled`] with `beside`, an act of the case's that runs while the
/// program's line stands: behind the ask that took the lock of `bind.lock`,
/// which is given back first, and ahead of the pipe's read. The program
/// counts as up only where it is up at that ask's end and behind the act as
/// well. Returns what [`stalled`] returns, and what the act returned.
///
/// # Panics
///
/// Panics as [`stalled`] does.
fn stalled_beside<T>(
    scene: &Scene,
    program: &Path,
    words: &[String],
    beside: impl FnOnce() -> T,
) -> ((bool, Option<i32>, String), T) {
    let (mut out, room) = io::pipe().expect("a pipe is made");
    brimmed(&room);
    assert!(
        brimful(&room),
        "the pipe has room ahead of the program's start"
    );
    // The command holds the pipe's write end, and the pipe ends only without it: the command drops with its block.
    let mut run = {
        let mut run = Command::new("timeout");
        run.args(["-s", "KILL", "360"]).arg(program);
        run.args(words).env_clear();
        run.stdin(Stdio::null()).stdout(Stdio::null()).stderr(room);
        run.spawn().expect("the program starts")
    };
    let (own, began) = (scene.state.join("c_client.lock"), Instant::now());
    while !own.exists() {
        let ended = run.try_wait().expect("the program is waited for");
        if ended.is_some() || began.elapsed() > LIMIT {
            let _ = run.kill();
            let _ = run.wait();
            panic!("the program made no entry of its own lock: {ended:?}");
        }
        thread::sleep(TURN);
    }
    let hosted = fs::File::open(scene.state.join("bind.lock")).expect("the lock's entry");
    let began = Instant::now();
    let mut took = hosted.try_lock().is_ok();
    while !took && began.elapsed() < LIMIT {
        thread::sleep(TURN);
        took = hosted.try_lock().is_ok();
    }
    let up = run.try_wait().expect("the program is waited for").is_none();
    drop(hosted);
    let met = beside();
    let up = up && run.try_wait().expect("the program is waited for").is_none();
    let mut text = String::new();
    let read = out.read_to_string(&mut text);
    read.expect("the program's error stream is read");
    let status = run.wait().expect("the program is waited for");
    let said = text.trim_start_matches('\n').to_owned();
    ((took && up, status.code(), said), met)
}

fn entries(directory: &Path) -> Vec<String> {
    let listed = fs::read_dir(directory);
    let listed = listed.unwrap_or_else(|error| panic!("{directory:?}: {error}"));
    let name = |entry: std::io::Result<fs::DirEntry>| entry.expect("an entry is read").file_name();
    let names = listed.map(|entry| name(entry).to_string_lossy().into_owned());
    names.collect::<BTreeSet<_>>().into_iter().collect()
}

/// The service linked against `c_client/scripted.c`, a stand-in for the
/// library, each built under [`BUILD`] in the directory `own`: the stand-in
/// under the library's file name, where the service's run path finds it.
/// The stand-in's start answers with no runtime behind it, and its `poll`
/// holds back the answer for the service's first line as a run's script says.
fn scripted(own: &Path) -> PathBuf {
    let source = |name: &str| shipped::crate_dir().join(name);
    let compiler = || {
        let mut compile = Command::new("cc");
        compile.args(BUILD.split(' ')).arg("-I");
        compile.arg(source("include"));
        compile
    };
    let mut library = compiler();
    library.args(["-shared", "-fPIC"]);
    library.arg(source("tests/c_client/scripted.c"));
    shipped::output(library.arg("-o").arg(own.join("libkestrike_c.so")));
    let mut service = compiler();
    service.arg(source("native/c_client.c")).arg("-o");
    service.arg(own.join("c_client")).arg("-L").arg(own);
    shipped::output(service.args(["-lkestrike_c", "-pthread"]));
    own.join("c_client")
}

/// The bound of a line of the service, which its source states as `TOLD_MS`.
fn bound() -> Duration {
    let source = fs::read_to_string(shipped::crate_dir().join("native/c_client.c"));
    let source = source.expect("the service's source is read");
    let stated = source
        .lines()
        .find_map(|line| line.strip_prefix("#define TOLD_MS "));
    let stated = stated.expect("the line of the bound").parse();
    Duration::from_millis(stated.expect("the bound is a number"))
}

/// How far past its bound a late line is held: the service counts the time
/// of a line in whole microseconds, and the stand-in cuts its half of the
/// bound to a whole millisecond.
const PAST: Duration = Duration::from_millis(10);
/// How long one look at the notify socket waits for a datagram.
const TURN: Duration = Duration::from_millis(50);
/// How long a `serve` over the stand-in has to end.
const LIMIT: Duration = Duration::from_secs(120);

/// The three signals a write of the service can raise, each with its number
/// in Linux's generic signal table, which AArch64 and x86-64 use.
const WRITE_SIGNALS: [(&str, u32); 3] = [("SIGPIPE", 13), ("SIGTTOU", 22), ("SIGXFSZ", 25)];

/// The line the service writes on its error stream ahead of its hold behind
/// a stop whose report reads the contained outcome.
const HOLDS: &str =
    "c_client: the stop's report reads the contained outcome, so the process stays alive";

/// The line the service writes on its error stream ahead of its hold behind
/// a stop whose report names the start's stages.
const NOTICED: &str =
    "c_client: the stop returned on a containment's notice, so the process stays alive";

/// The word the stand-in writes on the service's error stream in the call
/// the service stays in, `SCRIPTED_HELD` of `c_client/scripted.c`: only a
/// process that stays writes it.
const HELD: &str = "scripted: held";

/// What a `serve` over the stand-in left: its status, the lines of its
/// standard output that hold a byte, its error stream, each datagram that
/// reached the notify socket, and the signals it ignored where the first
/// datagram arrived, which a run that told nothing leaves unread.
#[derive(Debug)]
struct Served {
    status: Option<i32>,
    lines: Vec<String>,
    err: String,
    told: Vec<String>,
    ignored: Option<u64>,
}

/// The signals the process `id` ignores, as the kernel records them: the
/// `SigIgn` line of the process's `status` under `/proc`, in which bit
/// `n - 1` stands for the signal of number `n`.
fn ignores(id: u32) -> u64 {
    let status = fs::read_to_string(format!("/proc/{id}/status"));
    let status = status.expect("the process's status is read");
    let set = status.lines().find_map(|line| line.strip_prefix("SigIgn:"));
    let set = set.expect("the status holds its SigIgn line");
    u64::from_str_radix(set.trim(), 16).expect("the set is hexadecimal")
}

/// Sends the process `id` the service manager's stop, SIGTERM, through the
/// shell's `kill`.
fn stopped(id: u32) {
    let mut kill = Command::new("/bin/sh");
    kill.args(["-c", "kill -TERM \"$1\"", "sh"]);
    shipped::output(kill.arg(id.to_string()));
}

/// Starts `service`, the service over the stand-in, with `words` as
/// a service manager runs a unit, under `scripts`, the stand-in's scripts,
/// each the name of its environment variable and its word. The unit's notify
/// socket is a datagram socket of this call's own, under the first free name
/// of the abstract namespace among those of this process's id and a count,
/// whose read waits [`TURN`]; its standard output is a pipe, whose read end
/// this returns behind the unit and the socket, and its error stream is piped.
fn unit(
    words: &[String],
    service: &Path,
    scripts: &[(&str, &str)],
) -> (Child, UnixDatagram, PipeReader) {
    let named = |count: u32| {
        let name = format!("kestrike-c_client-{}-{count}", process::id());
        let address = SocketAddr::from_abstract_name(&name).expect("an abstract name");
        match UnixDatagram::bind_addr(&address) {
            Ok(manager) => Some((name, manager)),
            Err(error) if error.kind() == ErrorKind::AddrInUse => None,
            Err(error) => panic!("the notify socket could not be bound: {error}"),
        }
    };
    let (name, manager) = (0..).find_map(named).expect("one of the names is free");
    let waits = manager.set_read_timeout(Some(TURN));
    waits.expect("the notify socket's wait is set");
    let (out, room) = io::pipe().expect("a pipe is made");
    let mut run = Command::new(service);
    run.args(words).env_clear();
    run.env("NOTIFY_SOCKET", format!("@{name}"));
    run.envs(scripts.iter().copied());
    run.stdin(Stdio::null()).stdout(room).stderr(Stdio::piped());
    // The command holds the pipe's write end, and the pipe ends only without it: the command drops here.
    (run.spawn().expect("the service starts"), manager, out)
}

/// Runs `service`, the service over the stand-in, with the scene's words as
/// [`unit`] starts it: its
/// standard output is a pipe that this call reads to its end, and the first
/// datagram is answered
/// with the stop. The service's ignored signals are read at that datagram,
/// ahead of the stop: the service sends it behind its signal setup and its
/// `READY` line and stays up until the stop. A run that told nothing is
/// waited for with no stop: a start whose ready went unreported ends by
/// itself.
///
/// Without `late`, the run's script is `inside`: the stand-in holds back
/// its answer that standard output has room for a tenth of a second and
/// fills nothing, so the `READY` line goes out that long behind its start.
///
/// With `late`, the run's script is `late`: the stand-in holds that answer
/// back half the service's bound and then fills the pipe, between the
/// service's wait for room and its write of the `READY` line. This call
/// then reads one byte, the filler's first, which frees no room, and reads
/// on only once `late` has passed on the monotonic clock since that byte.
/// The service read its clock for the line ahead of the stand-in's half,
/// so the line's write returns later than that half and `late` behind that
/// read, whatever the host's load makes of either process.
///
/// # Panics
///
/// Panics where a step of the run fails, where the first byte of a late
/// run is no filler's, with what the service left, and where the service
/// is still up at [`LIMIT`], which ends it.
fn served(scene: &Scene, service: &Path, late: Option<Duration>) -> Served {
    let script = if late.is_some() { "late" } else { "inside" };
    let words = scene.words(&scene.key);
    let (mut unit, manager, mut out) = unit(&words, service, &[("KESTRIKE_SCRIPT_READY", script)]);
    if let Some(late) = late {
        let mut first = [0];
        if out.read_exact(&mut first).is_err() || first != *b"\n" {
            let _ = unit.kill();
            let left = unit.wait_with_output().expect("the service is waited for");
            panic!("no filler stood ahead of the line, which began {first:?}: {left:?}");
        }
        let held = Instant::now();
        while held.elapsed() < late {
            thread::sleep(late.saturating_sub(held.elapsed()));
        }
    }
    let rest = thread::spawn(move || {
        let mut text = Vec::new();
        out.read_to_end(&mut text).map(|_| text)
    });
    let (began, mut told, mut datagram) = (Instant::now(), Vec::new(), [0; 64]);
    let mut heard = |manager: &UnixDatagram| {
        let length = manager.recv(&mut datagram).ok()?;
        told.push(String::from_utf8_lossy(&datagram[..length]).into_owned());
        Some(told.len())
    };
    let mut ignored = None;
    let status = loop {
        if heard(&manager) == Some(1) {
            ignored = Some(ignores(unit.id()));
            stopped(unit.id());
        }
        let ended = unit.try_wait().expect("the service is waited for");
        if let Some(status) = ended {
            break status;
        }
        if began.elapsed() > LIMIT {
            let _ = unit.kill();
            panic!("the service was still up {LIMIT:?} behind its line");
        }
    };
    // The service has ended, so the socket's queue holds every datagram it sent.
    let still = manager.set_nonblocking(true);
    still.expect("the notify socket's wait is taken off");
    while heard(&manager).is_some() {}
    let text = rest.join().expect("the reader ends");
    let text = text.expect("the service's standard output is read");
    let lines = String::from_utf8_lossy(&text);
    let lines = lines.lines().filter(|line| !line.is_empty());
    let mut err = String::new();
    let mut stream = unit.stderr.take().expect("the error stream's pipe");
    let read = stream.read_to_string(&mut err);
    read.expect("the service's error stream is read");
    Served {
        status: status.code(),
        lines: lines.map(str::to_owned).collect(),
        err,
        told,
        ignored,
    }
}

/// Ends the process `id` through the shell's `kill`, with SIGKILL.
fn killed(id: u32) {
    let mut kill = Command::new("/bin/sh");
    kill.args(["-c", "kill -KILL \"$1\"", "sh"]);
    let _ = kill.arg(id.to_string()).status();
}

/// Runs `service` over the stand-in under its stop script `stop`, with
/// the scene's words as [`unit`] starts it, and stops it where the service
/// manager is told ready.
/// It then reads the service's error stream to the stand-in's word of the
/// hold, [`HELD`], or to the stream's end, whichever comes first. A second
/// thread ends the service at [`LIMIT`], which ends its stream, so a
/// service that stays with no word ends this read as well, and no wait here
/// ends on a pause. Returns the lines read. The service is ended and waited
/// for here.
///
/// # Panics
///
/// Panics where the service ends, or is still silent at [`LIMIT`], ahead of
/// its first datagram.
fn held(scene: &Scene, service: &Path, stop: &str) -> Vec<String> {
    let scripts = [
        ("KESTRIKE_SCRIPT_READY", "inside"),
        ("KESTRIKE_SCRIPT_STOP", stop),
    ];
    // The pipe of the service's standard output stays open to the hold: its lines are left unread.
    let (mut unit, manager, _out) = unit(&scene.words(&scene.key), service, &scripts);
    let (began, mut datagram) = (Instant::now(), [0; 64]);
    while manager.recv(&mut datagram).is_err() {
        let ended = unit.try_wait().expect("the service is waited for");
        assert_eq!(ended, None, "premise: the service comes up");
        assert!(began.elapsed() < LIMIT, "premise: the service tells ready");
    }
    stopped(unit.id());
    // The second thread waits for this read's end, which the dropped sender tells it, and ends the service where the limit comes first.
    let (read, limit) = mpsc::channel::<()>();
    let id = unit.id();
    let ends = thread::spawn(move || {
        if limit.recv_timeout(LIMIT) == Err(RecvTimeoutError::Timeout) {
            killed(id);
        }
    });
    let stream = unit.stderr.take().expect("the error stream's pipe");
    let mut said = Vec::new();
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        said.push(line);
        if said.last().is_some_and(|line| line == HELD) {
            break;
        }
    }
    drop(read);
    ends.join().expect("the limit's thread ends");
    let _ = unit.kill();
    let _ = unit.wait();
    said
}

/// Runs `service`, the service over the stand-in, with `words` under
/// `scripts` as [`unit`] starts it and, once the service manager is told
/// ready, sends it each line of `lines` on a connection of its own to the
/// state directory's socket, reached through the open directory as the
/// service binds it. A line that opens with `!` is no line of the service:
/// it names one act or more of the stand-in's scripted owner, whose words
/// this call writes into [`Scene::acts`], where the stand-in reads them at
/// the start of the next step, and its reply is the empty line. A line that opens with `?` is
/// the hosted program's `check requests` of the state directory, a process
/// apart that asks the service its `status`: a child of this executable
/// under [`CHECKING`], with [`CHECK`] and the words behind the mark, as an
/// arm. Its reply is the `RESULT` line that process printed, where it
/// printed one and ended at 0, and else everything it printed.
/// A line that opens with `@` is no line of the service either: it names
/// an entry of the state directory, and its reply is what an ask for that
/// entry's lock met while the service is up, through an open of this
/// call's own and without a wait: `held`, or `free`, with the lock given
/// back at once.
/// It then stops the service and
/// waits for its end, which
/// is an exit of its own and no signal's, whatever its status.
/// Returns each line's reply without its line feed, and the service's error
/// stream.
///
/// # Panics
///
/// Panics where the service ends ahead of its first datagram, with its
/// status and its error stream, or is still silent at [`LIMIT`], where it
/// is still up at [`LIMIT`] behind its stop, either of which ends it, where
/// a signal ended it, and where a line got no whole reply.
fn asked(
    scene: &Scene,
    words: &[String],
    service: &Path,
    scripts: &[(&str, &str)],
    lines: &[&str],
) -> (Vec<String>, String) {
    // The pipe of the service's standard output stays open to its end: its two lines are left unread.
    let (mut unit, manager, _out) = unit(words, service, scripts);
    let waited = |unit: &mut Child, began: Instant, step: &str| {
        let ended = unit.try_wait().expect("the service is waited for");
        if ended.is_none() && began.elapsed() > LIMIT {
            let _ = unit.kill();
            panic!("the service was still up {LIMIT:?} behind {step}");
        }
        ended
    };
    let (began, mut datagram) = (Instant::now(), [0; 64]);
    while manager.recv(&mut datagram).is_err() {
        if let Some(status) = waited(&mut unit, began, "its start, with no datagram") {
            let left = unit.wait_with_output().expect("the service's streams");
            let said = String::from_utf8_lossy(&left.stderr);
            panic!("the service ended ahead of its first datagram, at {status:?}: {said}");
        }
    }
    let state = fs::File::open(&scene.state).expect("the state directory");
    let socket = format!("/proc/self/fd/{}/requests", state.as_raw_fd());
    let reply = |line: &&str| {
        if let Some(act) = line.strip_prefix('!') {
            return fs::write(scene.acts(), act).map(|()| "\n".to_owned());
        }
        if let Some(entry) = line.strip_prefix('@') {
            let lock = fs::File::open(scene.state.join(entry))?;
            return Ok(match lock.try_lock() {
                Ok(()) => "free\n".to_owned(),
                Err(TryLockError::WouldBlock) => "held\n".to_owned(),
                Err(TryLockError::Error(error)) => return Err(error),
            });
        }
        if let Some(arm) = line.strip_prefix('?') {
            let state = scene.state.to_str().expect("the path is text");
            let words = ["--state", state].into_iter().chain(CHECK.split(' '));
            let words: Vec<&str> = words.chain(arm.split_whitespace()).collect();
            let mut check = Command::new(env::current_exe()?);
            check.args(["--exact", CHECKER, "--test-threads=1", "--nocapture"]);
            let run = check.env(CHECKING, words.join("\n")).output()?;
            let printed = String::from_utf8_lossy(&run.stdout);
            // The harness prints the case's name ahead of its body, on the line the check prints.
            let result = printed.find("RESULT ").map(|at| &printed[at..]);
            let result = result.and_then(|result| result.lines().next());
            return Ok(match result.filter(|_| run.status.success()) {
                Some(result) => format!("{result}\n"),
                None => format!("{printed}{}\n", String::from_utf8_lossy(&run.stderr)),
            });
        }
        let mut asker = UnixStream::connect(&socket)?;
        asker.set_read_timeout(Some(LIMIT))?;
        asker.write_all(format!("{line}\n").as_bytes())?;
        let mut reply = String::new();
        asker.read_to_string(&mut reply).map(|_| reply)
    };
    let replies: Vec<io::Result<String>> = lines.iter().map(reply).collect();
    stopped(unit.id());
    let began = Instant::now();
    let status = loop {
        if let Some(status) = waited(&mut unit, began, "its stop") {
            break status;
        }
        thread::sleep(TURN);
    };
    let mut err = String::new();
    let mut stream = unit.stderr.take().expect("the error stream's pipe");
    let read = stream.read_to_string(&mut err);
    read.expect("the service's error stream is read");
    let exited = status.code().is_some();
    assert!(
        exited,
        "a signal ended the service: {status:?}, which said {err:?}"
    );
    let whole = |(reply, line): (io::Result<String>, &&str)| match reply {
        Ok(reply) if reply.ends_with('\n') => reply[..reply.len() - 1].to_owned(),
        reply => panic!("`{line}` got no whole reply: {reply:?}, and the service said {err:?}"),
    };
    (replies.into_iter().zip(lines).map(whole).collect(), err)
}

/// A whole command line of `serve`, with a scene's three paths for `STATE`,
/// `MAPPINGS` and `KEY`: the `header` target's first program's values, but
/// for the slots. The program asks 32 fetch boxes for each slot of each
/// peer, and the 424 receive buffers that the reserve leaves hold the 192
/// boxes of 6 slots for one peer and the 384 for two.
const WORDS: &str = "serve --state STATE --mappings MAPPINGS --peer 10.0.2.7:9000 --shard 1 --principal 7 --endpoint 1 --key-file KEY --slots 6 --idle-sleep-us 0 --pool read-response:1x16384 --pool packet-receive:1024x16384 --pool packet-header:508x4096 --page 2M --node 0 --reserve 600 --descriptors 256 --batch 8 --port 9000 --hugepage-dir /dev/hugepages --engine-bytes 67108864 --recovery-ms 30000 --teardown-ms 60000 --no-iommu refused";

/// A directory of a case's own, which the case removes once its checks
/// passed, with what a start's words name: a state directory, a key file of
/// principal 7 closed to its group and to others, and no mappings file.
struct Scene {
    own: PathBuf,
    state: PathBuf,
    key: PathBuf,
}

impl Scene {
    fn made() -> Self {
        let own = shipped::own_dir("c_client");
        let (state, key) = (own.join("state"), own.join("key"));
        fs::create_dir(&state).expect("the state directory is made");
        keyed(&key, &format!("7={}\n", "5a".repeat(32)), 0o600);
        Self { own, state, key }
    }

    /// [`WORDS`] with `key` as the key file.
    fn words(&self, key: &Path) -> Vec<String> {
        let path = |path: &Path| path.to_str().expect("the path is text").to_owned();
        let named = |word: &str| match word {
            "STATE" => path(&self.state),
            "MAPPINGS" => path(&self.own.join("bind/mappings")),
            "KEY" => path(key),
            word => word.to_owned(),
        };
        WORDS.split(' ').map(named).collect()
    }

    /// The acts' file of the stand-in's scripted owner, which a run names
    /// to the stand-in as the word of `KESTRIKE_SCRIPT_OWNER`.
    fn acts(&self) -> PathBuf {
        self.own.join("acts")
    }

    /// Leaves an `end` record of bytes of the case's own in the state
    /// directory, for a step that is to change nothing there.
    fn seeded(&self) {
        fs::write(self.state.join("end"), SEED).expect("a record stands");
    }

    /// Holds the state directory to the entries `names` and to the seeded
    /// record's bytes, behind the step `step`.
    fn kept(&self, names: &[&str], step: &str) {
        assert_eq!(entries(&self.state), names, "{step}");
        let end = fs::read_to_string(self.state.join("end"));
        assert_eq!(end.ok().as_deref(), Some(SEED), "{step}");
    }
}

/// The bytes of a case's own `end` record.
const SEED: &str = "a record of the case\n";

/// Two starts' identities in the form the kernel gives one: 36 signs, a
/// hyphen behind the eighth, the twelfth, the sixteenth and the twentieth
/// digit, and lower hexadecimal digits beside them.
const RUNS: [&str; 2] = [
    "0f8fad5b-d9cb-469f-a165-70867728950a",
    "7c9e6679-7425-40de-944b-e07fc1f90ae7",
];

/// An `end` record of the C program's format, `c1`, whose stop held no
/// stage, pair for pair as the head of `native/c_client.c` spells one.
const FREED: &str = "format=c1\nword=serve\nrun=0f8fad5b-d9cb-469f-a165-70867728950a\nready=true\nfailed=none\nheld=none\nfirst=2048kB:10\nsecond=2048kB:1\nthird=2048kB:10\nbacking=9\nshortfall=0\nok=true\n";

/// An `end` record of the hosted program's format, `1`, whose release held
/// at the port's stop: the pairs of the `END` line to which that program's
/// own target `client_cli` holds its `stop` over such a record, one a line.
const HOSTED_HELD: &str = "format=1\nword=serve\nrun=0f8fad5b-d9cb-469f-a165-70867728950a\nready=true\nfailed=none\nheld=PortStop\npage=2048kB\nbacking=1\nfirst=2048kB:10,1048576kB:0\narena=2048kB:9,1048576kB:0\nenvironment=2048kB:9,1048576kB:0\nshare=2048kB:0,1048576kB:0\nsecond=2048kB:6,1048576kB:0\nview=unasked\nthird=2048kB:10,1048576kB:0\nstayed=2048kB:0,1048576kB:0\nok=false\n";

/// The sixteen stages of the hosted program's start, in its order: that
/// program's `end` record holds the time of each as a pair `us.<stage>`
/// ahead of its verdict.
const STAGES: &str = "Arena Environment Registration CallerAttach PortAttach Map Verify CallerCheck View HeaderPool PayloadPool ReceivePool PortStart Stations Wire Burst";

/// The line of a start that is refused over an `end` record that names a
/// held stage, behind the program's name.
const UNRESOLVED: &str = "the state directory's end record names a held stage: that stop is unresolved, so this start removes nothing; start no client here and leave the records, and a start begins here only once the owner of the escalation has removed that record";

/// The line of a start that is refused over an `end` entry that does not
/// read as a whole record with one `held` pair, behind the program's name.
const UNREAD: &str = "the state directory's end record does not read as a whole record with one held pair, so it may name a held stage, and this start removes nothing; start no client here and leave the records, and a start begins here only once that record reads held=none or is gone";

fn keyed(path: &Path, text: &str, mode: u32) {
    fs::write(path, text).expect("the key file is written");
    let mode = fs::Permissions::from_mode(mode);
    fs::set_permissions(path, mode).expect("the key file's mode is set");
}

/// The reason of THE RULE OF OWNER for a path that reads a file system
/// outside its list, as a directory of the kernel's `sysfs` does, which
/// root owns and nobody else can write.
const OTHER: &str = "its path reads a file system that shows no owner of the kernel's own";

/// `line` with `value` in the place of the value of its word `word`.
fn valued(line: &[String], word: &str, value: &str) -> Vec<String> {
    let mut line = line.to_vec();
    let at = line.iter().position(|held| held == word);
    line[at.expect("the line holds the word") + 1] = value.to_owned();
    line
}

/// The fact of a get that returned the bytes of the object
/// `number`.`generation`, whose body holds `body` bytes: the object's name,
/// `Complete` and the SHA-256 over the metadata's length, 48, as four
/// big-endian bytes and then the object's bytes, which are the content
/// generator's behind the 32 of its key. The bytes are the cache crate's
/// generator's and the digest is `sha256sum`'s over a file in `own`, so
/// neither is the C program's.
fn complete(own: &Path, number: u8, generation: u32, body: usize) -> String {
    let mut read = vec![0, 0, 0, 48];
    read.extend(kestrike::soak::content(number, generation, 32 + 48 + body).split_off(32));
    let file = own.join("read");
    fs::write(&file, read).expect("the bytes are written");
    let digest = shipped::output(Command::new("sha256sum").arg(&file));
    format!("{number}.{generation}:Complete:{}", &digest[..64])
}

/// The fill set's four gets of seed 7, each complete, as [`complete`]
/// forms them from the fill set's body lengths.
fn filled(own: &Path) -> String {
    let bodies = [8_192, 15_743, 200_000, 241_011];
    let read = |(number, body): (u8, usize)| complete(own, number, 7, body);
    (1..).zip(bodies).map(read).collect::<Vec<_>>().join(",")
}

/// The owner boot nonce the stand-in's scripted owner gives the session of
/// `endpoint` at its boot `boot`, as 32 hexadecimal digits: a zero byte, a
/// byte below 16, two above 127, ten zero bytes, the endpoint and the boot.
fn nonce(endpoint: u8, boot: u8) -> String {
    format!("000180ff{}{endpoint:02x}{boot:02x}", "00".repeat(10))
}

/// A row of the fact `peers` for a peer of the scripted owner whose client
/// holds a session: `activations` activating READYs, admitted under slot 0
/// with no fault, an active session of shard 1 at the tenure
/// `generation`.`epoch` under the nonce of `boot`, and the host identifier
/// the stand-in gives `endpoint`.
fn serving(endpoint: u8, activations: u64, boot: u8, generation: u64, epoch: u32) -> String {
    let (nonce, host) = (nonce(endpoint, boot), u32::from(endpoint) + 1);
    format!("{activations}:{generation}:0:2:1:0:3:2:1:{epoch}:{nonce}:{host:032x}")
}

/// A row of the fact `peers` for a peer of the scripted owner whose client
/// holds no session behind `activations` activating READYs: admitted under
/// slot 0 with no fault, under the session state `state` of the header, 4
/// for the owner a takeover left and 3 for a session that was spent, and
/// each member of the absent session zero.
fn sessionless(activations: u64, state: u32) -> String {
    let zero = "0".repeat(32);
    format!("{activations}:0:0:2:1:0:{state}:1:0:0:{zero}:{zero}")
}

/// The row of the fact `peers` for the scripted owner's second peer ahead
/// of any takeover: no activation, not admitted, idle, and no session.
fn idle() -> String {
    let zero = "0".repeat(32);
    format!("0:0:0:1:1:0:1:1:0:0:{zero}:{zero}")
}

/// Runs a `serve` of two peers, each under its own identifier, over the
/// stand-in's scripted owner, sends it the lines of `script` in their order
/// as [`asked`] does, and holds each line's reply to the text beside it. An
/// act's reply is the empty line. The time the threaded step states is the
/// host's own and is cut from its reply.
fn replied(scene: &Scene, script: &[(String, String)]) {
    let service = scripted(&scene.own);
    let second = ["--peer", "10.0.2.8:9000", "--endpoint", "2"].map(str::to_owned);
    let words = [&scene.words(&scene.key)[..], &second[..]].concat();
    let acts = scene.acts();
    let owner = [(
        "KESTRIKE_SCRIPT_OWNER",
        acts.to_str().expect("the path is text"),
    )];
    let lines: Vec<&str> = script.iter().map(|(line, _)| line.as_str()).collect();
    let (replies, err) = asked(scene, &words, &service, &owner, &lines);
    assert_eq!(err, "", "the error stream");
    assert_eq!(replies.len(), script.len());
    for (reply, (line, expected)) in replies.iter().zip(script) {
        let timed = line.starts_with("concurrent-gets");
        let digits = |digit: char| timed && digit.is_ascii_digit();
        assert_eq!(
            reply.trim_end_matches(digits),
            expected,
            "the reply of `{line}`"
        );
    }
}

/// The values the programs state again in C, one a line: a Rust source
/// below the cache crate's `src`, a line of it, the C source below this
/// crate's `native`, and the line of it that follows the Rust line, with
/// ` :: ` between the four. The pairing is the table's own: a case reads
/// text and evaluates no expression of either language. The rows hold each
/// constant's declaration and, for a member of the record, its use. The
/// row of the slot's list pairs two lines that list the clients' indexes
/// from 0, one for each owner. Both programs take an `--endpoint` for each
/// `--peer`: the Rust program counts its clients by its `--endpoint`
/// words, and its configuration refuses another count of `--peer` words;
/// the C programs count theirs by their `--peer` words and refuse another
/// count of `--endpoint` words with the usage line.
const STATED: &str = "\
net/geometry.rs :: pub(crate) const GET_WINDOW: u32 = 32; :: c_words.h :: #define WINDOW 32
net/geometry.rs :: pub(crate) const GET_WINDOW: u32 = 32; :: c_words.h :: client->window = WINDOW;
net/geometry.rs :: pub(crate) const GET_WINDOW: u32 = 32; :: c_words.h :: client->fetch_window = WINDOW;
native/hosted.rs :: pub(crate) const UPLOAD_RETRY_US: u64 = FetchConfig::DEFAULT_RETRY_US; :: c_words.h :: #define UPLOAD_RETRY_US KESTRIKE_FETCH_RETRY_US_DEFAULT
native/hosted.rs :: pub(crate) const UPLOAD_ATTEMPTS: u32 = 20; :: c_words.h :: #define UPLOAD_ATTEMPTS 20
native/hosted.rs :: const BOOTSTRAP_RETRY_US: u64 = 5_000; :: c_words.h :: #define BOOTSTRAP_RETRY_US 5000
net/session.rs :: pub const CONFIRM_REPEATS: u32 = 2; :: c_words.h :: #define CONFIRM_REPEATS 2
native/hosted.rs :: const BOOTSTRAP_ATTEMPTS: u32 = CONFIRM_REPEATS + 2; :: c_words.h :: #define BOOTSTRAP_ATTEMPTS (CONFIRM_REPEATS + 2)
native/hosted.rs :: const BACKOFF_CEILING_US: u64 = 4 * (BOOTSTRAP_ATTEMPTS as u64 + 1) * BOOTSTRAP_RETRY_US; :: c_words.h :: #define BACKOFF_CEILING_US (4 * (BOOTSTRAP_ATTEMPTS + 1) * BOOTSTRAP_RETRY_US)
native/hosted.rs :: pub(crate) const SILENCE_FLOOR_US: u64 = 150_000; :: c_words.h :: #define SILENCE_FLOOR_US 150000
net/driver/mod.rs :: pub(crate) const INVALIDATED_INBOX: u32 = 64; :: c_words.h :: #define INVALIDATED_INBOX 64
host/keys.rs :: pub const EPOCH: u32 = 1; :: c_words.h :: #define EPOCH 1
host/config.rs :: pub const FILE_BYTES: u64 = 64 << 10; :: c_words.h :: #define FILE_BYTES (64 << 10)
bind/local_fs.rs :: pub(crate) const LOCAL: [Magic; 7] = [ :: c_words.h :: static const long LOCAL[7] = {
bind/local_fs.rs :: libc::TMPFS_MAGIC, :: c_words.h :: TMPFS_MAGIC,
bind/local_fs.rs :: libc::EXT4_SUPER_MAGIC, :: c_words.h :: EXT4_SUPER_MAGIC,
bind/local_fs.rs :: libc::XFS_SUPER_MAGIC, :: c_words.h :: XFS_SUPER_MAGIC,
bind/local_fs.rs :: libc::BTRFS_SUPER_MAGIC, :: c_words.h :: BTRFS_SUPER_MAGIC,
bind/local_fs.rs :: libc::F2FS_SUPER_MAGIC, :: c_words.h :: F2FS_SUPER_MAGIC,
bind/local_fs.rs :: libc::BCACHEFS_SUPER_MAGIC, :: c_words.h :: BCACHEFS_SUPER_MAGIC,
bind/local_fs.rs :: libc::OVERLAYFS_SUPER_MAGIC, :: c_words.h :: OVERLAYFS_SUPER_MAGIC,
native/hosted/words.rs :: pub(crate) const ENTRIES: u32 = 8; :: c_words.h :: #define ENTRIES 8
native/hosted/words.rs :: pub(crate) const METADATA: u32 = 48; :: c_words.h :: #define METADATA 48
native/hosted/words.rs :: pub(crate) const BODY_CAP: u32 = 1 << 18; :: c_words.h :: #define BODY_CAP (1 << 18)
native/hosted.rs :: retry_us: FetchConfig::DEFAULT_RETRY_US, :: c_words.h :: client->fetch_retry_us = KESTRIKE_FETCH_RETRY_US_DEFAULT;
native/hosted.rs :: attempts: FetchConfig::DEFAULT_ATTEMPTS, :: c_words.h :: client->fetch_attempts = KESTRIKE_FETCH_ATTEMPTS_DEFAULT;
native/hosted.rs :: boxes: self.slots.saturating_mul(GET_WINDOW), :: c_words.h :: client->fetch_boxes = (uint32_t)read[SLOTS] * WINDOW;
native/hosted.rs :: retry_us: UPLOAD_RETRY_US, :: c_words.h :: client->upload_retry_us = UPLOAD_RETRY_US;
native/hosted.rs :: attempts: UPLOAD_ATTEMPTS, :: c_words.h :: client->upload_attempts = UPLOAD_ATTEMPTS;
native/hosted.rs :: bootstrap_retry_us: BOOTSTRAP_RETRY_US, :: c_words.h :: client->bootstrap_retry_us = BOOTSTRAP_RETRY_US;
native/hosted.rs :: bootstrap_attempts: BOOTSTRAP_ATTEMPTS, :: c_words.h :: client->bootstrap_attempts = BOOTSTRAP_ATTEMPTS;
native/hosted.rs :: batch: batch.min(self.reserve).min(INVALIDATED_INBOX), :: c_words.h :: client->batch = INVALIDATED_INBOX;
native/hosted.rs :: key_epoch: credential.epoch, :: c_words.h :: config->key_epoch = EPOCH;
native/hosted.rs :: endpoints: (0..).take(self.endpoints.len()).collect(), :: c_words.h :: start->endpoints[peer] = peer;
native/hosted.rs :: key_function: KeyFunction::KeyNumber, :: c_words.h :: config->key_function = KESTRIKE_KEY_FUNCTION_KEY_NUMBER;
native/hosted.rs :: supervisor: Supervision::Parking, :: c_words.h :: config->supervisor = KESTRIKE_SUPERVISOR_PARKING;
native/hosted.rs :: entries: words::ENTRIES.max(self.slots), :: c_words.h :: config->entries = read[SLOTS] > ENTRIES ? (uint32_t)read[SLOTS] : ENTRIES;
native/hosted.rs :: metadata_cap: words::METADATA, :: c_words.h :: config->metadata_cap = METADATA;
native/hosted.rs :: body_cap: words::BODY_CAP, :: c_words.h :: config->body_cap = BODY_CAP;
native/hosted.rs :: backoff_ceiling_us: BACKOFF_CEILING_US, :: c_words.h :: config->backoff_ceiling_us = BACKOFF_CEILING_US;
native/hosted.rs :: silence_floor_us: SILENCE_FLOOR_US, :: c_words.h :: config->silence_floor_us = SILENCE_FLOOR_US;
native/hosted/words.rs :: const FILL: [u32; 4] = [8_192, 15_743, 200_000, 241_011]; :: c_client.c :: static const uint32_t FILL[4] = { 8192, 15743, 200000, 241011 };
native/hosted/words.rs :: const PUT: u32 = 30_000; :: c_client.c :: #define PUT 30000
native/hosted/words.rs :: const PUT_FIRST: u8 = 100; :: c_client.c :: #define PUT_FIRST 100
native/hosted/words.rs :: const PUT_LAST: u8 = ABSENT - 1; :: c_client.c :: #define PUT_LAST (ABSENT - 1)
native/hosted/words.rs :: const ABSENT: u8 = 255; :: c_client.c :: #define ABSENT 255
native/hosted/words.rs :: const TTL_MS: u32 = 3_600_000; :: c_client.c :: #define TTL_MS 3600000
native/hosted/words.rs :: const VERSION: u64 = 1; :: c_client.c :: #define VERSION 1
native/hosted/words.rs :: const AGAIN: Duration = Duration::from_millis(1); :: c_client.c :: #define AGAIN_US 1000
native/hosted/words.rs :: const REST: Duration = Duration::from_millis(5); :: c_client.c :: #define REST_US 5000
native/hosted/words.rs :: pub(crate) const SOCKET: &str = \"requests\"; :: c_client.c :: #define SOCKET \"requests\"
native/containment.rs :: pub const FRAME: usize = 4096; :: c_client.c :: #define FRAME 4096
native/hosted.rs :: const TOLD: Duration = Duration::from_secs(2); :: c_client.c :: #define TOLD_MS 2000
native/hosted.rs :: const TURN: Duration = Duration::from_millis(50); :: c_client.c :: #define TURN_MS 50
native/hosted.rs :: const RECORD_BYTES: u64 = 1 << 16; :: c_client.c :: #define HOSTED_RECORD (1 << 16)
native/hosted.rs :: const FORMAT: &str = \"1\"; :: c_client.c :: #define HOSTED_FORMAT \"1\"
soak/mod.rs :: let mut state = (u64::from(n) << 32 | u64::from(generation)) ^ 0x9E37_79B9_7F4A_7C15; :: c_client.c :: uint64_t stream = ((uint64_t)object.number << 32 | object.generation) ^ UINT64_C(0x9E3779B97F4A7C15);
soak/mod.rs :: state ^= state << 13; :: c_client.c :: *state ^= *state << 13;
soak/mod.rs :: state ^= state >> 7; :: c_client.c :: *state ^= *state >> 7;
soak/mod.rs :: state ^= state << 17; :: c_client.c :: *state ^= *state << 17;
";

/// A program of the backing's case: it prints the pages that `backing_pages`
/// of the words' header gives for a start's words, the figure `serve` takes.
const PROBE: &str = "#define _GNU_SOURCE
#include \"c_words.h\"
int main(int argc, char **argv)
{
\tstatic struct start start;

\tif (!start_read(argc - 1, argv + 1, &start))
\t\treturn 2;
\tprintf(\"%llu\\n\", (unsigned long long)backing_pages(&start));
\treturn 0;
}
";

/// `c_words.h` uses `fopen` to read `/proc/sys/kernel/overflowuid`.
const OVERFLOW: &str = "#define _GNU_SOURCE
#include <stdio.h>
static const char *source;
#define fopen(path, mode) fopen(source, mode)
#include \"c_words.h\"
int main(int argc, char **argv)
{
\tconst char *why;

\tif (argc != 3)
\t\treturn 2;
\tsource = argv[1];
\tputs(private_open(argv[2], S_IFREG, 077, &why) < 0 ? why : \"opened\");
\treturn 0;
}
";

fn probed(own: &Path, text: &str) -> PathBuf {
    let (source, probe) = (own.join("probe.c"), own.join("probe"));
    fs::write(&source, text).expect("the probe's source is written");
    let dirs = ["include", "native"].map(|name| shipped::crate_dir().join(name));
    let mut compile = Command::new("cc");
    compile.args(["-std=c11", "-O2", "-I"]).arg(&dirs[0]);
    compile.arg("-I").arg(&dirs[1]).arg(&source).arg("-o");
    shipped::output(compile.arg(&probe));
    probe
}

/// The cases stand in a module of their own, so the test inventory names
/// them as cases the target must hold.
mod program {
    use std::fs;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::Instant;

    use kestrike::storage::{BufferConfig, HugepageSize, NodeMask, PoolKind, PoolSpec};

    use super::{
        FREED, HELD, HOLDS, HOSTED_HELD, LIMIT, NOTICED, OTHER, OVERFLOW, PAST, PROBE, RUNS, SEED,
        STAGES, STATED, Scene, Served, TURN, UNREAD, UNRESOLVED, WRITE_SIGNALS, asked, bound,
        checked, client, complete, entries, filled, held, idle, keyed, nonce, probed, ran,
        ran_under, reload, replied, scripted, served, serving, sessionless, shipped, stalled,
        stalled_beside, symlink, valued,
    };

    /// Both programs compile under [`BUILD`] against the one header and
    /// stand beside the shipped library. The service needs that library, by
    /// its bare file name, and the reload host needs none; each binds every
    /// symbol at its load; the loader keeps the library mapped behind its
    /// last handle, which the reload host's
    /// close rests on. The service loads: started with no word, it reaches
    /// its own refusal, which a process whose library the loader did not
    /// find never does.
    #[test]
    fn the_programs_build_from_the_one_header_and_stand_beside_the_library_they_load() {
        let dynamic = |file: &Path| {
            let mut read = Command::new("readelf");
            shipped::output(read.arg("-d").arg(file).env("LC_ALL", "C"))
        };
        for (program, needed) in [(client(), 1), (reload(), 0)] {
            let dynamic = dynamic(program);
            let entry = |tag: &str, value: &str| {
                let named = |line: &&str| line.contains(tag) && line.contains(value);
                dynamic.lines().filter(named).count()
            };
            assert_eq!(entry("PATH)", "[$ORIGIN]"), 1, "the run path of: {dynamic}");
            let needs = entry("(NEEDED)", "[libkestrike_c.so]");
            assert_eq!(needs, needed, "the library in: {dynamic}");
            assert_eq!(entry("(FLAGS)", "BIND_NOW"), 1, "the binding of: {dynamic}");
        }
        let library = dynamic(shipped::library());
        let kept = |line: &str| line.contains("(FLAGS_1)") && line.contains("NODELETE");
        assert!(library.lines().any(kept), "the flags of: {library}");
        assert_eq!(ran(client(), &[]).0, Some(2));
    }

    /// A line either program refuses ends it at status 2 with its usage
    /// line on the error stream, nothing on standard output and the state
    /// directory as it stood, with no start attempted. Each line of `serve`
    /// is the whole line, which reaches the start and ends at 1, with one
    /// defect: no word, a first word that names no step, alone and ahead of
    /// the line's words, a word outside the table, left out, with no value
    /// or given twice, words behind `--`, a seventh pool, and one value that
    /// its word refuses: a port above a port's range, a page of no size, a
    /// state directory, mappings or a key file that is no absolute path,
    /// mappings of another last name, a peer with no port, a pool with no
    /// count, a number with a letter, a node above its range and an IOMMU
    /// word of neither value. A `stop` is refused with no `--`, no words
    /// behind it or such a path, and its words, which would make an entry
    /// of the state directory, do not run.
    #[test]
    fn a_refused_line_ends_at_status_2_with_the_usage_line_and_no_effect() {
        let scene = Scene::made();
        let whole = scene.words(&scene.key);
        let with = |more: &str| {
            let more = more.split(' ').map(str::to_owned);
            whole.iter().cloned().chain(more).collect::<Vec<_>>()
        };
        let shard = whole.iter().position(|word| word == "--shard");
        let shard = shard.expect("its shard");
        let without = [&whole[..shard], &whole[shard + 2..]].concat();
        let unvalued = [&without[..], &["--shard".to_owned()]].concat();
        let unnamed = [&["nonsense".to_owned()], &whole[1..]].concat();
        let state = scene.state.to_str().expect("the path is text");
        let changed = "--port 65536 --page 4K --state state --mappings bind/mappings --mappings /bind/other --key-file key --peer 10.0.2.7 --pool read-response:16384 --slots 6a --node 1024 --no-iommu maybe --port +9000 --slots 064 --pool read-response:+1x16384 --pool read-response:1x016384 --peer 10.0.2.7:09000 --recovery-ms 0 --recovery-ms 999 --recovery-ms 86400001 --teardown-ms 0 --teardown-ms 999 --teardown-ms 86400001";
        let changed = changed.split(' ').collect::<Vec<_>>();
        let changed = changed.chunks(2).map(|at| valued(&whole, at[0], at[1]));
        let lines = [
            vec![],
            vec!["nonsense".to_owned()],
            unnamed,
            with("--verbose 1"),
            without,
            unvalued,
            with("--shard 2"),
            with("-- true"),
            with("--pool read-response:1x16384 ".repeat(4).trim_end()),
        ];
        let lines = lines.into_iter().chain(changed).collect::<Vec<_>>();
        let made = format!("{state}/made");
        let stops = [
            vec!["stop", "--state", state],
            vec!["stop", "--state", state, "--"],
            vec!["stop", "--state", "state", "--", "touch", &made],
        ];
        let stops = stops.map(|line| line.into_iter().map(str::to_owned).collect::<Vec<_>>());
        scene.seeded();
        let refused = |program: &Path, name: &str, line: &Vec<String>| {
            let (status, out, err) = ran(program, line);
            let usage = format!("usage: {name} serve --state <dir> --mappings ");
            assert!(err.starts_with(&usage), "{name} {line:?}: {err}");
            assert_eq!((status, out.as_str()), (Some(2), ""), "{name} {line:?}");
            scene.kept(&["end"], &format!("{name} {line:?}"));
        };
        for line in lines.iter().chain(&stops) {
            refused(client(), "c_client", line);
            refused(reload(), "c_reload", line);
        }
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// A whole command line whose mappings file does not stand reaches the
    /// library's start, which answers with the header's number for the
    /// mappings, 109, ahead of any native step. The service says that
    /// number on the error stream, ends at 1 and leaves its lock's entry
    /// and no record and no socket: an earlier start's two records, its
    /// `end` record a whole one that names no held stage, and its
    /// socket are gone behind it, where an entry `requests` that is no
    /// socket refuses the start and stays with them. The reload host reads
    /// the number through both its loads and asks no stop. The line with one
    /// word's value changed reads the header's number for the member that
    /// value fails, the budget's being the last check a start makes of its
    /// record, and the whole line's record passes every check. Of the nine
    /// rows that fail, eight fail the member their word states, a count of
    /// zero slots among them, which no client's caps take; the ninth, 14
    /// slots, passes the slots' own member and fails the client's fetch
    /// boxes, which the program derives from the slots: 448 boxes are more
    /// than the 424 receive buffers the reserve leaves. A tenth row holds
    /// the other side of that bound: the 416 boxes of 13 slots fit the 424,
    /// so that record passes every check as well and reads the mappings'
    /// number. Where another process holds the hosted program's lock, as a
    /// service of that program does, or a service of this program is up by
    /// its own, the start is
    /// refused with every entry as it stood, and so it is with a lock's
    /// entry that is open to others or has a second name, with a state
    /// directory its group can write, and with one on a file system outside
    /// the rule of owner's list, where nothing is made. The line over the
    /// hosted program's lock names its entry and no holder: the case holds
    /// that lock itself, and no service of either program is up.
    #[test]
    fn a_whole_line_reaches_the_start_which_answers_for_mappings_that_do_not_stand() {
        let scene = Scene::made();
        let words = scene.words(&scene.key);
        let ended = |text: &str| (Some(1), String::new(), format!("c_client: {text}\n"));
        let held = |name: &str| {
            let lock = fs::File::open(scene.state.join(name)).expect("the lock's entry");
            lock.lock().expect("the lock is taken");
            lock
        };
        keyed(&scene.state.join("bind.lock"), "", 0o600);
        scene.seeded();
        let hosted = held("bind.lock");
        let up = ended(
            "the lock of the state directory's entry bind.lock is held by another process, or the entry could not be opened",
        );
        assert_eq!(ran(client(), &words), up);
        scene.kept(
            &["bind.lock", "end"],
            "another process holds the hosted program's lock",
        );
        // If a child inherits the open file description, `hosted.unlock()` releases the shared lock
        // even while the child holds its descriptor.
        hosted.unlock().expect("the lock is given back");
        drop(hosted);
        let all = ["bind.lock", "c_client.lock", "end", "ready", "requests"];
        fs::write(scene.state.join("ready"), "a record\n").expect("a record stands");
        fs::write(scene.state.join("requests"), "").expect("a file stands");
        let file = ended("the state directory's entry requests is no socket");
        assert_eq!(ran(client(), &words), file);
        scene.kept(&all, "an entry requests that is no socket");
        fs::remove_file(scene.state.join("requests")).expect("the file is removed");
        let state = fs::File::open(&scene.state).expect("the state directory");
        let stale = format!("/proc/self/fd/{}/requests", state.as_raw_fd());
        drop(UnixListener::bind(stale).expect("a socket stands"));
        fs::write(scene.state.join("end"), FREED).expect("a whole record stands");
        assert_eq!(ran(client(), &words), ended("the start returned 109"));
        assert_eq!(entries(&scene.state), all[..2]);
        let line = "RELOAD first=109 reload=ok second=109 stop=none held=none\n";
        let reloaded = (Some(1), line.to_owned(), String::new());
        assert_eq!(ran(reload(), &words), reloaded);
        let kernel = "/sys/kernel/mm/hugepages";
        let stood = entries(Path::new(kernel));
        let other = ended(&format!("--state: {OTHER}"));
        assert_eq!(ran(client(), &valued(&words, "--state", kernel)), other);
        assert_eq!(entries(Path::new(kernel)), stood);
        let members = [
            ("--pool", "read-response:0x16384", 102),
            ("--port", "65535", 105),
            ("--hugepage-dir", "dev/hugepages", 107),
            ("--batch", "0", 112),
            ("--reserve", "1024", 113),
            ("--slots", "0", 114),
            ("--slots", "13", 109),
            ("--slots", "14", 126),
            ("--engine-bytes", "0", 123),
            ("--shard", "0", 124),
        ];
        for (word, value, number) in members {
            let run = ran(client(), &valued(&words, word, value));
            let returned = format!("the start returned {number}");
            assert_eq!(run, ended(&returned), "{word}");
        }
        for (word, value) in [
            ("--recovery-ms", "1000"),
            ("--recovery-ms", "86400000"),
            ("--teardown-ms", "1000"),
            ("--teardown-ms", "86400000"),
        ] {
            let run = ran(client(), &valued(&words, word, value));
            assert_eq!(run, ended("the start returned 109"), "{word} {value}");
        }
        scene.seeded();
        let own = held("c_client.lock");
        let closed = ended("the state directory's lock is held, or is no closed file");
        assert_eq!(ran(client(), &words), closed);
        scene.kept(&all[..3], "this program's service is up");
        drop(own);
        let entry = scene.state.join("c_client.lock");
        keyed(&entry, "", 0o644);
        assert_eq!(ran(client(), &words), closed);
        scene.kept(&all[..3], "a lock's entry that is open to others");
        keyed(&entry, "", 0o600);
        fs::hard_link(&entry, scene.own.join("a second name")).expect("the entry's second name");
        assert_eq!(ran(client(), &words), closed);
        fs::set_permissions(&scene.state, fs::Permissions::from_mode(0o770)).expect("its mode");
        let wide = ended("--state: a mode of its path is open to another user");
        assert_eq!(ran(client(), &words), wide);
        scene.kept(&all[..3], "a state directory its group can write");
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// A start reads an earlier start's `end` record ahead of its first
    /// removal, behind its lock and its look at the entry `requests`, and
    /// goes on only over a whole record with one `held` pair that reads
    /// `none`, of this program's format or of the hosted program's: that
    /// record, the `ready` record and the socket are then gone behind a
    /// start that reached the library, which answers 109 for the mappings
    /// that do not stand. The hosted program's record holds its sixteen
    /// stage times and so more bytes than a record of this program's, and
    /// a record of 65,536 bytes is the longest that program writes. A
    /// record that names a held stage, in either format, refuses the start
    /// at status 1 with the line of the unresolved stop; so does a value
    /// that only opens with `none`, and a stage beside a pair whose key
    /// ends in `held`. An entry that does not read as a whole record with
    /// one `held` pair refuses it with the line of the unread record: a
    /// record with no such pair, one cut ahead of that pair's line feed or
    /// ahead of the pair, an empty one, one that names `none` and then a
    /// stage, one of a byte more than the hosted program's bound, one inside
    /// that bound whose second `held` pair stands behind byte 512, the bound
    /// of a record of this program's, one its
    /// group can write, a directory, and a link to a whole record. So does a
    /// record whose first line names neither format, though its one `held`
    /// pair reads `none`: one of another format, one with no format line,
    /// and one whose format line stands second. Each
    /// refused start leaves the entry, the `ready` record and the socket
    /// as they stood, the record byte for byte. Each refusal is read a
    /// second time from the service over the stand-in under its script
    /// `told`, by which its start writes a line on the error stream where
    /// it is entered: the refused start
    /// ends with its own line alone, and the control, a start over a record
    /// it goes on over, leaves the stand-in's line.
    ///
    /// The case rejects the removal with no read, under which the start
    /// goes on over each held record and the record is gone. It rejects as
    /// well a reader held to this program's own bound of a record, which
    /// refuses the hosted program's whole record, a search for the text
    /// `held=none` anywhere in the entry, a read of the first `held` pair
    /// alone, a search of a record's first 512 bytes alone, a start that
    /// decides by the `held` pair whatever the record's first line reads,
    /// a start that
    /// removes the `ready` record or the socket
    /// ahead of its read, and a start that calls the library's start ahead
    /// of its read and refuses behind it.
    #[test]
    fn a_start_reads_the_end_record_first_and_refuses_one_that_is_held_or_not_whole() {
        enum Entry {
            Record(String),
            Open(String),
            Directory,
            Link,
        }
        let scene = Scene::made();
        let words = scene.words(&scene.key);
        let (end, ready) = (scene.state.join("end"), scene.state.join("ready"));
        let state = fs::File::open(&scene.state).expect("the state directory");
        let socket = format!("/proc/self/fd/{}/requests", state.as_raw_fd());
        keyed(&scene.state.join("c_client.lock"), "", 0o600);
        keyed(&scene.own.join("whole"), FREED, 0o600);
        // What stands in the state directory: its entries, the kind and mode of `end`, and the two records' bytes.
        let shot = || {
            let kind = fs::symlink_metadata(&end).expect("the entry stands");
            let kind = (kind.file_type(), kind.permissions().mode());
            let bytes = (fs::read(&end).ok(), fs::read(&ready).ok());
            (entries(&scene.state), kind, bytes)
        };
        // An earlier start's entries: `entry` under the name `end`, a `ready` record and a socket.
        let stood = |entry: &Entry| {
            match fs::symlink_metadata(&end) {
                Ok(entry) if entry.is_dir() => fs::remove_dir(&end),
                Ok(_) => fs::remove_file(&end),
                Err(_) => Ok(()),
            }
            .expect("the entry is cleared");
            match entry {
                Entry::Record(text) => keyed(&end, text, 0o600),
                Entry::Open(text) => keyed(&end, text, 0o620),
                Entry::Directory => fs::create_dir(&end).expect("a directory stands"),
                Entry::Link => symlink(scene.own.join("whole"), &end).expect("a link stands"),
            }
            fs::write(&ready, "a record\n").expect("a record stands");
            if !scene.state.join("requests").exists() {
                drop(UnixListener::bind(&socket).expect("a socket stands"));
            }
            shot()
        };
        let at = |mark: &str| FREED.find(mark).expect("the record holds the mark");
        let with = |held: &str| FREED.replace("held=none", held);
        let padded = |bytes: usize| {
            let pad = "x".repeat(bytes - FREED.len() - "pad=\n".len());
            FREED.replace("ok=true\n", &format!("pad={pad}\nok=true\n"))
        };
        let times = STAGES.split(' ').map(|stage| format!("us.{stage}=1500\n"));
        let times = format!("{}ok=true\n", times.collect::<String>());
        let hosted = HOSTED_HELD.replace("held=PortStop", "held=none");
        let hosted = hosted.replace("ok=false\n", &times);
        assert!(hosted.len() > 512, "premise: longer than this program's");
        let late = padded(1_024).replace("\nok=true\n", "\nheld=3\nok=true\n");
        let second = late
            .rfind("\nheld=")
            .expect("the record's second held pair");
        assert!(
            second > 512,
            "premise: behind a record's bytes of this program"
        );
        let held = with("held=3").replace("ok=true", "ok=false");
        let service = scripted(&scene.own);
        let marks = [("KESTRIKE_SCRIPT_START", "told")];
        let refused = [
            ("a stage of this format", Entry::Record(held), UNRESOLVED),
            (
                "a stage of the hosted format",
                Entry::Record(HOSTED_HELD.to_owned()),
                UNRESOLVED,
            ),
            (
                "a value that opens with none",
                Entry::Record(with("held=none3")),
                UNRESOLVED,
            ),
            (
                "a stage beside a key that ends in held",
                Entry::Record(with("held=3\nwithheld=none")),
                UNRESOLVED,
            ),
            ("no held pair", Entry::Record(SEED.to_owned()), UNREAD),
            (
                "cut ahead of the held pair's line feed",
                Entry::Record(FREED[..at("\nfirst=")].to_owned()),
                UNREAD,
            ),
            (
                "cut ahead of the held pair",
                Entry::Record(FREED[..at("held=")].to_owned()),
                UNREAD,
            ),
            ("an empty record", Entry::Record(String::new()), UNREAD),
            (
                "none and then a stage",
                Entry::Record(with("held=none\nheld=3")),
                UNREAD,
            ),
            (
                "a byte more than the bound",
                Entry::Record(padded(65_537)),
                UNREAD,
            ),
            (
                "a second held pair behind byte 512",
                Entry::Record(late),
                UNREAD,
            ),
            (
                "a record its group can write",
                Entry::Open(FREED.to_owned()),
                UNREAD,
            ),
            ("a directory", Entry::Directory, UNREAD),
            ("a link to a whole record", Entry::Link, UNREAD),
            (
                "another format with held=none",
                Entry::Record(FREED.replace("format=c1", "format=12")),
                UNREAD,
            ),
            (
                "no format line",
                Entry::Record(FREED.replace("format=c1\n", "")),
                UNREAD,
            ),
            (
                "a format line that stands second",
                Entry::Record(FREED.replace("format=c1\nword=serve\n", "word=serve\nformat=c1\n")),
                UNREAD,
            ),
        ];
        for (name, entry, line) in &refused {
            let before = stood(entry);
            let said = (Some(1), String::new(), format!("c_client: {line}\n"));
            assert_eq!(ran(client(), &words), said, "{name}");
            assert_eq!(shot(), before, "what stood behind: {name}");
            let unmarked = ran_under(&service, &words, &marks);
            assert_eq!(unmarked, said, "no start ahead of the refusal: {name}");
            assert_eq!(shot(), before, "what stood behind the stand-in: {name}");
        }
        let admitted = [
            ("this format's", FREED.to_owned()),
            ("the hosted format's", hosted),
            ("the bound's bytes", padded(65_536)),
        ];
        for (name, record) in admitted {
            stood(&Entry::Record(record));
            let went_on = (
                Some(1),
                String::new(),
                "c_client: the start returned 109\n".to_owned(),
            );
            assert_eq!(ran(client(), &words), went_on, "{name}");
            assert_eq!(entries(&scene.state), ["c_client.lock"], "{name}");
        }
        stood(&Entry::Record(FREED.to_owned()));
        let marked = asked(&scene, &words, &service, &marks, &[]).1;
        assert!(
            marked.starts_with("scripted: start "),
            "the control, a start over a record it goes on over, is marked: {marked}"
        );
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// A start that finds the hosted program's lock free, the lock of the
    /// state directory's entry `bind.lock`, holds it from its look to its
    /// last removal and gives it back ahead of the library's start, which
    /// takes the same entry's lock where the mappings stand in the state
    /// directory. The service runs over the stand-in under
    /// its lock script, in a state directory where that entry and an earlier
    /// start's whole `end` record stand: the stand-in asks for the lock
    /// itself, through an open of its own and without a wait, ahead of the
    /// look at `end`, ahead of each removal and at the start, and says what
    /// the ask met, and it counts the service's takings of that lock, each
    /// call that took a lock on a descriptor of that entry, and says the
    /// count beside it. At the look at `end` and at the removals
    /// of `end`, of `ready` and of the socket, in that order, another open
    /// holds the lock, which is the service's, and at the start it is free;
    /// at each of the five the service has taken the lock once.
    ///
    /// The case rejects a look that gives the lock back at once: a hosted
    /// start can then take the lock between the look and a removal and
    /// publish an `end` record, which the removal takes unread. It rejects
    /// a start that gives the lock back ahead of its look at `end`, or
    /// behind that look and ahead of the record's read, reads `end` with no
    /// lock and takes the lock again ahead of its removals: the first reads
    /// free at the look, and each counts a second taking at the removals.
    /// It rejects a start that keeps the
    /// lock past its last removal, which the library's start would find
    /// held where the mappings stand in the state directory.
    ///
    /// A start that goes on keeps this program's own lock, the lock of the
    /// entry `c_client.lock`, which only a refusal gives back: while the
    /// service is up, an ask from outside for that lock reads it held, and
    /// once the service has ended an ask takes it. That rejects a start
    /// that gives its own lock back where it gives the hosted program's
    /// back, behind its last removal.
    #[test]
    fn a_start_holds_the_hosted_program_s_lock_from_its_look_to_its_last_removal() {
        let scene = Scene::made();
        let service = scripted(&scene.own);
        keyed(&scene.state.join("bind.lock"), "", 0o600);
        keyed(&scene.state.join("end"), FREED, 0o600);
        let script = [("KESTRIKE_SCRIPT_LOCK", "told")];
        let words = scene.words(&scene.key);
        let (own, said) = asked(&scene, &words, &service, &script, &["@c_client.lock"]);
        assert_eq!(own, ["held"], "this program's lock while the service is up");
        let own = fs::File::open(scene.state.join("c_client.lock"));
        let own = own.expect("the lock's entry").try_lock();
        assert!(
            own.is_ok(),
            "this program's lock once the service has ended"
        );
        let met: Vec<&str> = said.lines().take(5).collect();
        let expected = [
            "scripted: look end lock=held taken=1",
            "scripted: removal end lock=held taken=1",
            "scripted: removal ready lock=held taken=1",
            "scripted: removal requests lock=held taken=1",
            "scripted: start lock=free taken=1",
        ];
        assert_eq!(met, expected);
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// A start that refuses behind its look at the hosted program's lock
    /// gives that lock back ahead of its line. The program, linked against
    /// the shipped library, starts over a free `bind.lock` and an entry that
    /// refuses it, with an error stream that is a pipe with no room, so the
    /// write of its line stands until the case reads. Once the program has
    /// made its own lock's entry, which it makes behind that look, an ask
    /// from outside takes the lock of `bind.lock` while the program is
    /// still up. The case then reads the pipe: the program ends at 1 with
    /// its line, and the state directory holds what stood and the
    /// program's own lock's entry. The case has three rows, each a refusal
    /// behind the look: an entry `requests` that is no socket, an
    /// `end` entry that does not read, and a record that names a held stage.
    /// The refusals over the program's own lock, over the kernel's identity
    /// and over a removal that fails have no row.
    ///
    /// The case rejects a refusal that writes its line with the lock held:
    /// a reader that stalls the error stream then keeps every start of the
    /// hosted program out of the directory for as long as it stalls.
    #[test]
    fn a_refused_start_gives_the_hosted_program_s_lock_back_ahead_of_its_line() {
        let scene = Scene::made();
        let words = scene.words(&scene.key);
        let (end, requests) = (scene.state.join("end"), scene.state.join("requests"));
        keyed(&scene.state.join("bind.lock"), "", 0o600);
        let refused = |name: &str, line: &str, stand: &[&str]| {
            let _ = fs::remove_file(scene.state.join("c_client.lock"));
            let ended = stalled(&scene, client(), &words);
            let said = format!("c_client: {line}\n");
            assert_eq!(ended, (true, Some(1), said), "{name}");
            assert_eq!(entries(&scene.state), stand, "what stood behind: {name}");
        };
        fs::write(&requests, "").expect("a file stands");
        refused(
            "an entry requests that is no socket",
            "the state directory's entry requests is no socket",
            &["bind.lock", "c_client.lock", "requests"],
        );
        fs::remove_file(&requests).expect("the file is removed");
        let stand = ["bind.lock", "c_client.lock", "end"];
        keyed(&end, SEED, 0o600);
        refused("an end entry that does not read", UNREAD, &stand);
        keyed(&end, HOSTED_HELD, 0o600);
        refused("a record that names a held stage", UNRESOLVED, &stand);
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// A start that is refused gives this program's own lock back ahead of
    /// its line as well, the lock of the state directory's entry
    /// `c_client.lock`, so a line that stands keeps no `stop` of this
    /// program waiting and no second start of it out. A `ready` record of a
    /// run stands, with a free `bind.lock` and no `end` record. A `stop`
    /// notes that run and starts its words, which leave a mark and wait for
    /// the case; behind the mark, so behind the stop's look at `end`, the
    /// case leaves that run's `end` record with a held stage, as a `serve`
    /// whose stop held one publishes it, and starts a `serve` over an error
    /// stream that is a pipe with no room: the pipe is filled until it turns
    /// one byte back, and a further byte is shown to be turned back, ahead
    /// of the start. That start reads the record and
    /// is refused, and the write of its line stands. Once an ask from
    /// outside has taken the lock of `bind.lock`, which that start gives
    /// back at its refusal, the case lets the stop's words end: the `stop`
    /// takes this program's lock and ends at 1 over a record that reads no
    /// stop that freed, and a second `serve` then ends at 1 with the line of
    /// the unresolved stop, both while the first start is still up. The
    /// case then reads the pipe: the first start ends at 1 with the same
    /// line, and the state directory holds what stood, byte for byte. Each
    /// wait has its bound: the mark, the asks and the stop's end by
    /// [`LIMIT`], each program by the `timeout` it runs under, and the
    /// stop's words by their own count of turns.
    ///
    /// The case rejects a refusal that writes its line with this program's
    /// lock held: the `stop` then tries the lock for as long as the line
    /// stands, since the `ready` record it noted is unchanged, and the
    /// second start is refused over the lock, with no word of the record.
    #[test]
    fn a_refused_start_gives_this_program_s_lock_back_ahead_of_its_line() {
        let scene = Scene::made();
        let words = scene.words(&scene.key);
        let state = scene.state.to_str().expect("text");
        let (end, ready) = (scene.state.join("end"), scene.state.join("ready"));
        let (mark, gate) = (scene.own.join("mark"), scene.own.join("gate"));
        let noted =
            "format=c1\nword=serve\nrun=RUN\nfirst=2048kB:10\nsecond=2048kB:1\nstart_us=5\n";
        let noted = noted.replace("RUN", RUNS[0]);
        let held = FREED.replace("held=none", "held=3");
        let held = held.replace("ok=true", "ok=false");
        assert!(held.contains(RUNS[0]), "premise: both records name one run");
        keyed(&scene.state.join("bind.lock"), "", 0o600);
        keyed(&ready, &noted, 0o600);
        // The words wait for the gate for five minutes at the most, so a case that fails leaves no process.
        let script = "touch 'MARK'; turns=0; until [ -e 'GATE' ] || [ \"$turns\" -gt 6000 ]; do sleep 0.05; turns=$((turns + 1)); done";
        let script = script.replace("MARK", mark.to_str().expect("text"));
        let script = script.replace("GATE", gate.to_str().expect("text"));
        let mut stop = Command::new("timeout");
        stop.args(["-s", "KILL", "360"]).arg(client());
        stop.args(["stop", "--state", state, "--", "/bin/sh", "-c", &script]);
        stop.env_clear().stdin(Stdio::null()).stdout(Stdio::null());
        let mut stop = stop
            .stderr(Stdio::piped())
            .spawn()
            .expect("the stop starts");
        let began = Instant::now();
        while !mark.exists() && began.elapsed() < LIMIT {
            thread::sleep(TURN);
        }
        keyed(&end, &held, 0o600);
        let (first, (beside, second)) = stalled_beside(&scene, client(), &words, || {
            fs::write(&gate, "").expect("the gate stands");
            let began = Instant::now();
            let mut ended = stop.try_wait().expect("the stop is waited for");
            while ended.is_none() && began.elapsed() < LIMIT {
                thread::sleep(TURN);
                ended = stop.try_wait().expect("the stop is waited for");
            }
            (ended.is_some(), ran(client(), &words))
        });
        let stopped = stop.wait_with_output().expect("the stop is waited for");
        let stopped = (
            beside,
            stopped.status.code(),
            String::from_utf8_lossy(&stopped.stderr).into_owned(),
        );
        let unfreed = "c_client: the end record reads no stop that freed\n";
        let unresolved = format!("c_client: {UNRESOLVED}\n");
        let expected = (
            (true, Some(1), unfreed.to_owned()),
            (Some(1), String::new(), unresolved.clone()),
            (true, Some(1), unresolved),
        );
        assert_eq!(
            (stopped, second, first),
            expected,
            "the stop with whether it ended while the first start's line stood, the second start, and the first"
        );
        let stand = ["bind.lock", "c_client.lock", "end", "ready"];
        assert_eq!(entries(&scene.state), stand);
        let records = (fs::read_to_string(&end), fs::read_to_string(&ready));
        assert_eq!((records.0.ok(), records.1.ok()), (Some(held), Some(noted)));
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// The word `--peer` stands once or twice: a second peer names the
    /// standby of the words' one slot, and each line here that names one
    /// names that owner's identifier as a second `--endpoint`. A whole line
    /// with a second peer
    /// passes the closed table and reaches the library's start, whose load
    /// takes its record and answers, as it answers the line of one peer,
    /// with the header's number for the mappings that do not stand, 109.
    /// That line's first pool holds two buffers: the load asks a buffer for
    /// each client's puts, and the same line with the scene's one buffer
    /// reads 102, the number of the pools, so the load counted two clients.
    /// A second peer at the first one's address passes the table on any
    /// other port: two ports of one address are two peers. Eight ports
    /// behind the first one's the line reads 109 as well, and one port
    /// behind it 106, the number of the peers, by which the library
    /// refuses two peers whose source ports meet. The reload host reads 109
    /// through both its loads. The number 109 stands ahead of every native
    /// step, so no line here reaches the start's driver stage, which holds
    /// the receive pool to both clients' fetch boxes.
    /// A third peer, with a third identifier and without one, a peer named
    /// twice by one address and one port, and a second peer whose port is
    /// above a port's range, with a second identifier and without one, end
    /// either program at status 2, as a line with no peer does, with a
    /// usage line that states the second peer as a word that may stand,
    /// nothing on standard output and the state directory as it stood.
    ///
    /// The case rejects a table that takes one `--peer` alone, one that
    /// takes a third, with the identifiers' bound raised beside it or not,
    /// one that takes a peer twice, one that drops a second peer it cannot
    /// read, one that tells two peers apart by their
    /// addresses alone or refuses two ports of one address, and a record
    /// that holds one client for two peers.
    #[test]
    fn a_second_peer_reaches_the_start_and_a_third_or_one_named_twice_is_refused() {
        let scene = Scene::made();
        let whole = scene.words(&scene.key);
        let paired = valued(&whole, "--pool", "read-response:2x16384");
        let with = |line: &[String], more: &str| {
            let more = more.split(' ').map(str::to_owned);
            line.iter().cloned().chain(more).collect::<Vec<_>>()
        };
        let started = |number: u32| {
            let said = format!("c_client: the start returned {number}\n");
            (Some(1), String::new(), said)
        };
        let reloaded = "RELOAD first=109 reload=ok second=109 stop=none held=none\n";
        let reloaded = (Some(1), reloaded.to_owned(), String::new());
        for second in ["10.0.2.8:9000", "10.0.2.7:9008"] {
            let line = with(&paired, &format!("--peer {second} --endpoint 2"));
            assert_eq!(
                ran(client(), &line),
                started(109),
                "a second peer at {second}"
            );
            assert_eq!(ran(reload(), &line), reloaded, "a second peer at {second}");
        }
        let single = with(&whole, "--peer 10.0.2.8:9000 --endpoint 2");
        assert_eq!(
            ran(client(), &single),
            started(102),
            "one buffer for two clients"
        );
        let near = with(&paired, "--peer 10.0.2.7:9001 --endpoint 2");
        assert_eq!(
            ran(client(), &near),
            started(106),
            "a second peer one port on"
        );
        let peer = whole.iter().position(|word| word == "--peer");
        let peer = peer.expect("its peer");
        let refused = [
            [&whole[..peer], &whole[peer + 2..]].concat(),
            with(
                &paired,
                "--peer 10.0.2.8:9000 --endpoint 2 --peer 10.0.2.9:9000",
            ),
            with(&paired, "--peer 10.0.2.7:9000 --endpoint 2"),
            with(&paired, "--peer 10.0.2.8:65536 --endpoint 2"),
            with(&paired, "--peer 10.0.2.8:65536"),
            with(
                &paired,
                "--peer 10.0.2.8:9000 --endpoint 2 --peer 10.0.2.9:9000 --endpoint 3",
            ),
        ];
        let words = "--state <dir> --mappings <bind dir>/mappings --peer <IPv4>:<port> [--peer <IPv4>:<port>] --shard <number> ";
        scene.seeded();
        for line in &refused {
            for (program, name) in [(client(), "c_client"), (reload(), "c_reload")] {
                let (status, out, err) = ran(program, line);
                let usage = format!("usage: {name} serve {words}");
                assert!(err.starts_with(&usage), "{name} {line:?}: {err}");
                assert_eq!((status, out.as_str()), (Some(2), ""), "{name} {line:?}");
                scene.kept(&["c_client.lock", "end"], &format!("{name} {line:?}"));
            }
        }
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// The word `--endpoint` stands once for each `--peer`, the identifier
    /// of the owner at the peer of the same place: a client opens no
    /// session with an owner under another identifier than that owner's. A
    /// line of two peers and two identifiers reaches the start, as the
    /// second peer's case holds. A line that names another count of
    /// identifiers than of peers, two peers under one identifier or one peer
    /// under two, a third identifier, and a first identifier that is no
    /// number, or one above an identifier's 32 bits, ahead of a second that
    /// is one, each end either program at status 2 with a usage line that
    /// states the second identifier as a word that may stand, nothing on
    /// standard output and the state
    /// directory as it stood: no line here attempts a start, so none leaves
    /// the lock's entry that a start makes. So does a line of 66
    /// identifiers: the reader keeps two and refuses the third where it
    /// stands, and a reader that kept each one it read would write 64 of
    /// them past its two places, which on this target's stack ends
    /// `c_client` by a signal; that last line shows the bound only by such
    /// an end, of the one program, and depends on the stack's layout. The
    /// hosted program's reader
    /// takes a line of another count, and its configuration refuses it.
    ///
    /// The case rejects a table that takes one `--endpoint` alone or a
    /// third, one that reads the last identifier of a line and no other,
    /// one that keeps a third identifier and each one behind it before it
    /// counts them, one that hands a line of another count to the library's
    /// load, which answers with the number of the peers, 106, and a record
    /// that gives both clients the line's one identifier, as the program
    /// built it before each peer had its own: such a line of two peers
    /// reaches the start, which leaves the lock's entry.
    #[test]
    fn an_endpoint_stands_for_each_peer_and_another_count_or_a_third_is_refused_with_the_usage() {
        let scene = Scene::made();
        let whole = scene.words(&scene.key);
        let paired = valued(&whole, "--pool", "read-response:2x16384");
        let with = |line: &[String], more: &str| {
            let more = more.split(' ').map(str::to_owned);
            line.iter().cloned().chain(more).collect::<Vec<_>>()
        };
        let refused = [
            with(&paired, "--peer 10.0.2.8:9000"),
            with(&paired, "--endpoint 2"),
            with(&paired, "--peer 10.0.2.8:9000 --endpoint 2 --endpoint 3"),
            with(
                &valued(&paired, "--endpoint", "x"),
                "--peer 10.0.2.8:9000 --endpoint 2",
            ),
            with(
                &valued(&paired, "--endpoint", "4294967296"),
                "--peer 10.0.2.8:9000 --endpoint 2",
            ),
            with(
                &paired,
                &format!(
                    "--peer 10.0.2.8:9000 --endpoint 2{}",
                    " --endpoint 3".repeat(64)
                ),
            ),
        ];
        let words = "--state <dir> --mappings <bind dir>/mappings --peer <IPv4>:<port> [--peer <IPv4>:<port>] --shard <number> --principal <n> --endpoint <n> [--endpoint <n>] --key-file <file> ";
        scene.seeded();
        for line in &refused {
            for (program, name) in [(client(), "c_client"), (reload(), "c_reload")] {
                let (status, out, err) = ran(program, line);
                let usage = format!("usage: {name} serve {words}");
                assert!(err.starts_with(&usage), "{name} {line:?}: {err}");
                assert_eq!((status, out.as_str()), (Some(2), ""), "{name} {line:?}");
                scene.kept(&["end"], &format!("{name} {line:?}"));
            }
        }
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// The service tells the service manager that it is ready only behind
    /// a `READY` line whose write and flush returned inside the line's
    /// bound, one bound over its wait for room and its write. Both runs
    /// are a `serve` over the stand-in for the library, whose start
    /// answers with no runtime behind it, as a unit whose notify socket
    /// the case reads. In the control the stand-in holds the answer that
    /// standard output has room back a tenth of a second, so the line goes
    /// out far inside the bound and far past a bound of as many
    /// microseconds: the datagram `READY=1` follows, and behind the stop
    /// that answers it the `end` record reads `ready=true`. In the late
    /// run the stand-in holds that answer back half the bound and then
    /// fills the pipe at standard output, between the service's wait for
    /// room and its write, and the case reads the pipe on only once the
    /// other half has passed: the wait and the write each stay inside the
    /// bound, and the two together pass it. That line goes out whole, past
    /// its bound, and its start ends as one whose ready went unreported: no
    /// datagram, no wait for a stop, status 1 and an `end` record of
    /// `ready=false`. The control's status follows the host's counts of
    /// free hugepages, so the case leaves it unread, and its line rests on
    /// a service that runs from its read of the clock to the flush's return
    /// inside the bound.
    #[test]
    fn the_service_manager_is_told_ready_only_behind_a_line_that_went_out_inside_its_bound() {
        let scene = Scene::made();
        let service = scripted(&scene.own);
        let recorded = |pair: &str| {
            let end = fs::read_to_string(scene.state.join("end"));
            let end = end.expect("the end record is read");
            end.lines().any(|held| held == pair)
        };
        let lined = |run: &Served| {
            run.lines
                .first()
                .is_some_and(|line| line.starts_with("READY "))
        };
        let control = served(&scene, &service, None);
        assert_eq!(control.told, ["READY=1"], "the control: {control:?}");
        assert!(lined(&control), "the control's line: {control:?}");
        assert!(recorded("ready=true"), "the control's record: {control:?}");
        let late = served(&scene, &service, Some(bound() / 2 + PAST));
        assert_eq!(late.told, [""; 0], "a late line was told: {late:?}");
        assert!(lined(&late), "the late line: {late:?}");
        assert!(recorded("ready=false"), "the late start's record: {late:?}");
        assert_eq!((late.status, late.err.as_str()), (Some(1), ""));
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// A `serve` that is up ignores the three signals a write of its can
    /// raise: SIGPIPE and SIGXFSZ, whose default action ends the process,
    /// and SIGTTOU, whose default action stops it. The kernel's record of
    /// the service is read where the service manager is told ready, behind
    /// the service's signal setup and its `READY` line and ahead of the
    /// stop. The stand-in set the three to their default actions at its
    /// load, so the record shows what the service set. A service that
    /// ignores SIGPIPE and SIGXFSZ alone shows SIGTTOU at its default
    /// action there: its `READY` line, written from the background of a
    /// terminal that has `TOSTOP` set, would stop it with the port held and
    /// the service manager not told ready.
    #[test]
    fn a_serve_that_is_up_ignores_the_three_signals_a_write_can_raise() {
        let scene = Scene::made();
        let service = scripted(&scene.own);
        let run = served(&scene, &service, None);
        assert_eq!(
            run.told,
            ["READY=1"],
            "premise: the service came up: {run:?}"
        );
        let ignored = run.ignored.expect("the read at the first datagram");
        let left = WRITE_SIGNALS
            .iter()
            .filter(|(_, number)| ignored & (1 << (number - 1)) == 0);
        let left: Vec<&str> = left.map(|(name, _)| *name).collect();
        assert_eq!(left, [""; 0], "not ignored, of a SigIgn of {ignored:#x}");
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// A `serve` whose stop reports the contained outcome keeps its process
    /// alive. The stand-in's stop, under its script `contained`, answers
    /// `KESTRIKE_OK` with a release held at the header pool beside the
    /// contained outcome, as a stop that contained its runtime does; under
    /// its script `noticed` it answers `KESTRIKE_OK` with the contained
    /// outcome, no release stage and a stage of the start named, as a stop
    /// that returned on a containment's notice does. The
    /// service is stopped where the service manager is told ready. It then
    /// writes the hold's own line on its error stream and stays, and the
    /// stand-in, in the call the service stays in, writes its word of the
    /// hold behind that line. The case reads the stream to that word, which
    /// only a process that stays writes, or to the stream's end, and holds
    /// the stream's last two lines to the hold's line and the word. Behind
    /// the notice the state directory holds no `end` record: that stop read
    /// no release, and its report holds no release stage for the record's
    /// verdict to read.
    ///
    /// The case rejects a service that writes the hold's line and then ends
    /// its process, and one that holds only where a stage is held with the
    /// outcome absent, a report the library does not write: the stream of
    /// either ends with no word. A service that stays with no line of its
    /// own fails at the line, and one that stays outside the stand-in's call
    /// is ended at the limit and fails at the word. It rejects a service
    /// that takes a stop on a containment's notice for one that read its
    /// release and writes an `end` record with no stage held.
    #[test]
    fn a_serve_whose_stop_reads_the_contained_outcome_keeps_its_process_alive() {
        for (stop, line, recorded) in [("contained", HOLDS, true), ("noticed", NOTICED, false)] {
            let scene = Scene::made();
            let service = scripted(&scene.own);
            let said = held(&scene, &service, stop);
            let last: Vec<&str> = said
                .iter()
                .rev()
                .take(2)
                .rev()
                .map(String::as_str)
                .collect();
            assert_eq!(
                last,
                [line, HELD],
                "the hold's line, then the word: {said:?}"
            );
            let end = scene.state.join("end").exists();
            assert_eq!(end, recorded, "the `end` record under `{stop}`");
            fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
        }
    }

    /// The start of a line with two `--peer` words and an `--endpoint` for
    /// each is given both peers in the words' order, a client record for
    /// each, the second as the first but for its identifier, which is the
    /// second `--endpoint`'s, and one slot under the words' shard whose
    /// endpoints are 0 and 1. The first `--endpoint` is the first peer's
    /// whatever words stand between: the line whose second identifier
    /// stands ahead of its second peer gives the same record. The
    /// start is the stand-in's, which writes what it was given on the error
    /// stream under its script `told`, and the service is stopped where the
    /// service manager is told ready. The line expected is worked by hand
    /// from the words and from the numbers the header and `c_words.h` state:
    /// a client's members in the header's order are the fetch, upload and
    /// bootstrap retry times, 3000, 3000 and 5000 microseconds, the
    /// endpoint, principal 7
    /// and 6 slots, the window of 32, 30 fetch
    /// resends, the fetch window of 32, 192 fetch boxes for 6 slots, 20
    /// upload and 4 bootstrap resends, and the words' batch of 8. The two
    /// identifiers are 9 and 4, which neither ascend nor follow from the
    /// clients' places. The line
    /// of one peer is the control: its start is given the one peer, one
    /// client and the endpoint 0 alone.
    ///
    /// The case rejects a record that counts two clients and leaves the
    /// second unwritten, a second client under the first one's identifier
    /// or under a number worked from it,
    /// identifiers in another order than the words', a slot that lists one
    /// endpoint or one twice, a
    /// record of two endpoints for a line of one peer, and peers in another
    /// order than the words'.
    #[test]
    fn the_start_of_a_line_of_two_peers_is_given_both_a_client_for_each_and_one_slot_of_both() {
        let scene = Scene::made();
        let service = scripted(&scene.own);
        let one = scene.words(&scene.key);
        let first = valued(&one, "--endpoint", "9");
        let with = |more: [&str; 4]| [&first[..], &more.map(str::to_owned)[..]].concat();
        let given = |words: &[String]| {
            let script = [("KESTRIKE_SCRIPT_START", "told")];
            asked(&scene, words, &service, &script, &[]).1
        };
        let client = |endpoint: u32| format!("3000:3000:5000:{endpoint}:7:6:32:30:32:192:20:4:8");
        let peers = "peers=10.0.2.7:9000,10.0.2.8:9000";
        let clients = format!("clients={},{}", client(9), client(4));
        let both = format!("scripted: start {peers} {clients} slots=1:0:1\n");
        let two = with(["--peer", "10.0.2.8:9000", "--endpoint", "4"]);
        assert_eq!(given(&two), both);
        let ahead = with(["--endpoint", "4", "--peer", "10.0.2.8:9000"]);
        assert_eq!(given(&ahead), both, "the second identifier ahead");
        let alone = format!(
            "scripted: start peers=10.0.2.7:9000 clients={} slots=1:0\n",
            client(1)
        );
        assert_eq!(given(&one), alone);
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// The answer of `status` holds the fact `peers` behind its other
    /// facts: the rows the library's rows' call gives, a comma apart, each
    /// row its members in the header's order, a colon apart, the two
    /// members of 16 bytes as 32 hexadecimal digits. The service runs over
    /// the stand-in, whose rows' call answers as its script says, and each
    /// run asks one `status`. Under a count of two the answer holds the
    /// stand-in's two rows, written here by hand from the members that
    /// `c_client/scripted.c` names: the first row's numbers are 11 to 20 in
    /// the header's order, and the second's are the largest of 64 bits, the
    /// first past 32 bits and then the eight largest of 32 bits, downwards.
    /// That run first asks a `miss`, which fails over the stand-in and
    /// leaves its fact, so the answer shows the rows behind a fact of a
    /// step. Under a count of one the answer holds the first row alone, and
    /// with no script, a count of zero, the fact is empty. A call that is
    /// refused, the count's or the rows', and a count above the two peers a
    /// line names, at either call, each read `failed code=check:peers`.
    ///
    /// The case rejects an answer that exchanges two members or two rows,
    /// cuts a member to 32 bits, prints a byte without its leading zero or
    /// a byte above 127 as more than two digits, prints two rows whatever
    /// the count, puts the fact ahead of a step's fact, and reads rows that
    /// a refused call or a count above its array left unwritten.
    #[test]
    fn status_answers_the_peers_rows_member_for_member_and_its_code_where_their_read_fails() {
        let scene = Scene::made();
        let service = scripted(&scene.own);
        let words = scene.words(&scene.key);
        let answered = |script: Option<&str>, lines: &[&str]| {
            let script = script.map(|answers| ("KESTRIKE_SCRIPT_PEERS", answers));
            let (mut replies, err) = asked(&scene, &words, &service, script.as_slice(), lines);
            assert_eq!(err, "", "the error stream under {script:?}");
            replies.pop().expect("the reply of the last line")
        };
        let first = "11:12:13:14:15:16:17:18:19:20:000102030405060708090a0b0c0d0e0f:00102030405060708090a0b0c0d0e0f0";
        let second = "18446744073709551615:4294967296:4294967295:4294967294:4294967293:4294967292:4294967291:4294967290:4294967289:4294967288:fffefdfcfbfaf9f8f7f6f5f4f3f2f1f0:808182838485868788898a8b8c8d8e8f";
        let behind = answered(Some("2"), &["miss --seed 1 --limit-ms 1000", "status"]);
        assert_eq!(behind, format!("ok miss=255.1:Gone peers={first},{second}"));
        assert_eq!(
            answered(Some("1"), &["status"]),
            format!("ok peers={first}")
        );
        assert_eq!(answered(None, &["status"]), "ok peers=");
        for script in ["refused", "2,refused", "3", "3,2", "2,3"] {
            let failed = answered(Some(script), &["status"]);
            assert_eq!(failed, "failed code=check:peers", "under {script}");
        }
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// The exercise's request steps, in its order, over the stand-in's
    /// scripted owner: a fill, a put, a get, a miss and the threaded gets,
    /// of one thread here, since the scripted owner holds one request at a
    /// time, then an owner restart and a takeover by the second peer, each
    /// with a put and a get behind it, and a `status` behind each of the
    /// three parts. The service is a `serve` of two peers. Every reply is
    /// written here by hand: the objects' digests are `sha256sum`'s over
    /// the cache crate's generator, the nonces and the rows are the ones
    /// the stand-in's head states, and each time follows from the owner's
    /// clock, which moves 1,000 microseconds at each request that is
    /// submitted and by the time the service asks to wait.
    ///
    /// Behind each change the put's first attempt meets the owner that is
    /// gone and ends unknown, and the step rests 5 ms, puts again and
    /// publishes: `attempts=2`. The fact `session` then names the last two
    /// puts, the later one last, each with its deciding endpoint, its owner
    /// boot nonce as 32 digits and its tenure: behind the restart endpoint 0
    /// under the next boot at 1.9 over 1.8, behind the takeover endpoint 1
    /// at 2.1 over 1.9. The restarted owner kept its objects, so the get
    /// behind it reads each object whole and `first_hit_us` is 8,000: the
    /// put's two attempts, its rest and the first get. The owner that took
    /// over holds nothing but the put behind the change, so the get passes
    /// six misses and reads that put whole, the seventh get, and
    /// `first_hit_us` is 14,000. The facts stand by their keys in byte
    /// order and `peers` behind them.
    ///
    /// Behind each `status` the hosted program's own `check requests` reads
    /// the service, a process apart as in the exercise, and its `RESULT`
    /// line is held whole. It is true as a control ahead of the changes,
    /// with `open` warm; under the arm `restart` behind the restart, warm
    /// with a first hit of 8 ms; and under `takeover` behind the takeover,
    /// cold with a first hit of 14 ms. Behind the restart the check as a
    /// control reads `check:session`: it refuses this service's status
    /// under another arm than the change's, as the hosted program's own
    /// cases hold for each arm.
    ///
    /// The case rejects a put that submits once, one that counts no
    /// attempt, a rest of another length than 5 ms or none, a `session`
    /// that holds one put or the earlier one last, a nonce printed without
    /// its leading zeros, a tenure printed epoch first, a get that fails a
    /// cold owner's miss of an earlier put, a time to the first hit counted
    /// from the put's end or from the get's start, a status that leaves
    /// `first_hit_us` out or puts a fact out of its order, and a form of a
    /// pair that the hosted check does not read.
    #[test]
    fn the_exercise_s_steps_put_again_behind_a_restart_and_a_takeover_and_status_states_both() {
        // In a child of `CHECKING` the body is the hosted check, which ends the process.
        checked();
        let scene = Scene::made();
        let line = |step: &str| format!("{step} --seed 7 --limit-ms 1000");
        let put = |place: u8| format!("put --seed 7 --cycle 2 --place {place} --limit-ms 1000");
        let read = |place: u8| complete(&scene.own, 100 + place, 9, 30_000);
        let us = |count: usize| vec!["1000"; count].join(",");
        let fill = filled(&scene.own);
        let stored = "1.7:Published,2.7:Published,3.7:Published,4.7:Published";
        let once = |read: &str| format!("{read}:1");
        let tally = fill.split(',').map(once).collect::<Vec<_>>().join(",");
        let first = format!("{fill},{}", read(0));
        let warm = format!("{first},{}", read(1));
        let missed = "1.7:Missing:-,2.7:Missing:-,3.7:Missing:-,4.7:Missing:-";
        let cold = format!("{missed},100.9:Missing:-,101.9:Missing:-,{}", read(2));
        let kept = format!("concurrent=1/4;{tally} fill={stored}");
        let (was, restarted, took) = (nonce(0, 1), nonce(0, 2), nonce(1, 1));
        let result = |reason: Option<&str>, open: &str, hit: Option<u32>| {
            let ok = reason.is_none();
            let reason = reason.map_or("null".to_owned(), |code| format!("\"{code}\""));
            let hit = hit.map_or("null".to_owned(), |ms| ms.to_string());
            format!(
                "RESULT {{\"ok\": {ok}, \"open\": \"{open}\", \"reason_code\": {reason}, \"format_version\": null, \"first_hit_ms\": {hit}, \"refill_s\": null}}"
            )
        };
        let said = |line: &str, reply: String| (line.to_owned(), reply);
        let published = |place: u8, attempts: u8| {
            let reply = format!("ok put=10{place}.9:Published us=1000 attempts={attempts}");
            (put(place), reply)
        };
        let threaded = "concurrent-gets --seed 7 --threads 1 --gets 4 --limit-ms 1000";
        let script = [
            said(&line("fill"), format!("ok fill={stored} us={}", us(4))),
            published(0, 1),
            said(&line("get"), format!("ok get={first} us={}", us(5))),
            said(&line("miss"), "ok miss=255.7:Missing us=1000".to_owned()),
            said(threaded, format!("ok concurrent=1/4;{tally} us=")),
            said(
                "status",
                format!(
                    "ok {kept} get={first} miss=255.7:Missing put=100.9:Published session=100.9:0:{was}:1.8 peers={},{}",
                    serving(0, 1, 1, 1, 8),
                    idle()
                ),
            ),
            said("?", result(None, "warm", None)),
            said("!restart", String::new()),
            published(1, 2),
            said(&line("get"), format!("ok get={warm} us={}", us(6))),
            said(
                "status",
                format!(
                    "ok {kept} first_hit_us=8000 get={warm} miss=255.7:Missing put=100.9:Published,101.9:Published session=100.9:0:{was}:1.8,101.9:0:{restarted}:1.9 peers={},{}",
                    serving(0, 2, 2, 1, 9),
                    idle()
                ),
            ),
            said("?--arm restart", result(None, "warm", Some(8))),
            said("?", result(Some("check:session"), "warm", None)),
            said("!takeover", String::new()),
            published(2, 2),
            said(&line("get"), format!("ok get={cold} us={}", us(7))),
            said(
                "status",
                format!(
                    "ok {kept} first_hit_us=14000 get={cold} miss=255.7:Missing put=100.9:Published,101.9:Published,102.9:Published session=101.9:0:{restarted}:1.9,102.9:1:{took}:2.1 peers={},{}",
                    sessionless(2, 4),
                    serving(1, 1, 1, 2, 1)
                ),
            ),
            said("?--arm takeover", result(None, "cold", Some(14))),
        ];
        replied(&scene, &script);
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// What the service states of an owner it did not read alike twice, and
    /// which misses its `get` passes, over the stand-in's scripted owner in
    /// one `serve` of two peers, each reply written by hand as in the
    /// exercise's case.
    ///
    /// Ahead of the first fill the owner holds nothing and the start saw no
    /// change, so a get fails on the fill set's four misses, and behind the
    /// first put a get that reads the fill set and misses that put fails
    /// as well. A put whose endpoint's row holds another session behind its
    /// completion than ahead of its submit, and whose limit leaves no time
    /// for a further attempt, states its endpoint and no session,
    /// `101.9:0:-:-`: the stand-in's act `moved` activates a session
    /// between the two reads, and under the put's limit of 6 ms its one
    /// attempt ends 1 ms into the step, where the rest of 5 ms would reach
    /// the limit itself. Neither the put ahead of it nor the
    /// put behind it shows a change against it, since one of the two owners
    /// was not read whole: the get behind each leaves no `first_hit_us`. So
    /// the get behind a takeover that no put met fails on its first miss: a
    /// start that saw no change passes none. The takeover's first request,
    /// a `miss`, meets the owner that is gone and fails. A put by the owner
    /// that took over then shows the change, and the get behind it passes
    /// the misses of what was put ahead of it; a second put ahead of that
    /// get took the first hit's instant away, so the status states none.
    /// The act `reopened` moves the tenure's epoch alone: the put behind it
    /// shows a change, and `first_hit_us` is 11,000: the put, a first get
    /// that the owner was unavailable to, the 1 ms the service waits ahead
    /// of offering that get again, and the eight gets up to the first that
    /// reads an object, also behind a second get. A get behind a further
    /// takeover reads no object and takes the instant of the put that met
    /// it, so a get behind a new fill states no `first_hit_us`; that
    /// takeover's owner holds nothing, and the get fails on the miss of the
    /// put that stands behind the change the start
    /// saw. Last, the first put's object is put again behind a change, and
    /// the stand-in's act `gets` makes its first get miss where its second
    /// reads it: the get fails, since an object put from the change on is
    /// one the owner holds. A put at another endpoint than the put before
    /// it shows a change though its own session was not read alike twice:
    /// behind a takeover under the act `moved`, and under a limit of 12 ms,
    /// which leaves no rest behind its second attempt, whose end stands
    /// 7 ms into the step, the status states that put
    /// with no session, the get behind it passes every miss of what stood
    /// ahead of it, and `first_hit_us` is 20,000. A put whose submit is
    /// refused then takes that figure out of the status, as a put that
    /// publishes does.
    ///
    /// The case rejects a session read behind the completion alone, a put
    /// that is put again behind such a read where its limit leaves no time
    /// for the rest, a
    /// change read against an owner that was not read, on either side, at
    /// one endpoint, a change that asks both sessions read where the
    /// endpoints differ, a change read from the nonce or the endpoint
    /// alone, a get that passes a miss of the fill set or of a put with no
    /// change seen, the miss of a put from the change on, or the miss of an
    /// object by its first place alone, a get that is offered again behind
    /// the 5 ms of a put's rest, a `first_hit_us` that the next put leaves
    /// standing, whether it publishes or not, or a later get counts anew,
    /// and an instant that a get with no object read leaves for the next
    /// get.
    #[test]
    fn a_put_states_no_session_it_did_not_read_twice_and_a_get_passes_no_miss_from_the_change_on() {
        let scene = Scene::made();
        let put = |place: u8, limit: u32| {
            format!("put --seed 7 --cycle 2 --place {place} --limit-ms {limit}")
        };
        let read = |place: u8| complete(&scene.own, 100 + place, 9, 30_000);
        let us = |count: usize| vec!["1000"; count].join(",");
        let each = |count: u8, ending: &str| {
            let stated = |place: u8| format!("10{place}.9:{ending}");
            (0..count).map(stated).collect::<Vec<_>>().join(",")
        };
        let (fill, missing) = (filled(&scene.own), |count: u8| each(count, "Missing:-"));
        let stored = "fill=1.7:Published,2.7:Published,3.7:Published,4.7:Published";
        let missed = "1.7:Missing:-,2.7:Missing:-,3.7:Missing:-,4.7:Missing:-";
        let gone = "failed code=check:miss miss=255.7:Failed us=1000";
        let puts = |count: u8| format!("put={}", each(count, "Published"));
        let two = format!("{fill},{},{}", read(0), read(1));
        let warm = format!("{two},{}", read(2));
        let cold = format!("{missed},{},{},{}", missing(3), read(3), read(4));
        let colder = format!("{cold},{}", read(5));
        let emptied = format!("{fill},{}", missing(7));
        let (first, moved, took) = (nonce(0, 1), nonce(0, 2), nonce(1, 1));
        let (get, miss) = (
            "get --seed 7 --limit-ms 1000",
            "miss --seed 7 --limit-ms 1000",
        );
        let said = |line: &str, reply: String| (line.to_owned(), reply);
        // A put that is published, under its limit in milliseconds.
        let within = |place: u8, attempts: u8, limit: u32| {
            let reply = format!("ok put=10{place}.9:Published us=1000 attempts={attempts}");
            (put(place, limit), reply)
        };
        let published = |place: u8, attempts: u8| within(place, attempts, 1000);
        // The last get of the case, and what its status holds behind that get's fact.
        let last = format!("{missed},{},100.9:Missing:-,{}", missing(7), read(8));
        let owners = format!(
            "session=100.9:1:{took}:4.1,108.9:0:-:- peers={},{}",
            serving(0, 5, 2, 5, 2),
            sessionless(3, 4)
        );
        let kept = format!(
            "miss=255.7:Failed {},100.9:Published,108.9:Published",
            puts(7)
        );
        let script = [
            said(
                get,
                format!("failed code=check:get get={missed} us={}", us(4)),
            ),
            said(
                "fill --seed 7 --limit-ms 1000",
                format!("ok {stored} us={}", us(4)),
            ),
            published(0, 1),
            said("!gets:read,read,read,read,missing,read", String::new()),
            said(
                get,
                format!(
                    "failed code=check:get get={fill},100.9:Missing:- us={}",
                    us(5)
                ),
            ),
            said("!moved", String::new()),
            within(1, 1, 6),
            said(get, format!("ok get={two} us={}", us(6))),
            said(
                "status",
                format!(
                    "ok {stored} get={two} {} session=100.9:0:{first}:1.8,101.9:0:-:- peers={},{}",
                    puts(2),
                    serving(0, 2, 2, 1, 9),
                    idle()
                ),
            ),
            published(2, 1),
            said(get, format!("ok get={warm} us={}", us(7))),
            said(
                "status",
                format!(
                    "ok {stored} get={warm} {} session=101.9:0:-:-,102.9:0:{moved}:1.9 peers={},{}",
                    puts(3),
                    serving(0, 2, 2, 1, 9),
                    idle()
                ),
            ),
            said("!takeover", String::new()),
            said(miss, gone.to_owned()),
            said(
                get,
                format!(
                    "failed code=check:get get={missed},{} us={}",
                    missing(3),
                    us(7)
                ),
            ),
            published(3, 1),
            published(4, 1),
            said(get, format!("ok get={cold} us={}", us(9))),
            said(
                "status",
                format!(
                    "ok {stored} get={cold} miss=255.7:Failed {} session=103.9:1:{took}:2.1,104.9:1:{took}:2.1 peers={},{}",
                    puts(5),
                    sessionless(2, 4),
                    serving(1, 1, 1, 2, 1)
                ),
            ),
            said("!reopened gets:unavailable,read", String::new()),
            published(5, 1),
            said(get, format!("ok get={colder} us={}", us(10))),
            said(get, format!("ok get={colder} us={}", us(10))),
            said(
                "status",
                format!(
                    "ok {stored} first_hit_us=11000 get={colder} miss=255.7:Failed {} session=104.9:1:{took}:2.1,105.9:1:{took}:2.2 peers={},{}",
                    puts(6),
                    sessionless(2, 4),
                    serving(1, 2, 1, 2, 2)
                ),
            ),
            said("!takeover", String::new()),
            published(6, 2),
            said("!takeover", String::new()),
            said(
                get,
                format!(
                    "failed code=check:get get=1.7:Failed:-,2.7:Missing:-,3.7:Missing:-,4.7:Missing:-,{} us={}",
                    missing(7),
                    us(11)
                ),
            ),
            said(
                get,
                format!(
                    "failed code=check:get get={missed},{} us={}",
                    missing(7),
                    us(11)
                ),
            ),
            said(
                "fill --seed 7 --limit-ms 1000",
                format!("ok {stored} us={}", us(4)),
            ),
            said(
                get,
                format!("failed code=check:get get={emptied} us={}", us(11)),
            ),
            said(
                "status",
                format!(
                    "ok {stored} get={emptied} miss=255.7:Failed {} session=105.9:1:{took}:2.2,106.9:0:{first}:3.1 peers={},{}",
                    puts(7),
                    sessionless(3, 4),
                    serving(1, 3, 1, 4, 1)
                ),
            ),
            published(0, 1),
            said("!gets:read,read,read,read,missing,read", String::new()),
            said(
                get,
                format!(
                    "failed code=check:get get={emptied},{} us={}",
                    read(0),
                    us(12)
                ),
            ),
            said("!takeover moved", String::new()),
            within(8, 2, 12),
            said(get, format!("ok get={last} us={}", us(13))),
            said(
                "status",
                format!("ok {stored} first_hit_us=20000 get={last} {kept} {owners}"),
            ),
            said("!puts:refused", String::new()),
            said(
                &put(9, 1000),
                "failed code=check:put put=109.9:RefusedInvalid us=0 attempts=1".to_owned(),
            ),
            said(
                "status",
                format!("ok {stored} get={last} {kept},109.9:RefusedInvalid {owners}"),
            ),
        ];
        replied(&scene, &script);
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// Where the step `put` puts again and where it ends, over the
    /// stand-in's scripted owner, whose act `puts` lists the endings of the
    /// puts behind it. Each reply is written by hand, and each time follows
    /// from the owner's clock.
    ///
    /// A put that is published under one session at both of the step's
    /// reads ends at its one attempt. A put of 24 ms
    /// whose attempts end failed, failed, failed with no status and then
    /// unknown rests 5 ms behind each of the first three and ends with
    /// `attempts=4`: the attempts end 1, 7, 13 and 19 ms into the step, and
    /// a fifth would begin at the limit itself, where the step submits
    /// nothing. Its reply holds the last attempt's `Unknown` and
    /// `refused=26`, the owner's status of the latest attempt that ended
    /// failed with one, which is the second. A put that failed and is then
    /// published passes with `attempts=2` and no `refused`. A put that the
    /// owner was unavailable to is offered again inside its one attempt,
    /// behind 1 ms: it ends published with `attempts=1`, and the status
    /// states the session that was activated meanwhile, which the rows
    /// ahead of its last submit held. A put whose submit is refused, and
    /// puts that end stopped and contained, each end the step at one
    /// attempt. Last, the act `spent` leaves the serving endpoint's row
    /// with no session, so each attempt of the put behind it is published
    /// with no session read, and the step puts it again to its limit: under
    /// 18 ms its attempts end 1, 7 and 13 ms into the step, a fourth would
    /// begin at the limit itself, and the reply counts `attempts=3`. The
    /// status states that put's endpoint and no session. That the owner
    /// publishes under a row with no session is the script's: the engine's
    /// client refuses a put while it holds no active session.
    ///
    /// The case rejects a put that ends at its first failure or submits a
    /// further attempt at its limit or past it, a put that does not rest
    /// or rests 1 ms, a count of submits in the place of attempts, a reply
    /// that states the status of the
    /// first failed attempt or of the last attempt alone, that loses the
    /// status behind a failed attempt that states none, or states one
    /// behind a put that was published, a put again behind a submit that
    /// was refused or an attempt that ended stopped or contained, rows read
    /// once an attempt and not ahead of each submit, a session stated
    /// from a row that holds none, and a put that is put again only where
    /// its two reads of the row differ, which ends the last put at one
    /// attempt.
    #[test]
    fn a_put_puts_again_to_its_limit_and_ends_at_once_where_it_is_refused_stopped_or_contained() {
        let scene = Scene::made();
        let put = |place: u8, limit: u32| {
            format!("put --seed 7 --cycle 2 --place {place} --limit-ms {limit}")
        };
        let said = |line: String, reply: &str| (line, reply.to_owned());
        let act = |act: &str| (act.to_owned(), String::new());
        let facts = "put=100.9:Published,101.9:Unknown,102.9:Published,103.9:Published,104.9:RefusedInvalid,105.9:Stopped,106.9:Contained,107.9:Published";
        let status = format!(
            "ok {facts} session=103.9:0:{}:1.9,107.9:0:-:- peers={},{}",
            nonce(0, 2),
            sessionless(2, 3),
            idle()
        );
        let script = [
            said(put(0, 1000), "ok put=100.9:Published us=1000 attempts=1"),
            act("!puts:failed,failed,unstated,unknown"),
            said(
                put(1, 24),
                "failed code=check:put put=101.9:Unknown us=1000 attempts=4 refused=26",
            ),
            act("!puts:failed,published"),
            said(put(2, 1000), "ok put=102.9:Published us=1000 attempts=2"),
            act("!puts:unavailable,published"),
            said(put(3, 1000), "ok put=103.9:Published us=1000 attempts=1"),
            act("!puts:refused,published"),
            said(
                put(4, 1000),
                "failed code=check:put put=104.9:RefusedInvalid us=0 attempts=1",
            ),
            act("!puts:stopped"),
            said(
                put(5, 1000),
                "failed code=check:put put=105.9:Stopped us=1000 attempts=1",
            ),
            act("!puts:contained"),
            said(
                put(6, 1000),
                "failed code=check:put put=106.9:Contained us=1000 attempts=1",
            ),
            act("!spent puts:published"),
            said(put(7, 18), "ok put=107.9:Published us=1000 attempts=3"),
            said("status".to_owned(), &status),
        ];
        replied(&scene, &script);
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// A put that was published under a session the step did not read is
    /// put again, and the last attempt that ended published stands ahead
    /// of each later one that did not, over the stand-in's scripted owner
    /// in one `serve` of two peers, each reply written by hand as in the
    /// exercise's case.
    ///
    /// The road: the fill and a first put; then the owner at endpoint 0
    /// keeps none of its objects, and a session is activated there between
    /// the second put's read of the rows ahead of its submit and its read
    /// behind the completion. The stand-in's acts `cold` and `moved` give
    /// the two together. The stand-in keeps the object and ends the put
    /// published ahead of the new session, so the case holds two reads
    /// around a published put that differ, boot 1 of the owner boot nonce
    /// at the tenure 1.8 ahead and boot 2 at 1.9 behind, and not which of
    /// the two sessions' owners published. The limit of 1 s leaves time,
    /// so the step rests 5 ms and puts the object again; the second
    /// attempt holds one session at both reads, and the reply counts
    /// `attempts=2`. Under the act `same` the stand-in holds the second
    /// submit to the first: one key, version 1, the same two lengths and
    /// the same bytes. The put before it stated another session at that
    /// endpoint, so the start sees an owner change. The `get` behind the
    /// put passes five misses, of the fill set and of the first put, and
    /// reads the second put's object whole. The status states the later
    /// session for that put and `first_hit_us=13000`: the two attempts of
    /// 1 ms, the rest of 5 ms between them, and six gets of 1 ms up to the
    /// first that reads an object.
    ///
    /// Then the third put, under a limit of 18 ms. Under `moved` its first
    /// attempt is published with no session read, and the act `puts` ends
    /// its second attempt failed with the owner's status 25 and each later
    /// one unknown, which names no deciding endpoint. The attempts end 1,
    /// 7 and 13 ms into the step, and a fourth would begin at the limit
    /// itself. The reply is the published attempt's: `ok` with
    /// `Published`, `attempts=3` and no `refused`, and the status states
    /// that attempt's endpoint, which the last attempt did not name, and
    /// no session.
    ///
    /// The fourth put, under 1 s. Two acts `moved` leave each of its first
    /// two attempts published with no session read, the first in 1 ms and
    /// the second, under the ending `slow`, in 2 ms, and its third submit
    /// is refused, which ends the step with time left. The reply holds the
    /// second publication's time, `us=2000`, and `attempts=3`, and the
    /// status that put's endpoint and no session. Under `same` the three
    /// submits hold one key, version, lengths and bytes.
    ///
    /// The case rejects a `put` that returns at its first attempt that
    /// ended published, whatever it read of that attempt's session: its
    /// reply to the second put counts `attempts=1`, its status states
    /// `101.9:0:-:-`, and its `get` reads `failed` with `check:get` over
    /// the five misses. It rejects as well a put that returns its last
    /// attempt's ending where an earlier attempt published, one that
    /// states a `refused` beside a put that published, one that loses the
    /// published attempt's owner behind a later attempt, one that states
    /// the session of the row behind the completion alone, one that notes
    /// that an attempt published and takes the endpoint or the time of its
    /// last attempt, one that keeps its first published attempt in the
    /// place of its latest, and one that puts another object or another
    /// version at a further attempt.
    #[test]
    fn a_put_published_under_a_session_it_did_not_read_is_put_again_and_its_published_attempt_stands()
     {
        let scene = Scene::made();
        let put = |place: u8, limit: u32| {
            format!("put --seed 7 --cycle 2 --place {place} --limit-ms {limit}")
        };
        let us = |count: usize| vec!["1000"; count].join(",");
        let said = |line: &str, reply: String| (line.to_owned(), reply);
        let stored = "fill=1.7:Published,2.7:Published,3.7:Published,4.7:Published";
        let missed = "1.7:Missing:-,2.7:Missing:-,3.7:Missing:-,4.7:Missing:-";
        let read = complete(&scene.own, 101, 9, 30_000);
        let cold = format!("{missed},100.9:Missing:-,{read}");
        let (first, successor) = (nonce(0, 1), nonce(0, 2));
        let script = [
            said(
                "fill --seed 7 --limit-ms 1000",
                format!("ok {stored} us={}", us(4)),
            ),
            said(
                &put(0, 1000),
                "ok put=100.9:Published us=1000 attempts=1".to_owned(),
            ),
            said("!cold moved same", String::new()),
            said(
                &put(1, 1000),
                "ok put=101.9:Published us=1000 attempts=2".to_owned(),
            ),
            said(
                "get --seed 7 --limit-ms 1000",
                format!("ok get={cold} us={}", us(6)),
            ),
            said(
                "status",
                format!(
                    "ok {stored} first_hit_us=13000 get={cold} put=100.9:Published,101.9:Published session=100.9:0:{first}:1.8,101.9:0:{successor}:1.9 peers={},{}",
                    serving(0, 2, 2, 1, 9),
                    idle()
                ),
            ),
            said("!moved puts:published,failed,unknown", String::new()),
            said(
                &put(2, 18),
                "ok put=102.9:Published us=1000 attempts=3".to_owned(),
            ),
            said(
                "status",
                format!(
                    "ok {stored} get={cold} put=100.9:Published,101.9:Published,102.9:Published session=101.9:0:{successor}:1.9,102.9:0:-:- peers={},{}",
                    serving(0, 3, 3, 1, 10),
                    idle()
                ),
            ),
            said(
                "!moved moved same puts:published,slow,refused",
                String::new(),
            ),
            said(
                &put(3, 1000),
                "ok put=103.9:Published us=2000 attempts=3".to_owned(),
            ),
            said(
                "status",
                format!(
                    "ok {stored} get={cold} put=100.9:Published,101.9:Published,102.9:Published,103.9:Published session=102.9:0:-:-,103.9:0:-:- peers={},{}",
                    serving(0, 5, 5, 1, 12),
                    idle()
                ),
            ),
        ];
        replied(&scene, &script);
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// The step's limit bounds the submit of a further attempt and not the
    /// step's return: a put whose rest ends behind its limit ends at one
    /// attempt, and nothing more is lent, over the stand-in's scripted
    /// owner in one `serve` of two peers, each reply written by hand from
    /// the owner's clock.
    ///
    /// Two puts stand under one limit of 8 ms, each under the act `moved`,
    /// so the first attempt of each ends 1 ms into its step, published with
    /// no session read, and the rest of 5 ms fits ahead of the limit. The
    /// first put's rest ends when it was asked to, 6 ms in: the step puts
    /// again, its second attempt holds one session at both reads, and the
    /// reply counts `attempts=2`. Under the act `late` the second put's
    /// rest ends 3 ms late, 9 ms into the step and past the limit. The step
    /// reads the clock again behind the rest and submits nothing: the reply
    /// is the one attempt's, `attempts=1`, the status states that put with
    /// no session, and the stand-in, which ends the process at a lend
    /// behind that wait, saw none.
    ///
    /// The case rejects a put that submits a further attempt behind a rest
    /// that ended at its limit or past it, as one that reads the clock
    /// ahead of the rest alone, and a put that makes no further attempt
    /// under a limit that its rest fits in.
    #[test]
    fn a_wake_behind_the_limit_ends_the_put_at_one_attempt_and_no_further_lend_is_made() {
        let scene = Scene::made();
        let put = |place: u8| format!("put --seed 7 --cycle 2 --place {place} --limit-ms 8");
        let said = |line: &str, reply: String| (line.to_owned(), reply);
        let script = [
            said("!moved", String::new()),
            said(
                &put(0),
                "ok put=100.9:Published us=1000 attempts=2".to_owned(),
            ),
            said("!moved late:3000", String::new()),
            said(
                &put(1),
                "ok put=101.9:Published us=1000 attempts=1".to_owned(),
            ),
            said(
                "status",
                format!(
                    "ok put=100.9:Published,101.9:Published session=100.9:0:{}:1.9,101.9:0:-:- peers={},{}",
                    nonce(0, 2),
                    serving(0, 3, 3, 1, 10),
                    idle()
                ),
            ),
        ];
        replied(&scene, &script);
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// The key file is held to its rule ahead of any effect: each state
    /// below ends either program at 1 with the rule's reason and no start
    /// asked, and leaves a record of the state directory to stand, where
    /// the line with the scene's own key file reaches the start. The
    /// states: a file its group or others can read or write, a directory
    /// above the file that its group can write, a link above the file and
    /// at its own name, a separator behind its name, a path of a proc file
    /// system and one of a file system outside the rule's list, a file of
    /// one byte more than the bound, where one of the bound's bytes is read
    /// whole and refused for its line, another principal's line, a
    /// second line, a key of 62 digits, and one of 64 with a letter that is
    /// no digit. The two owners' clauses take a second user, which no case
    /// has: another user's file, and an owner that reads as the kernel's
    /// overflow user ID.
    #[test]
    fn the_key_file_is_refused_in_each_state_of_its_rule_ahead_of_any_start() {
        let scene = Scene::made();
        let at = |name: &str| scene.own.join(name);
        let key = format!("7={}\n", "5a".repeat(32));
        fs::create_dir(at("wide")).expect("the directory is made");
        keyed(&at("wide/key"), &key, 0o600);
        fs::set_permissions(at("wide"), fs::Permissions::from_mode(0o770)).expect("its mode");
        keyed(&at("state/key"), &key, 0o600);
        scene.seeded();
        symlink(&scene.state, at("linked")).expect("the link above the file is made");
        symlink(&scene.key, at("link")).expect("the link at the file's name is made");
        keyed(&at("other"), &format!("8={}\n", "5a".repeat(32)), 0o600);
        keyed(&at("two"), &format!("{key}{key}"), 0o600);
        keyed(&at("short"), &format!("7={}\n", "5a".repeat(31)), 0o600);
        keyed(&at("letter"), &format!("7={}5g\n", "5a".repeat(31)), 0o600);
        let mode = "a mode of its path is open to another user";
        let link = "an entry of its path does not stand, or is a link or of another kind";
        let line = "it does not hold the one line of the words' principal";
        let proc = "its path reads a proc file system";
        let size = "it cannot be read or holds more than 65,536 bytes";
        let mut states = vec![
            (at("wide/key"), mode),
            (at("linked/key"), link),
            (at("link"), link),
            (format!("{}/", scene.key.display()).into(), link),
            ("/proc/self/status".into(), proc),
            ("/sys/kernel/mm/hugepages/key".into(), OTHER),
            (at("other"), line),
            (at("two"), line),
            (at("short"), line),
            (at("letter"), line),
        ];
        for bits in [0o640, 0o604, 0o620, 0o602] {
            keyed(&at(&format!("mode {bits:o}")), &key, bits);
            states.push((at(&format!("mode {bits:o}")), mode));
        }
        for (name, bytes, reason) in [("most", 65_536, line), ("over", 65_537, size)] {
            keyed(&at(name), &"7".repeat(bytes), 0o600);
            states.push((at(name), reason));
        }
        for (path, reason) in states {
            for (program, name) in [(reload(), "c_reload"), (client(), "c_client")] {
                let said = format!("{name}: --key-file: {reason}\n");
                let run = ran(program, &scene.words(&path));
                assert_eq!(run, (Some(1), String::new(), said), "{path:?}");
            }
        }
        scene.kept(&["end", "key"], "the key file's states");
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// The pages `serve` takes as the arena's backing are the cache crate's
    /// validator's for the same pools and page size. A program of the
    /// case's own, [`PROBE`], prints the C figure for a start's words, and
    /// the case holds it to `BufferConfig::validate` and to a figure worked
    /// by hand, for three sets: the scene's, whose pools fill nine pages
    /// with no padding; pools out of the order of their kinds that the
    /// layout pads to three pages, where the sum of their bytes and their
    /// layout in the words' order give two; and pools of the 1 GiB page.
    #[test]
    fn the_arena_s_backing_pages_in_c_are_the_validator_s_for_the_same_words() {
        let scene = Scene::made();
        let probe = probed(&scene.own, PROBE);
        let names =
            "read-response receive-write maintenance packet-receive packet-header reservation";
        let names = names.split(' ').collect::<Vec<_>>();
        let words = scene.words(&scene.key);
        let sets = "2M 9 read-response:1x16384 packet-receive:1024x16384 packet-header:508x4096
2M 3 packet-receive:1x2097152 read-response:1x4096 packet-header:1x4096
1G 2 reservation:1x1073741824 read-response:3x1048576";
        for set in sets.lines() {
            let pools = set.split(' ').collect::<Vec<_>>();
            let (page, pages, pools) = (pools[0], pools[1], &pools[2..]);
            let spec = |pool: &&str| {
                let (name, size) = pool.split_once(':').expect("a kind");
                let (count, bytes) = size.split_once('x').expect("a count");
                let kind = names.iter().position(|held| *held == name);
                let kind = PoolKind::ALL[kind.expect("its kind")];
                let (count, buffer_len) = (count.parse().expect("a count"), bytes.parse());
                let buffer_len = buffer_len.expect("a length");
                PoolSpec {
                    kind,
                    count,
                    buffer_len,
                }
            };
            let specs = pools.iter().map(spec).collect::<Vec<_>>();
            let hugepage = [HugepageSize::TwoMiB, HugepageSize::OneGiB][usize::from(page == "1G")];
            let nodes = NodeMask::from_nodes(&[0]).expect("a node");
            let config = BufferConfig {
                hugepage,
                nodes,
                pools: &specs,
            };
            let valid = config.validate().expect("the validator takes the pools");
            let valid = (valid.backing_len() / hugepage.bytes()).to_string();
            assert_eq!(valid, pages, "the validator's pages for: {set}");
            let more = format!("--page {page} --pool {}", pools.join(" --pool "));
            let kept = |pair: &&[String]| pair[0] != "--pool" && pair[0] != "--page";
            let line = words[1..].chunks(2).filter(kept).flatten().cloned();
            let line = line
                .chain(more.split(' ').map(str::to_owned))
                .collect::<Vec<_>>();
            let printed = (Some(0), format!("{valid}\n"), String::new());
            assert_eq!(ran(&probe, &line), printed, "the C figure: {set}");
        }
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    #[test]
    fn the_overflow_user_id_in_c_is_read_from_a_proc_file_system_alone() {
        let scene = Scene::made();
        let probe = probed(&scene.own, OVERFLOW);
        let (kernel, copy) = ("/proc/sys/kernel/overflowuid", scene.own.join("copy"));
        let bytes = fs::read(kernel).expect("the kernel's overflow file is read");
        fs::write(&copy, bytes).expect("the copy is written");
        let path = |path: &Path| path.to_str().expect("the path is text").to_owned();
        let refused = "the kernel's overflow user ID gives no rule of owner";
        for (source, printed) in [(path(&copy), refused), (kernel.to_owned(), "opened")] {
            let run = ran(&probe, &[source.clone(), path(&scene.key)]);
            let expected = (Some(0), format!("{printed}\n"), String::new());
            assert_eq!(run, expected, "the overflow source {source}");
        }
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }

    /// Each value of [`STATED`] stands once in its Rust source, as the
    /// whole line the table states, and once in its C source, as the whole
    /// line that follows it: a Rust line that changes fails here until its
    /// row moves, and the row holds the C line to change beside it.
    #[test]
    fn each_value_the_programs_state_again_stands_once_in_its_rust_source_and_once_in_c() {
        let stands = |path: PathBuf, line: &str| {
            let text = fs::read_to_string(&path);
            let text = text.unwrap_or_else(|error| panic!("{path:?}: {error}"));
            text.lines().filter(|held| held.trim() == line).count()
        };
        for row in STATED.lines() {
            let parts: Vec<&str> = row.split(" :: ").collect();
            let [rust, declared, c, follows] = parts[..] else {
                panic!("`{row}` holds no four parts");
            };
            let declaring = shipped::crate_dir().join("../kestrike/src").join(rust);
            assert_eq!(stands(declaring, declared), 1, "`{declared}` in {rust}");
            let stating = shipped::crate_dir().join("native").join(c);
            assert_eq!(stands(stating, follows), 1, "`{follows}` in {c}");
        }
    }

    /// `stop` runs its words as a child and judges what they leave, by the
    /// hosted `stop`'s rule. It ends at 0 only where the words ended at 0,
    /// a whole `ready` record named a run ahead of them and no `end` record
    /// stood, the `end` record behind them is the writer's and that run's,
    /// its first and second counts equal the `ready` record's,
    /// its verdict is `ok=true`, and the host's free hugepages, which the
    /// case reads from the kernel's own file, are the record's first count;
    /// on a host with no free page of any pool no record passes, and the
    /// passing states read the host's count as their reason. It reads the
    /// record behind the exit of the lock's holder: words that leave a
    /// holder of the entry the first `stop` made, which writes the record a
    /// second later, pass as well, and words that leave a holder beside a
    /// `ready` record of another run end at 1 at once. Each other state ends
    /// at 1 with its
    /// reason: words that end at 3, with and without a record standing, a
    /// record that stood ahead of the words, a record of another run, a
    /// stage held, a first count of one page more than the host's, a
    /// record of 1,024, 1,013 and 1,014 pages over a backing of nine, of
    /// which one came back, where one of 1,022 passes on to the host's
    /// count, a record that is not the writer's (cut ahead of its last line
    /// feed, a pair given twice, a pair left out, another format, the
    /// hosted program's among them, a shortfall that is not the first count
    /// less the third, a verdict that its own rule does not give again,
    /// over a third count above the first among them), one its group can
    /// write, no record, a `ready`
    /// record cut ahead of its last line feed, and a state directory its
    /// group can write or on a
    /// file system outside the rule of owner's list. Where the host's count
    /// moved during the case, each failure says so first.
    /// `stop` exits with status 1 if either `ready` count differs from its
    /// counterpart in an otherwise passing `end` record.
    /// Each row testing a later check writes `ready` counts that match the
    /// first two `end` counts so `stop` reaches that check.
    ///
    /// The records' runs are of the kernel's form, which a `serve` gives
    /// its run. A `ready` record whose run is of another form, one sign, 37
    /// signs or upper-case digits, is no writer's, so a `stop` over it and
    /// an `end` record of the same run that would pass ends at 1 as over
    /// no whole `ready` record, and so does one over a `ready` record whose
    /// time of the start stands behind a zero, `start_us=05`, which no
    /// `serve` prints. At a record's boundary of 512 bytes, a run
    /// long enough that the `end` record's pairs hold one byte more than
    /// fits is cut where the record's bound cuts it: under a `ready` record
    /// of that run the cut record ends the `stop` at 1 as over no whole
    /// `ready` record, and under a whole `ready` record of another run as
    /// over no whole `end` record, where a whole record of a run one sign
    /// shorter, which fills the bound, is read as another start's.
    ///
    /// Those rows reject the comparison of two cut texts: a `stop` that
    /// writes the record again into the bound's bytes, unread of whether
    /// the pairs fitted, and takes a stored record that is cut at the same
    /// byte for the writer's, which passes the first of them on to the
    /// host's count and reads the second as another start's. They reject a
    /// bound one byte short, which refuses the record that fills it, a
    /// `stop` that notes a run of any form, and one that takes the time of
    /// the start as any text.
    #[test]
    fn stop_runs_its_words_and_judges_the_end_record_they_leave_by_the_host_s_count() {
        let scene = Scene::made();
        let [a, b] = RUNS;
        let (state, end) = (scene.state.to_str().expect("text"), scene.state.join("end"));
        let pools = Path::new("/sys/kernel/mm/hugepages");
        let count = |pool: &str| {
            let free = fs::read_to_string(pools.join(pool).join("free_hugepages"));
            let free = free.expect("its count").trim().parse::<u64>();
            free.expect("a number")
        };
        let pool = entries(pools).into_iter().max_by_key(|pool| count(pool));
        let pool = pool.expect("a hugepage pool");
        let (size, free) = (
            pool.strip_prefix("hugepages-").expect("its name"),
            count(&pool),
        );
        // A start's second count is below its first, so no record passes for a pool with no free page.
        let first = free.max(1);
        let record = |run: &str, held: &str, counts: [u64; 3], backing: u64, verdict: &str| {
            let short = counts[0] as i64 - counts[2] as i64;
            let [first, second, third] = counts.map(|pages| format!("{size}:{pages}"));
            let facts = format!("run={run}\nready=true\nfailed=none\nheld={held}");
            let counts = format!("first={first}\nsecond={second}\nthird={third}");
            let last = format!("backing={backing}\nshortfall={short}\nok={verdict}\n");
            format!("format=c1\nword=serve\n{facts}\n{counts}\n{last}")
        };
        let noted = |run: &str, first: u64, second: u64| {
            let counts = format!("first={size}:{first}\nsecond={size}:{second}");
            let ready = format!("format=c1\nword=serve\nrun={run}\n{counts}\nstart_us=5\n");
            fs::write(scene.state.join("ready"), &ready).expect("the ready record stands");
            ready
        };
        let ready = noted(a, first, first - 1);
        let stop = |script: &str| {
            let words = ["stop", "--state", state, "--", "/bin/sh", "-c", script];
            let (status, _, err) = ran(client(), &words.map(str::to_owned));
            let _ = fs::remove_file(&end);
            (status, err)
        };
        let leaves = |record: &str| format!("printf '%s' '{record}' > '{state}/end'");
        let failed = |reason: &str| (Some(1), format!("c_client: {reason}\n"));
        let other = "the host's free hugepages are not the count ahead of the start: ";
        let other = failed(&format!("{other}{size}:{free}"));
        let passes = |count: u64| {
            if count == free {
                (Some(0), String::new())
            } else {
                other.clone()
            }
        };
        let near = [first, first - 1, first];
        let whole = record(a, "none", near, 1, "true");
        let leaving = leaves(&whole);
        let held = format!("exec 9<'{state}/c_client.lock'; flock 9; (sleep 1; {leaving}) &");
        let mut runs = vec![
            (stop(&leaving), passes(first)),
            (stop(&held), passes(first)),
        ];
        let replaced = ready.replace(a, b);
        let taken = "exec 9<'{state}/c_client.lock'; flock 9; (sleep 1) & printf '%s' '{replaced}'";
        let taken = taken
            .replace("{state}", state)
            .replace("{replaced}", &replaced);
        let theirs = failed("another start than the noted one holds the state directory");
        runs.push((stop(&format!("{taken} > '{state}/ready'")), theirs));
        fs::write(scene.state.join("ready"), &ready).expect("the ready record stands");
        let unrun = failed("the stop's words did not run to an exit at 0");
        runs.push((stop("exit 3"), unrun.clone()));
        fs::write(&end, &whole).expect("a record stands");
        runs.push((stop("exit 3"), unrun));
        fs::write(&end, &whole).expect("a record stands");
        let stood = "an end record stood ahead of the stop's words: no served start was up";
        runs.push((stop("true"), failed(stood)));
        let another = failed("the end record is another start's than the one that was up");
        let theirs = record(b, "none", near, 1, "true");
        runs.push((stop(&leaves(&theirs)), another.clone()));
        let unfreed = failed("the end record reads no stop that freed");
        let stage = record(a, "3", near, 1, "false");
        runs.push((stop(&leaves(&stage)), unfreed.clone()));
        let counts = "the ready and end records of the run disagree on their counts";
        noted(a, first + 1, first - 1);
        runs.push((stop(&leaving), failed(counts)));
        let more = record(a, "none", [first + 1, first - 1, first + 1], 1, "true");
        runs.push((stop(&leaves(&more)), other.clone()));
        noted(a, first, first);
        runs.push((stop(&leaving), failed(counts)));
        // Eleven pages left the pool over a backing of nine: one came back, and then nine.
        noted(a, 1024, 1013);
        let short = record(a, "none", [1024, 1013, 1014], 9, "false");
        runs.push((stop(&leaves(&short)), unfreed));
        let back = record(a, "none", [1024, 1013, 1022], 9, "true");
        runs.push((stop(&leaves(&back)), passes(1024)));
        noted(a, first, first - 1);
        let none = failed("the state directory holds no whole end record");
        let unwritten = [
            whole.trim_end().to_owned(),
            whole.replace("ok=true\n", "ok=true\nok=true\n"),
            whole.replace("failed=none\n", ""),
            whole.replace("format=c1", "format=1"),
            whole.replace("shortfall=0", "shortfall=1"),
            record(a, "none", [1024, 1013, 1014], 9, "true"),
            record(a, "none", [first, first - 1, first + 1], 1, "true"),
            record(a, "3", near, 1, "true"),
            record(a, "none", near, 1, "false"),
        ];
        for record in &unwritten {
            runs.push((stop(&leaves(record)), none.clone()));
        }
        runs.push((stop(&format!("umask 002; {leaving}")), none.clone()));
        runs.push((stop("true"), none.clone()));
        let unbound = "no whole ready record stood ahead of the stop's words: the end record behind them is bound to no start";
        for run in ["a", &format!("{a}0"), &a.to_uppercase()] {
            noted(run, first, first - 1);
            let theirs = record(run, "none", near, 1, "true");
            runs.push((stop(&leaves(&theirs)), failed(unbound)));
        }
        // A record holds 512 bytes at the most, its last a line feed: `RECORD` of the service's source.
        let source = fs::read_to_string(shipped::crate_dir().join("native/c_client.c"));
        let source = source.expect("the service's source is read");
        let stated = source.lines().any(|line| line == "#define RECORD 512");
        assert!(stated, "premise: a record's bound");
        // A run under which the record holds `over` bytes more than a record's bound.
        let long = |over: usize| "a".repeat(512 + over - record("", "none", near, 1, "true").len());
        let fills = record(&long(0), "none", near, 1, "true");
        let over = record(&long(1), "none", near, 1, "true");
        let cut = format!("{}\n", &over[..511]);
        assert_eq!((fills.len(), cut.len()), (512, 512), "premise: the bound");
        let theirs = noted(&long(1), first, first - 1);
        assert!(theirs.len() <= 512, "premise: the ready record fits");
        runs.push((stop(&leaves(&cut)), failed(unbound)));
        noted(a, first, first - 1);
        runs.push((stop(&leaves(&cut)), none));
        runs.push((stop(&leaves(&fills)), another));
        fs::write(scene.state.join("ready"), ready.trim_end()).expect("a cut record stands");
        runs.push((stop(&leaving), failed(unbound)));
        // A `serve` prints the time of its start as a number with no zero ahead of it.
        let zero = ready.replace("start_us=5\n", "start_us=05\n");
        fs::write(scene.state.join("ready"), zero).expect("a record no writer wrote stands");
        runs.push((stop(&leaving), failed(unbound)));
        let words = ["stop", "--state", "/sys/kernel/mm/hugepages", "--", "true"];
        let (status, _, err) = ran(client(), &words.map(str::to_owned));
        runs.push(((status, err), failed(&format!("--state: {OTHER}"))));
        fs::set_permissions(&scene.state, fs::Permissions::from_mode(0o770)).expect("its mode");
        let wide = failed("--state: a mode of its path is open to another user");
        runs.push((stop("true"), wide));
        let moved = if count(&pool) == free {
            ""
        } else {
            "the host's count moved: "
        };
        for (run, (ended, expected)) in runs.into_iter().enumerate() {
            assert_eq!(ended, expected, "{moved}run {run}");
        }
        fs::remove_dir_all(&scene.own).expect("the case's directory is removed");
    }
}
