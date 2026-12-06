//! The cases start a stand-in `python3`, a `bash` script in posix mode in a directory that is the
//! whole `PATH`, but for the cases that run the question under `/usr/bin/python3` through an `sh`
//! stand-in; `bash` because the answers' descriptor can have a number of two digits, which a
//! POSIX `sh` cannot redirect. It prints one line on each of its descriptors 1 and 2, which are the
//! standard error its case gave, moves the answers' descriptor to its descriptor 1, and writes its
//! process id, its own record of `/proc` and its arguments beside itself. A body then prints the file
//! `0` as the load's answer and, for request `k`, keeps the request in `request.k` and prints the
//! file `k`. No stand-in signals another process. A child is found gone by its id together with its
//! start time, field 22 of `/proc/<id>/stat`, or by the exit status that only the module's own wait
//! can give.

use std::ffi::OsStr;
use std::fs;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

use super::{Definitions, ENDING, Failed, Failure, Half, Links, Source, Started, start};
use crate::environ::Environ;
use crate::host_stop::{Disk, Files};
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::restart::{Start, rerun, started_again};
use crate::text::Text;

/// The stand-in's first lines.
const PRELUDE: &str = r#"#!/bin/bash --posix
d=${0%/*}
printf 'on descriptor 1\n'
printf 'on descriptor 2\n' >&2
for a; do :; done
eval "exec 1>&$a $a>&-" || exit 107
printf '%s\n' "$$" > "$d/pid" || exit 101
/bin/cat "/proc/$$/stat" > "$d/stat" || exit 101
printf '%s\n' "$@" > "$d/args" || exit 101
"#;

/// The stand-in's answers, one file a request; it exits 0 where a request has no file, and falls
/// through at the end of its input.
const ANSWERS: &str = r#"/bin/cat "$d/0" || exit 102
k=1
while IFS= read -r request; do
    printf '%s\n' "$request" > "$d/request.$k" || exit 103
    [ -e "$d/$k" ] || exit 0
    /bin/cat "$d/$k" || exit 104
    k=$((k + 1))
done
"#;

const KILLED: &str = "; the module sent SIGKILL to `python3` and reaped it";
const SHAPE: &str = "an answer of `python3` has another shape than its request reads";
const NUMBER: &str = "an answer of `python3` has another number than its request's";
const CLOSED: &str = "`python3` closed its answers before an answer was whole";
const UNWRITTEN: &str = "a request to `python3` cannot be written: Broken pipe (os error 32)";
const ANSWERED_PAIR: &str =
    "an answer of `python3` holds a surrogate pair, which its JSON would read as one character";
const HELD: &str =
    "`python3` ended before an answer was whole while another process held its answers open, and";

/// The load's answer of a loaded root.
const LOADED: &str = "{\"n\": 0, \"ok\": null}\n";

/// A body that answers the load and one request, reads nothing more, and stays: only a signal ends it
/// before 60 s.
const ONE_THEN_STAY: &str =
    "/bin/cat \"$d/0\"\nIFS= read -r request\n/bin/cat \"$d/1\"\nexec /bin/sleep 60\n";

/// A stand-in in a directory of its own, the root it is started for and the environment that names it.
struct Stand {
    scratch: Scratch,
    env: Environ,
}

impl Stand {
    /// `new` writes the stand-in with `body` after its first lines, and each of `answers` as the file
    /// of its number. `PATH` contains only the stand-in's directory, so `python3` resolves to the
    /// stand-in. `new` panics when the soft file size limit forbids an answer's length.
    fn new(label: &str, body: &str, answers: &[&str]) -> Self {
        let scratch = Scratch::new(label);
        let path = single_path(&scratch.0);
        crate::fixtures::tests::script(&scratch.0.join("python3"), &format!("{PRELUDE}{body}"));
        for (number, answer) in answers.iter().enumerate() {
            let answered = scratch.0.join(number.to_string());
            crate::hit_gate::test_support::file(&answered, answer.as_bytes());
        }
        fs::create_dir(scratch.0.join("root")).expect("the root is made");
        let env = vec![("PATH".into(), path)];
        Self { scratch, env }
    }

    fn start(&self) -> Result<Started, Failure> {
        start(&self.scratch.0.join("root"), &self.env, null())
    }

    /// `identity` is the id and the start time the stand-in recorded before its first answer.
    fn identity(&self) -> (String, String) {
        let pid = self.read("pid").trim().to_owned();
        let started = field_22(&self.read("stat")).expect("the stand-in recorded its start time");
        (pid, started)
    }

    /// `loaded` starts the child, which must load, and returns its handle with its id and start time.
    /// The control arm of every check that a child is gone: while the handle holds it, `/proc` gives
    /// the start time the stand-in recorded.
    fn loaded(&self) -> (Links, String, String) {
        let Ok(Started::Loaded(links)) = self.start() else {
            panic!("the stand-in loads");
        };
        let (pid, started) = self.identity();
        assert_eq!(
            start_time(&pid),
            Some(started.clone()),
            "the held child is found"
        );
        (links, pid, started)
    }

    /// Whether the child the stand-in recorded is gone.
    fn left(&self) -> bool {
        let (pid, started) = self.identity();
        gone(&pid, &started)
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.scratch.0.join(name)).expect("the stand-in's file reads")
    }

    /// `answers` opens the answers' pipe of the running stand-in `pid` for writing, through the
    /// stand-in's descriptor 1, so the case holds a write end of its own.
    fn answers(&self, pid: &str) -> fs::File {
        use std::os::unix::fs::FileTypeExt;
        let held = fs::OpenOptions::new()
            .write(true)
            .open(format!("/proc/{pid}/fd/1"))
            .expect("the stand-in's descriptor 1 opens");
        let kind = held.metadata().expect("the opened file has a status");
        assert!(kind.file_type().is_fifo(), "descriptor 1 is a pipe");
        held
    }

    /// `go` creates the file `go`, which a stand-in of [`EXITS_ON_GO`] or [`TAKES_A_BYTE`] waits for.
    fn go(&self) {
        fs::File::create_new(self.scratch.0.join("go")).expect("the stand-in is let go");
    }
}

/// Dropping `Go` lets the stand-in go, so a watcher that unwinds still releases the stand-in that
/// the asking thread's call waits on.
struct Go<'a>(&'a Stand);

impl Drop for Go<'_> {
    fn drop(&mut self) {
        let made = fs::File::create_new(self.0.scratch.0.join("go"));
        if !std::thread::panicking() {
            made.expect("the stand-in is let go");
        }
    }
}

const EXITS_ON_GO: &str =
    "/bin/cat \"$d/0\"\nuntil [ -e \"$d/go\" ]; do /bin/sleep 0.01; done\nexit 0\n";

/// `single_path` panics if `dir` contains `:` because `PATH` treats `:` as an entry separator.
fn single_path(dir: &std::path::Path) -> std::ffi::OsString {
    assert!(
        !dir.as_os_str().as_bytes().contains(&b':'),
        "{} is no single entry of `PATH`",
        dir.display()
    );
    dir.as_os_str().to_owned()
}

/// `null` is the null device open for writing, the children's standard error.
fn null() -> OwnedFd {
    fs::OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .expect("the null device opens")
        .into()
}

fn mkfifo(path: &std::path::Path) {
    let named = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("no NUL in the path");
    // SAFETY: `mkfifo` reads the NUL-terminated `named`, which outlives the call.
    let made = unsafe { libc::mkfifo(named.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
}

/// `field_22` is the start time in a record of `/proc/<pid>/stat`.
fn field_22(stat: &str) -> Option<String> {
    let (_, fields) = stat.rsplit_once(')')?;
    fields.split_whitespace().nth(19).map(str::to_owned)
}

/// `start_time` is field 22 of `/proc/<pid>/stat`, or `None` where no process has the id.
fn start_time(pid: &str) -> Option<String> {
    field_22(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// `gone` holds once no process has the id `pid` with the start time `started`; a zombie still has
/// both.
fn gone(pid: &str, started: &str) -> bool {
    start_time(pid).as_deref() != Some(started)
}

/// `exits_unreaped` returns once the child `pid` has exited and stands unreaped, state `Z`.
fn exits_unreaped(pid: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while state(pid) != Some('Z') {
        assert!(Instant::now() < deadline, "the child exits unreaped");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The numbers of the system calls under which `libc::poll` waits, on the targets listed.
#[cfg(target_arch = "x86_64")]
const POLLS: Option<&[libc::c_long]> = Some(&[libc::SYS_poll, libc::SYS_ppoll]);
#[cfg(target_arch = "aarch64")]
const POLLS: Option<&[libc::c_long]> = Some(&[libc::SYS_ppoll]);
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const POLLS: Option<&[libc::c_long]> = None;

fn polls() -> Option<&'static [libc::c_long]> {
    if POLLS.is_none() {
        eprintln!("this target has no list of poll calls, so the property is not exercised");
    }
    POLLS
}

/// `beside` keeps the asking thread alive until `watch` returns, even after `returned` becomes true.
struct Asking<'a> {
    id: libc::pid_t,
    returned: &'a std::sync::atomic::AtomicBool,
}

impl Asking<'_> {
    fn returned(&self) -> bool {
        self.returned.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// `signal` sends SIGUSR1 to the asking thread, which [`beside`] keeps until its watcher returns.
    fn signal(&self) {
        // SAFETY: `tgkill` takes three integers and touches no memory of the caller.
        let sent =
            unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), self.id, libc::SIGUSR1) };
        assert_eq!(sent, 0, "{}", std::io::Error::last_os_error());
    }
}

/// `beside` runs `call` on a thread of its own and `watch` on the caller's, and returns what each
/// returned. The thread stays until `watch` has returned, so `watch` can read the thread's records
/// under `/proc/self/task` and signal it.
fn beside<T: Send, W>(call: impl FnOnce() -> T + Send, watch: impl FnOnce(&Asking) -> W) -> (T, W) {
    let (named, name) = std::sync::mpsc::channel();
    let (leave, stays) = std::sync::mpsc::channel::<()>();
    let returned = &std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        let asking = scope.spawn(move || {
            // SAFETY: `gettid` takes no argument and touches no memory of the caller.
            let _ = named.send(unsafe { libc::gettid() });
            let outcome = call();
            returned.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = stays.recv();
            outcome
        });
        let id = name.recv().expect("the asking thread names itself");
        let watched = watch(&Asking { id, returned });
        drop(leave);
        (asking.join().expect("the asking thread returns"), watched)
    })
}

fn timed<T>(call: impl FnOnce() -> T) -> (T, Duration) {
    let asked = Instant::now();
    let outcome = call();
    (outcome, asked.elapsed())
}

/// `polls_behind` holds once `ready` holds and the asking thread is then found asleep in one of
/// `polls`. It gives `false` where the thread's call returns first.
fn polls_behind(
    asking: &Asking,
    polls: &[libc::c_long],
    mut ready: impl FnMut() -> bool,
    what: &str,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if asking.returned() {
            return false;
        }
        if ready() && waits_in(asking.id, polls) {
            return true;
        }
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// `handled` installs `handler` for SIGUSR1 and unblocks that signal in the calling thread, whose
/// mask each thread it starts inherits.
fn handled(handler: extern "C" fn(libc::c_int)) {
    // SAFETY: all-zero bytes are a valid `sigaction` and a valid `sigset_t`, and `sigemptyset`
    // initializes each mask. `sigaction` and `pthread_sigmask` read locals that outlive the calls and
    // accept a null old value.
    let set = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = handler as libc::sighandler_t;
        libc::sigemptyset(&mut action.sa_mask);
        let mut open: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut open);
        libc::sigaddset(&mut open, libc::SIGUSR1);
        [
            libc::sigaction(libc::SIGUSR1, &action, std::ptr::null_mut()),
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &open, std::ptr::null_mut()),
        ]
    };
    assert_eq!(set, [0, 0], "the handler is installed and its signal open");
}

fn text(text: &str) -> Text {
    Text::from(text)
}

fn texts(items: &[&str]) -> Vec<Text> {
    items.iter().copied().map(Text::from).collect()
}

fn raised(class: &str, error: &str) -> Failed {
    Failed::Exception {
        class: text(class),
        text: text(error),
    }
}

/// `sentence` is the failure's text, which is UTF-8.
fn sentence(failure: &Failure) -> &str {
    failure.0.to_str().expect("the sentence is UTF-8")
}

/// The stand-in sends output from descriptors 1 and 2 to the case's standard error; the question
/// writes answers to a separate descriptor above 2.
#[test]
fn the_start_passes_its_arguments_the_environment_and_the_standard_error() {
    let body = format!("export -p > \"$d/env\" || exit 105\n{ANSWERS}");
    let mut stand = Stand::new("links-args", &body, &[LOADED]);
    stand
        .env
        .push(("KESTRIKE_LINKS_PROBE".into(), "given".into()));
    let errors = fs::File::create_new(stand.scratch.0.join("errors")).expect("the errors file");
    let root = stand.scratch.0.join(OsStr::from_bytes(b"r\xff\xc3\xa9"));
    fs::create_dir(&root).expect("the root is made");
    let Ok(Started::Loaded(links)) = start(&root, &stand.env, errors.into()) else {
        panic!("the stand-in loads");
    };
    assert_eq!(links.close(), Ok(()));
    assert_eq!(stand.read("errors"), "on descriptor 1\non descriptor 2\n");
    let args = fs::read(stand.scratch.0.join("args")).expect("the arguments read");
    let mut fixed = format!("-I\n-B\n-c\n{}\n", super::question::QUESTION).into_bytes();
    fixed.extend_from_slice(stand.scratch.0.as_os_str().as_bytes());
    fixed.extend_from_slice(b"/r\xff\xc3\xa9\n");
    let answers = args
        .strip_prefix(fixed.as_slice())
        .and_then(|rest| rest.strip_suffix(b"\n"))
        .and_then(|rest| std::str::from_utf8(rest).ok())
        .expect("the arguments are the flags, the question, the root and a descriptor");
    assert!(
        answers.parse::<i32>().is_ok_and(|number| number > 2),
        "{answers}"
    );
    assert!(super::question::QUESTION.contains("answers = int(sys.argv[2])\n"));
    assert!(super::question::QUESTION.contains("os.write(answers, data)"));
    let exported = stand.read("env");
    let names: Vec<&str> = exported
        .lines()
        .filter_map(|line| line.strip_prefix("export "))
        .filter_map(|rest| rest.split(['=', ' ']).next())
        .collect();
    assert!(names.contains(&"KESTRIKE_LINKS_PROBE"), "{exported}");
    let shell = [
        "PATH",
        "KESTRIKE_LINKS_PROBE",
        "PWD",
        "OLDPWD",
        "SHLVL",
        "_",
    ];
    assert!(names.iter().all(|name| shell.contains(name)), "{exported}");
}

/// The child's own child reports the signal mask it inherited. A child inherits the mask of the thread
/// that starts it, so the hook ahead of the child's exec is what unblocks SIGINT, SIGTERM and SIGHUP.
#[test]
fn a_child_started_from_a_thread_that_blocks_the_handled_signals_starts_with_them_unblocked() {
    let body =
        format!("/bin/grep '^SigBlk:' /proc/self/status > \"$d/blocked\" || exit 105\n{ANSWERS}");
    let stand = Stand::new("links-unblocked", &body, &[LOADED]);
    let held = crate::process::blocked(|| {
        // SAFETY: all-zero bytes are a valid `sigset_t`, which `pthread_sigmask` overwrites with the
        // calling thread's mask; a null new set changes nothing, and `sigismember` reads that set.
        let held = unsafe {
            let mut mask: libc::sigset_t = std::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &mut mask);
            crate::process::SIGNALS.map(|signal| libc::sigismember(&mask, signal))
        };
        let Ok(Started::Loaded(links)) = stand.start() else {
            panic!("the stand-in loads");
        };
        assert_eq!(links.close(), Ok(()));
        held
    });
    assert_eq!(
        held.expect("the mask is set and set back"),
        [1, 1, 1],
        "the starting thread blocks the three signals"
    );
    let blocked = stand.read("blocked");
    let mask = blocked
        .strip_prefix("SigBlk:")
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .unwrap_or_else(|| panic!("{blocked:?} holds the blocked set"));
    for signal in crate::process::SIGNALS {
        assert_eq!(mask & (1 << (signal - 1)), 0, "{signal} in {blocked}");
    }
}

fn varied(len: usize) -> String {
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    (0..len)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            char::from(b'a' + u8::try_from((state >> 33) % 26).expect("a letter's index"))
        })
        .collect()
}

/// Each request goes out as one JSON line under its number, a path of bytes outside UTF-8 among
/// them, and each answer is read to its values, one of several megabytes among them; the child is
/// reaped at the close.
#[test]
fn each_request_is_answered_with_its_values() {
    let big = varied(3 << 20);
    let file =
        format!("{{\"n\": 4, \"ok\": {{\"code\": \"{big}\", \"masked\": \"\\u00e9{big}\"}}}}\n");
    let stand = Stand::new(
        "links-values",
        ANSWERS,
        &[
            LOADED,
            "{\"n\": 1, \"ok\": {\"names\": [\"Init\", \"Next\"], \"next\": \"Init \\\\/ B\"}}\n",
            "{\"n\": 2, \"ok\": [[\"Init\"], [], [\"B\", \"C\"]]}\n",
            "{\"n\": 3, \"ok\": [null, [\"A\", \"B\"], null]}\n",
            &file,
            "{\"n\": 5, \"ok\": {\"names\": [], \"next\": null}}\n",
        ],
    );
    let (mut links, pid, started) = stand.loaded();
    assert_eq!(
        links.definitions(&text("Next == \u{e9}")),
        Ok(Ok(Definitions {
            names: texts(&["Init", "Next"]),
            next: Some(text("Init \\/ B")),
        }))
    );
    assert_eq!(
        links.identifiers(&texts(&["Init", "", "B C"])),
        Ok(Ok(vec![texts(&["Init"]), Vec::new(), texts(&["B", "C"])]))
    );
    assert_eq!(
        links.cases(&text("Lifecycle.tla")),
        Ok(Ok(vec![None, Some(texts(&["A", "B"])), None]))
    );
    let resolved = stand
        .scratch
        .0
        .join(OsStr::from_bytes(b"root/a\xff\xc3\xa9\".rs"));
    let Ok(Ok(source)) = links.file(&text("src/a.rs"), &resolved) else {
        panic!("the file request is answered");
    };
    assert!(
        source
            == Source {
                code: text(&big),
                masked: text(&format!("\u{e9}{big}")),
            },
        "the file's two texts differ from the answer"
    );
    assert_eq!(
        links.definitions(&text("Init == 1")),
        Ok(Ok(Definitions {
            names: Vec::new(),
            next: None,
        }))
    );
    assert_eq!(links.close(), Ok(()));
    assert!(gone(&pid, &started), "the closed child is reaped");
    let plain = [1, 2, 3, 5].map(|k| stand.read(&format!("request.{k}")));
    assert_eq!(
        plain,
        [
            "{\"n\": 1, \"ask\": \"definitions\", \"text\": \"Next == \\u00e9\"}\n",
            "{\"n\": 2, \"ask\": \"identifiers\", \"texts\": [\"Init\", \"\", \"B C\"]}\n",
            "{\"n\": 3, \"ask\": \"cases\", \"name\": \"Lifecycle.tla\"}\n",
            "{\"n\": 5, \"ask\": \"definitions\", \"text\": \"Init == 1\"}\n",
        ]
    );
    let sent = stand.read("request.4");
    assert!(sent.contains("a\\udcff\\u00e9\\\".rs\"}"), "{sent}");
    let path = crate::json::line(&Value::String(Text::from_os(resolved.as_os_str())));
    assert_eq!(
        sent,
        format!("{{\"n\": 4, \"ask\": \"file\", \"cited\": \"src/a.rs\", \"resolved\": {path}}}\n")
    );
}

/// A request of a megabyte, more than a pipe holds, reaches a child that reads it whole before it
/// answers, while the module reads the answers.
#[test]
fn a_request_longer_than_a_pipe_reaches_the_child_whole() {
    let body = "/bin/cat \"$d/0\"\n/usr/bin/head -n 1 > \"$d/request.1\" || exit 106\n/bin/cat \"$d/1\"\nexit 0\n";
    let stand = Stand::new(
        "links-long",
        body,
        &[LOADED, "{\"n\": 1, \"ok\": [null]}\n"],
    );
    let (mut links, ..) = stand.loaded();
    let long = varied(1 << 20);
    assert_eq!(links.cases(&text(&long)), Ok(Ok(vec![None])));
    assert_eq!(links.close(), Ok(()));
    assert!(
        stand.read("request.1")
            == format!("{{\"n\": 1, \"ask\": \"cases\", \"name\": \"{long}\"}}\n"),
        "the long request reached the child changed"
    );
}

fn plain<T>(answer: Result<T, Failed>) -> Result<(), (Option<Half>, Failed)> {
    answer.map(drop).map_err(|failed| (None, failed))
}

/// Each request accepts the failure kinds its step can produce. After an accepted failure, the child
/// answers the next request.
#[test]
fn a_failed_step_of_each_kind_is_an_answer_and_the_child_answers_on() {
    let named = |kind: &str| format!("{{\"kind\": \"{kind}\", \"class\": \"X\", \"text\": \"t\"}}");
    let (class, error) = (text("X"), text("t"));
    let kinds = [
        (named("exception"), raised("X", "t")),
        (
            named("exit"),
            Failed::Exit {
                class: class.clone(),
                text: error.clone(),
            },
        ),
        (
            named("rendering"),
            Failed::Rendering {
                class: class.clone(),
                text: error.clone(),
            },
        ),
        (
            "{\"kind\": \"type\", \"class\": \"X\"}".to_owned(),
            Failed::Type {
                class: class.clone(),
            },
        ),
        (named("reading"), Failed::Reading { class, text: error }),
    ];
    let requests = [
        ("definitions", None, [true, true, true, true, true]),
        ("identifiers", None, [true, true, false, true, false]),
        ("identifiers of no text", None, [false; 5]),
        ("cases", None, [true, true, true, false, false]),
        ("file", Some(Half::Read), [true, true, true, true, false]),
        ("file", Some(Half::Mask), [true, true, true, true, false]),
    ];
    let next = "{\"n\": 2, \"ok\": []}\n";
    for (request, half, takes) in requests {
        for ((kind, failed), taken) in kinds.iter().zip(takes) {
            let step = match half {
                Some(Half::Read) => "\"step\": \"read\", ",
                Some(Half::Mask) => "\"step\": \"mask\", ",
                None => "",
            };
            let answer = format!("{{\"n\": 1, {step}\"failed\": {kind}}}\n");
            let body = if taken { ANSWERS } else { ONE_THEN_STAY };
            let stand = Stand::new("links-kinds", body, &[LOADED, &answer, next]);
            let (mut links, pid, started) = stand.loaded();
            let path = stand.scratch.0.join("root/a.rs");
            let outcome = match request {
                "definitions" => links.definitions(&text("x")).map(plain),
                "identifiers" => links.identifiers(&texts(&["x"])).map(plain),
                "identifiers of no text" => links.identifiers(&[]).map(plain),
                "cases" => links.cases(&text("x")).map(plain),
                _ => links.file(&text("a.rs"), &path).map(|answer| {
                    answer
                        .map(drop)
                        .map_err(|(half, failed)| (Some(half), failed))
                }),
            };
            if taken {
                assert_eq!(outcome, Ok(Err((half, failed.clone()))), "{request} {kind}");
                assert_eq!(
                    links.cases(&text("x")),
                    Ok(Ok(Vec::new())),
                    "{request} {kind}: the child answers on"
                );
                assert_eq!(links.close(), Ok(()));
            } else {
                let refusal = Failure(text(&format!("{SHAPE}{KILLED}")));
                assert_eq!(outcome, Err(refusal.clone()), "{request} {kind}");
                assert_eq!(
                    links.cases(&text("x")),
                    Err(refusal),
                    "{request} {kind}: the handle is spent"
                );
            }
            assert!(
                gone(&pid, &started),
                "{request} {kind}: the child is reaped"
            );
        }
    }
    let stand = Stand::new(
        "links-kinds",
        ANSWERS,
        &[LOADED, "{\"n\": 1, \"ok\": []}\n"],
    );
    let (mut links, ..) = stand.loaded();
    assert_eq!(links.identifiers(&[]), Ok(Ok(Vec::new())));
    assert_eq!(links.close(), Ok(()));
}

/// The variable that names the start of a case that [`alone`] runs again.
const ALONE: &str = "KESTRIKE_LINKS_ALONE_STARTED";

/// The variable the guard rows set on the process that claims no start. [`alone`] takes it out of
/// the child's environment, and [`claimed`] panics if the variable is set.
const UNCLAIMED: &str = "KESTRIKE_LINKS_ALONE_UNCLAIMED";

const FAILED_LOAD: &str = "a_failed_load_of_the_runner_or_the_judge_is_the_answer_of_the_start";
const HOST_LOAD: &str = "the_host_s_python_runs_no_judge_behind_a_runner_that_raises_at_its_load";
const HANGUP: &str = "a_hangup_with_nothing_queued_behind_the_exit_ends_the_answers";
const INTERRUPTED: &str = "a_poll_interrupted_behind_the_exit_keeps_the_deadline_of_the_wait";
const UNWAITED: &str = "an_exit_that_another_wait_took_is_reported_as_unread";
const BEHIND: &str = "an_answer_written_behind_the_exit_gives_the_held_sentence";
const LATE: &str = "an_answer_behind_a_failed_write_keeps_the_error_of_the_write_first";
const INHERITABLE: &str = "an_inheritable_standard_error_above_two_stays_out_of_the_child";

/// `alone` runs the case `name` of this file again in a process of its own with one test thread and
/// requires that the child ran that one case and it passed. A forked child holds a copy of each
/// close-on-exec descriptor its parent has open at the fork until its `execve`, and the writing end
/// of an answers' pipe is such a descriptor while a start spawns its child. The restarted process
/// runs the one case on one test thread, which forks the case's own children one at a time, so the
/// stand-in of a start is the one child of the restarted process that inherits the writing end of
/// that start's pipe.
fn alone(name: &str) {
    let mut command =
        std::process::Command::new(std::env::current_exe().expect("the test executable resolves"));
    command.env_remove(UNCLAIMED);
    rerun(command, module_path!(), name, ALONE);
}

/// `claimed` returns `stand` for its start. It panics in a process that carries [`UNCLAIMED`], so a
/// guard row fails where the process that claimed no start reaches a start of the case.
fn claimed<T>(stand: &T) -> &T {
    assert!(
        std::env::var_os(UNCLAIMED).is_none(),
        "a process that claimed no start reached a start of the case"
    );
    stand
}

/// A failed load of the runner or of the judge is the start's answer, after the child's exit, as is
/// a load whose error could not be rendered; the child is reaped. An exit other than 0 after it is
/// the child's failure, a status that only the module's wait gives, and the sentence keeps the
/// load's file and error.
///
/// Each stand-in exits behind its answer, and the five starts run under [`alone`]. In the shared
/// test process a child that another test thread forked can still hold the answers' writing end
/// once the module's wait behind the stand-in's exit has passed. The close behind the load's answer
/// then fails with the clause "while another process held its answers open": the three starts that
/// expect the load's answer get a failure in its place, and the two sentences of an exit of 3 gain
/// the clause.
#[test]
fn a_failed_load_of_the_runner_or_the_judge_is_the_answer_of_the_start() {
    if started_again(ALONE).is_none() {
        return alone(FAILED_LOAD);
    }
    let after =
        "the load of tla/check.py raised: invalid syntax; `python3` exited 3 once its input closed";
    for (file, status, outcome) in [
        ("tla/check.py", 0, None),
        ("scripts/judge-verus.py", 0, None),
        ("tla/check.py", 3, Some(after)),
    ] {
        let answer = format!(
            "{{\"n\": 0, \"failed\": {{\"file\": \"{file}\", \"text\": \"invalid syntax\"}}}}\n"
        );
        let body = format!("/bin/cat \"$d/0\"\nexit {status}\n");
        let stand = Stand::new("links-load", &body, &[&answer]);
        match (claimed(&stand).start(), outcome) {
            (
                Ok(Started::Refused {
                    file: failed,
                    error,
                }),
                None,
            ) => {
                assert_eq!((failed, error), (file, text("invalid syntax")));
            }
            (Err(failure), Some(sentence)) => assert_eq!(failure, Failure(text(sentence))),
            (other, _) => panic!("{file} {status}: {other:?}"),
        }
        assert!(stand.left(), "the child is reaped");
    }
    let answer = "{\"n\": 0, \"failed\": {\"file\": \"tla/check.py\", \"kind\": \"rendering\", \"class\": \"ValueError\", \"text\": \"bad str\"}}\n";
    let stand = Stand::new("links-load", "/bin/cat \"$d/0\"\nexit 0\n", &[answer]);
    let Ok(Started::Unrendered {
        file,
        class,
        text: error,
    }) = claimed(&stand).start()
    else {
        panic!("the load's error was not rendered");
    };
    assert_eq!(
        (file, class, error),
        ("tla/check.py", text("ValueError"), text("bad str"))
    );
    assert!(stand.left(), "the child is reaped");
    let answer = "{\"n\": 0, \"failed\": {\"file\": \"scripts/judge-verus.py\", \"kind\": \"rendering\", \"class\": \"ValueError\", \"text\": \"bad str\"}}\n";
    let stand = Stand::new("links-load", "/bin/cat \"$d/0\"\nexit 3\n", &[answer]);
    assert_eq!(
        claimed(&stand).start().map(drop),
        Err(Failure(text(
            "the load of scripts/judge-verus.py raised: ValueError: bad str; `python3` exited 3 \
             once its input closed"
        )))
    );
    assert!(stand.left(), "the child is reaped");
}

/// A process that claims no start starts each case again and reaches none of its starts: its output
/// shows that one start claimed, and a start it reached would panic in [`claimed`].
#[test]
fn the_cases_run_alone_make_their_starts_only_with_the_token_of_their_start() {
    for name in [
        FAILED_LOAD,
        HOST_LOAD,
        HANGUP,
        INTERRUPTED,
        UNWAITED,
        BEHIND,
        LATE,
        INHERITABLE,
    ] {
        crate::restart::runs_its_own_rows(module_path!(), name, ALONE, &[UNCLAIMED], 1);
    }
}

/// A load's answer of another number or shape is refused, and the module's SIGKILL ends the child,
/// which reads nothing and would stay for 60 s.
#[test]
fn a_refused_load_answer_stops_and_reaps_the_child() {
    for (answer, sentence) in [
        ("{\"n\": 1, \"ok\": null}\n", NUMBER),
        ("{\"n\": 0, \"ok\": 1}\n", SHAPE),
        (
            "{\"n\": 0, \"failed\": {\"file\": \"x.py\", \"text\": \"t\"}}\n",
            SHAPE,
        ),
        (
            "{\"n\": 0, \"failed\": {\"file\": \"tla/check.py\", \"kind\": \"exit\", \"class\": \"X\", \"text\": \"t\"}}\n",
            SHAPE,
        ),
        (
            "{\"n\": 0, \"step\": \"read\", \"failed\": {\"file\": \"tla/check.py\", \"text\": \"t\"}}\n",
            SHAPE,
        ),
        (
            "{\"n\": 0, \"failed\": {\"kind\": \"pair\"}}\n",
            ANSWERED_PAIR,
        ),
    ] {
        let stand = Stand::new(
            "links-load-refused",
            "/bin/cat \"$d/0\"\nexec /bin/sleep 60\n",
            &[answer],
        );
        let asked = Instant::now();
        assert_eq!(
            stand.start().map(drop),
            Err(Failure(text(&format!("{sentence}{KILLED}"))))
        );
        assert!(asked.elapsed() < ENDING, "the module ends the child itself");
        assert!(stand.left(), "the child is reaped");
    }
}

/// With no `python3` on the `PATH` the start fails with one sentence and no child.
#[test]
fn no_python3_on_the_path_is_a_failed_start() {
    let scratch = Scratch::new("links-none");
    let env = vec![("PATH".into(), single_path(&scratch.0))];
    let Err(failure) = start(&scratch.0, &env, null()) else {
        panic!("no child starts");
    };
    assert!(
        sentence(&failure).starts_with("`python3` cannot be started: No such file or directory"),
        "{failure}"
    );
}

/// A `python3` without an interpreter line fails the start with the kernel's `ENOEXEC`, and its
/// text never runs. A stand-in with the same marker behind an interpreter line starts and loads
/// through the answers' descriptor.
#[test]
fn a_python3_without_an_interpreter_line_is_a_failed_start_and_no_shell_runs_it() {
    let mark = "echo ran > \"${0%/*}/ran\"\n";
    let scratch = Scratch::new("links-refused");
    crate::fixtures::tests::script(&scratch.0.join("python3"), mark);
    let env = vec![("PATH".into(), single_path(&scratch.0))];
    let Err(failure) = start(&scratch.0, &env, null()) else {
        panic!("no child starts");
    };
    assert_eq!(
        sentence(&failure),
        "`python3` cannot be started: Exec format error (os error 8)"
    );
    assert!(!scratch.0.join("ran").exists(), "no shell ran the text");
    let stand = Stand::new("links-marked", &format!("{mark}{ANSWERS}"), &[LOADED]);
    let (links, _, _) = stand.loaded();
    assert_eq!(stand.read("ran"), "ran\n");
    drop(links);
    assert!(
        stand.left(),
        "the dropped handle stops and reaps the stand-in"
    );
}

#[test]
fn the_ending_names_a_status_or_a_signal() {
    use std::os::unix::process::ExitStatusExt;
    let ending = |raw| super::child::ending(std::process::ExitStatus::from_raw(raw));
    assert_eq!(ending(4 << 8), text("exited 4"));
    assert_eq!(ending(libc::SIGTERM), text("was ended by signal 15"));
}

fn own(failure: &Failure, ending: &str) -> bool {
    let failure = sentence(failure);
    failure == format!("{CLOSED} and {ending}") || failure == format!("{HELD} {ending}")
}

#[test]
fn a_child_that_ends_on_its_own_gives_its_status() {
    let stand = Stand::new("links-exit", "exit 4\n", &[]);
    let Err(failure) = stand.start() else {
        panic!("the child ended");
    };
    assert!(own(&failure, "exited 4"), "{failure}");
    assert!(stand.left(), "the child is reaped");
    let body =
        "/bin/cat \"$d/0\"\n/bin/dd bs=1 count=1 of=/dev/null 2>/dev/null\nexec 0<&-\nexit 6\n";
    let stand = Stand::new("links-exit-input", body, &[LOADED]);
    let (mut links, pid, started) = stand.loaded();
    let asked = Instant::now();
    let Err(failure) = links.cases(&text(&varied(1 << 20))) else {
        panic!("the child ended");
    };
    assert!(own(&failure, "exited 6"), "{failure}");
    assert!(
        asked.elapsed() < ENDING,
        "the child's own exit ends the wait"
    );
    assert!(gone(&pid, &started), "the child is reaped");
}

/// The holder inherits the stand-in's answer pipe and keeps it open after the stand-in exits, until
/// the holder reads a line from `release` or its 20 s read times out.
const HOLD: &str = "( exec 3<>\"$d/release\"; IFS= read -r -t 20 x <&3 ) &\nprintf '%s\\n' \"$!\" > \"$d/holder\"\n/bin/cat \"/proc/$!/stat\" > \"$d/holder.stat\"\n";

struct Holder<'a> {
    stand: &'a Stand,
    released: std::cell::Cell<bool>,
}

impl<'a> Holder<'a> {
    fn new(stand: &'a Stand) -> Self {
        mkfifo(&stand.scratch.0.join("release"));
        Self {
            stand,
            released: std::cell::Cell::new(false),
        }
    }

    fn release(&self) {
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while !self.released.get() && Instant::now() < deadline {
            let opened = fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(self.stand.scratch.0.join("release"));
            match opened {
                Ok(mut pipe) => self
                    .released
                    .set(std::io::Write::write_all(&mut pipe, b"\n").is_ok()),
                Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => return,
            }
        }
    }
}

impl Drop for Holder<'_> {
    fn drop(&mut self) {
        self.release();
    }
}

fn holder_ends(stand: &Stand) -> bool {
    let pid = stand.read("holder").trim().to_owned();
    let started = field_22(&stand.read("holder.stat")).expect("the holder's start time");
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while !gone(&pid, &started) && state(&pid) != Some('Z') {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    true
}

#[test]
fn a_child_whose_own_child_holds_its_answers_gives_its_status() {
    let stand = Stand::new("links-held", &format!("{HOLD}exit 7\n"), &[]);
    let holder = Holder::new(&stand);
    let asked = Instant::now();
    assert_eq!(
        stand.start().map(drop),
        Err(Failure(text(&format!("{HELD} exited 7"))))
    );
    assert!(
        asked.elapsed() < ENDING,
        "the exit is read while the answers stay open"
    );
    assert!(stand.left(), "the child is reaped");
    holder.release();
    assert!(holder_ends(&stand), "the holder ends at its release");
}

#[test]
fn a_child_whose_own_child_keeps_its_answers_readable_gives_its_status() {
    let body = "/bin/cat \"$d/0\"\nIFS= read -r request\n( while [ $SECONDS -lt 20 ]; do printf x || exit 0; done ) &\nprintf '%s\\n' \"$!\" > \"$d/holder\"\n/bin/cat \"/proc/$!/stat\" > \"$d/holder.stat\"\nexit 7\n";
    let stand = Stand::new("links-readable", body, &[LOADED]);
    let (mut links, pid, started) = stand.loaded();
    let asked = Instant::now();
    assert_eq!(
        links.cases(&text("x")),
        Err(Failure(text(&format!("{HELD} exited 7"))))
    );
    assert!(
        asked.elapsed() < ENDING,
        "the exit is read while the answers stay readable"
    );
    assert!(gone(&pid, &started), "the child is reaped");
    drop(links);
    assert!(
        holder_ends(&stand),
        "the writer ends once the answers close"
    );
}

#[test]
fn a_hangup_with_bytes_queued_is_read_and_a_used_up_count_is_not() {
    use super::child::readable;
    assert!(readable(libc::POLLHUP, None), "the exit is not yet read");
    assert!(readable(libc::POLLHUP, Some(3)), "counted bytes remain");
    assert!(readable(libc::POLLIN | libc::POLLHUP, Some(1)));
    assert!(!readable(libc::POLLHUP, Some(0)), "the count is used up");
    assert!(!readable(libc::POLLIN, Some(0)), "the count is used up");
    assert!(!readable(0, None), "no event");
}

#[test]
fn bytes_queued_behind_an_answer_at_the_exit_are_past_it() {
    use super::child::past;
    assert!(past(4, 5, Some(1)), "a byte stays queued at the exit");
    assert!(past(4, 6, None), "a byte follows the line in the buffer");
    assert!(!past(4, 5, Some(0)), "the count is used up");
    assert!(!past(4, 5, None), "the exit is not yet read");
}

/// Once the bytes counted at the exit are read, an event is the answers' end only where the pipe
/// holds zero bytes and reports `POLLHUP`, regardless of `POLLIN`.
#[test]
fn a_hangup_with_nothing_queued_is_the_end_and_bytes_behind_the_count_are_not() {
    use super::child::over;
    let counts = |queued: usize| move || Ok::<usize, &str>(queued);
    let uncounted = || -> Result<usize, &str> { panic!("an event with no hangup is counted") };
    let both = libc::POLLIN | libc::POLLHUP;
    assert_eq!(over(libc::POLLHUP, counts(0)), Ok(true), "a hangup alone");
    assert_eq!(over(both, counts(0)), Ok(true), "readable and empty");
    assert_eq!(over(both, counts(19)), Ok(false), "bytes and a hangup");
    assert_eq!(over(libc::POLLIN, uncounted), Ok(false), "a live writer");
    assert_eq!(over(libc::POLLERR, uncounted), Ok(false), "no hangup");
    assert_eq!(over(libc::POLLNVAL, uncounted), Ok(false), "no hangup");
    let failed = || Err::<usize, &str>("the count failed");
    assert_eq!(over(both, failed), Err("the count failed"));
}

#[test]
fn a_read_behind_the_exit_takes_at_most_the_bytes_still_counted() {
    use super::child::{CHUNK, share};
    assert_eq!(share(None), CHUNK, "the exit is not yet read");
    assert_eq!(share(Some(5)), 5);
    assert_eq!(share(Some(CHUNK + 1)), CHUNK);
}

#[test]
fn a_count_of_queued_bytes_with_the_sign_bit_set_keeps_its_value() {
    use super::child::counted;
    assert_eq!(counted(libc::c_int::MIN), 2_147_483_648);
    assert_eq!(counted(-1), 4_294_967_295);
    assert_eq!(counted(libc::c_int::MAX), 2_147_483_647);
    assert_eq!(counted(0), 0);
}

#[test]
fn the_close_reports_answers_another_process_holds_open() {
    let stand = Stand::new(
        "links-close-held",
        &format!("{ANSWERS}{HOLD}exit 0\n"),
        &[LOADED],
    );
    let holder = Holder::new(&stand);
    let (links, pid, started) = stand.loaded();
    let asked = Instant::now();
    assert_eq!(
        links.close(),
        Err(Failure(text(
            "`python3` exited 0 once its input closed while another process held its answers open"
        )))
    );
    assert!(asked.elapsed() < ENDING, "the close reads the exit");
    assert!(gone(&pid, &started), "the child is reaped");
    holder.release();
    assert!(holder_ends(&stand), "the holder ends at its release");
}

#[test]
fn a_failed_load_under_a_holder_gives_the_file_the_error_and_the_held_exit() {
    let answer =
        "{\"n\": 0, \"failed\": {\"file\": \"tla/check.py\", \"text\": \"invalid syntax\"}}\n";
    let body = format!("{HOLD}/bin/cat \"$d/0\"\nexit 0\n");
    let stand = Stand::new("links-load-held", &body, &[answer]);
    let holder = Holder::new(&stand);
    let asked = Instant::now();
    assert_eq!(
        stand.start().map(drop),
        Err(Failure(text(
            "the load of tla/check.py raised: invalid syntax; `python3` exited 0 once its input \
             closed while another process held its answers open"
        )))
    );
    assert!(asked.elapsed() < ENDING, "the start reads the exit");
    assert!(stand.left(), "the child is reaped");
    holder.release();
    assert!(holder_ends(&stand), "the holder ends at its release");
}

/// The case delays `holder.release()` by `BRIEFLY` after observing the post-exit wait.
const BRIEFLY: Duration = Duration::from_millis(300);

/// `Unreaped::reaped` updates `seen` to the start of each check that finds the child unreaped. The
/// post-exit wait can end when the answers close, but its deadline falls at or after
/// `seen + super::child::SETTLE`.
struct Unreaped<'a> {
    pid: &'a str,
    started: &'a str,
    seen: Instant,
}

impl<'a> Unreaped<'a> {
    fn new(pid: &'a str, started: &'a str) -> Self {
        let seen = Instant::now();
        Self { pid, started, seen }
    }

    fn reaped(&mut self) -> bool {
        let now = Instant::now();
        let reaped = gone(self.pid, self.started);
        if !reaped {
            self.seen = now;
        }
        reaped
    }
}

/// `held_briefly` returns the close's result when the holder's release fell inside the module's
/// wait: the case observed the wait, and `holder.release()` returned more than 200 ms before the
/// earliest deadline of the wait.
fn held_briefly(polls: &[libc::c_long]) -> Option<Result<(), Failure>> {
    let stand = Stand::new(
        "links-close-brief",
        &format!("{ANSWERS}{HOLD}exit 0\n"),
        &[LOADED],
    );
    let holder = Holder::new(&stand);
    let (links, pid, started) = stand.loaded();
    let mut unreaped = Unreaped::new(&pid, &started);
    let (closed, inside) = beside(
        || links.close(),
        move |asking| {
            let what = "the module reaps the child and waits for the answers' end";
            let behind = polls_behind(asking, polls, || unreaped.reaped(), what);
            if behind {
                std::thread::sleep(BRIEFLY);
            }
            holder.release();
            let margin = Duration::from_millis(200);
            behind && unreaped.seen.elapsed() < super::child::SETTLE.saturating_sub(margin)
        },
    );
    assert!(gone(&pid, &started), "the child is reaped");
    assert!(holder_ends(&stand), "the holder ends at its release");
    inside.then_some(closed)
}

#[test]
fn a_holder_that_lets_the_answers_go_inside_the_wait_leaves_a_clean_close() {
    let Some(polls) = polls() else {
        return;
    };
    let closed = (0..3).find_map(|_| held_briefly(polls));
    assert_eq!(closed, Some(Ok(())), "the close of a hold inside the wait");
}

#[test]
fn a_line_queued_at_an_exit_found_before_the_close_is_read_and_refused() {
    let body = "/bin/cat \"$d/0\"\nuntil [ -e \"$d/go\" ]; do /bin/sleep 0.01; done\nprintf 'late\\n'\nexit 0\n";
    let stand = Stand::new("links-queued-exit", body, &[LOADED]);
    let (links, pid, started) = stand.loaded();
    stand.go();
    exits_unreaped(&pid);
    assert_eq!(
        links.close(),
        Err(Failure(text("`python3` wrote past its last answer")))
    );
    assert!(gone(&pid, &started), "the child is reaped");
}

static PARKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static FREED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn park(_signal: libc::c_int) {
    use std::sync::atomic::Ordering;
    PARKED.store(true, Ordering::SeqCst);
    while !FREED.load(Ordering::SeqCst) {
        std::hint::spin_loop();
    }
}

/// Dropping `Freed` sets [`FREED`], so a watcher that unwinds still lets a parked thread go.
struct Freed;

impl Drop for Freed {
    fn drop(&mut self) {
        FREED.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// `written_behind` returns `true` when it places the write inside the module's wait: the call
/// returned less than [`super::child::SETTLE`] after the last sight of the unreaped child, which is
/// sooner than the wait's deadline can end it.
fn written_behind(polls: &[libc::c_long], hangs_up: bool) -> bool {
    use std::sync::atomic::Ordering;
    let body = "/bin/cat \"$d/0\"\nIFS= read -r request\nexit 7\n";
    let stand = Stand::new("links-behind", body, &[LOADED]);
    let (mut links, pid, started) = claimed(&stand).loaded();
    let mut held = stand.answers(&pid);
    PARKED.store(false, Ordering::SeqCst);
    FREED.store(false, Ordering::SeqCst);
    let mut unreaped = Unreaped::new(&pid, &started);
    let ((outcome, returned), written) = beside(
        || (links.cases(&text("x")), Instant::now()),
        move |asking| {
            let freed = Freed;
            let what = "the module reaps the child and waits for the answers' end";
            if !polls_behind(asking, polls, || unreaped.reaped(), what) {
                return None;
            }
            asking.signal();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !PARKED.load(Ordering::SeqCst) {
                assert!(Instant::now() < deadline, "the asking thread parks");
                std::thread::yield_now();
            }
            let wrote = std::io::Write::write_all(&mut held, b"{\"n\": 1, \"ok\": []}\n").is_ok();
            let held = (!hangs_up).then_some(held);
            drop(freed);
            let deadline = Instant::now() + Duration::from_secs(20);
            while !asking.returned() {
                assert!(Instant::now() < deadline, "the call returns");
                std::thread::sleep(Duration::from_millis(1));
            }
            drop(held);
            wrote.then_some(unreaped.seen)
        },
    );
    assert_eq!(
        outcome,
        Err(Failure(text(&format!("{HELD} exited 7")))),
        "{hangs_up}"
    );
    written.is_some_and(|seen| returned.duration_since(seen) < super::child::SETTLE)
}

/// The module counts the queued bytes between its wait for the child and its next poll, so a sleep
/// in a poll seen after the reap places the case's write behind that count. The signal parks the
/// asking thread in its handler while the case writes a whole answer and, in the second arm, closes
/// its write end, so the module's next poll meets the answer, with the hangup in that arm.
///
/// The case runs under [`alone`]: the handler is the whole process's, and a child that another
/// test thread forks holds a copy of the case's write end until its `execve`.
#[test]
fn an_answer_written_behind_the_exit_gives_the_held_sentence() {
    if started_again(ALONE).is_none() {
        return alone(BEHIND);
    }
    let Some(polls) = polls() else {
        return;
    };
    handled(park);
    for hangs_up in [false, true] {
        let placed = (0..3).any(|_| written_behind(polls, hangs_up));
        assert!(placed, "{hangs_up}: an attempt writes inside the wait");
    }
}

/// A write from an address outside the case's memory fails and can leave the pipe readable with no
/// byte queued. If `poll` reports no `POLLIN` after the failed write, the test skips that iteration.
///
/// The case runs under [`alone`]: a child that another test thread forks holds a copy of the case's
/// write end until its `execve`, which keeps the hangup back.
#[test]
fn a_hangup_with_nothing_queued_behind_the_exit_ends_the_answers() {
    if started_again(ALONE).is_none() {
        return alone(HANGUP);
    }
    for readable in [true, false] {
        let stand = Stand::new("links-hangup", EXITS_ON_GO, &[LOADED]);
        let (links, pid, started) = claimed(&stand).loaded();
        let held = stand.answers(&pid);
        if readable {
            // SAFETY: `held` keeps the descriptor open, and the kernel refuses the address 1 with
            // `EFAULT` and reads no memory there.
            let wrote =
                unsafe { libc::write(held.as_raw_fd(), std::ptr::without_provenance(1), 4096) };
            let refused = std::io::Error::last_os_error().raw_os_error();
            assert_eq!((wrote, refused), (-1, Some(libc::EFAULT)));
        }
        let reader = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(format!("/proc/{pid}/fd/1"))
            .expect("the answers' pipe opens for reading");
        let mut seen = libc::pollfd {
            fd: reader.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let mut queued: libc::c_int = -1;
        // SAFETY: `seen` is one initialized `pollfd` and `queued` one `c_int`, both locals that
        // outlive their call, and `reader` keeps the descriptor open.
        let asked = unsafe {
            [
                libc::poll(&raw mut seen, 1, 0),
                libc::ioctl(reader.as_raw_fd(), libc::FIONREAD, &raw mut queued),
            ]
        };
        assert!(
            asked[0] >= 0 && asked[1] == 0,
            "the pipe is polled and counted"
        );
        assert_eq!(queued, 0, "{readable}: the pipe holds no byte");
        if readable && seen.revents & libc::POLLIN == 0 {
            eprintln!("this kernel leaves the pipe unreadable, so the property is not exercised");
            continue;
        }
        assert_eq!(seen.revents & libc::POLLIN != 0, readable, "{readable}");
        drop(reader);
        stand.go();
        exits_unreaped(&pid);
        drop(held);
        let (closed, took) = timed(|| links.close());
        assert_eq!(closed, Ok(()), "{readable}");
        assert!(took < super::child::SETTLE, "{readable}: {took:?}");
        assert!(gone(&pid, &started), "{readable}: the child is reaped");
    }
}

static INTERRUPTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

extern "C" fn interrupt(_signal: libc::c_int) {
    INTERRUPTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// The case runs under [`alone`]: the handler it installs is the whole process's.
#[test]
fn a_poll_interrupted_behind_the_exit_keeps_the_deadline_of_the_wait() {
    if started_again(ALONE).is_none() {
        return alone(INTERRUPTED);
    }
    let Some(polls) = polls() else {
        return;
    };
    handled(interrupt);
    let body = format!("/bin/cat \"$d/0\"\nIFS= read -r request\n{HOLD}exit 7\n");
    let stand = Stand::new("links-interrupted", &body, &[LOADED]);
    let holder = Holder::new(&stand);
    let (mut links, pid, started) = claimed(&stand).loaded();
    let mut unreaped = Unreaped::new(&pid, &started);
    let ((outcome, returned), (seen, sent)) = beside(
        || (links.cases(&text("x")), Instant::now()),
        move |asking| {
            let mut sent = 0_usize;
            let deadline = Instant::now() + Duration::from_secs(20);
            while !asking.returned() {
                assert!(Instant::now() < deadline, "the call returns");
                if unreaped.reaped() && waits_in(asking.id, polls) {
                    asking.signal();
                    sent += 1;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            (unreaped.seen, sent)
        },
    );
    assert_eq!(outcome, Err(Failure(text(&format!("{HELD} exited 7")))));
    let waited = returned.duration_since(seen);
    assert!(
        waited >= super::child::SETTLE && waited < ENDING,
        "{waited:?} from the last sight of the unreaped child"
    );
    let handled = INTERRUPTS.load(std::sync::atomic::Ordering::SeqCst);
    assert!(
        sent > 0 && handled > 0,
        "{sent} signals went to the thread asleep in a poll behind the exit, and {handled} ran"
    );
    holder.release();
    assert!(holder_ends(&stand), "the holder ends at its release");
}

/// The asking thread inherits the signal mask of the case's thread, so the case opens SIGUSR1
/// itself.
#[test]
fn the_interrupted_poll_case_passes_from_a_start_with_sigusr1_blocked() {
    crate::restart::passes_under(module_path!(), INTERRUPTED, &["--block-signal=USR1"]);
}

/// A wait of the case's own takes the exit of the child the handle holds, so each wait of the
/// module fails with `ECHILD`. The request and the close meet it at the first read of the exit,
/// and a refused request meets it where the module stops the child.
///
/// The case runs under [`alone`] and starts one stand-in per arm, so the id of the reaped
/// stand-in names no child of the process when the module waits on it.
#[test]
fn an_exit_that_another_wait_took_is_reported_as_unread() {
    if started_again(ALONE).is_none() {
        return alone(UNWAITED);
    }
    let unread = "the exit of `python3` cannot be read, so the module did not signal it: No child \
                  processes (os error 10)";
    let unwritten = "a request to `python3` holds a surrogate pair, which its JSON would read as \
                     one character, so nothing was written; ";
    let pair = Text::from_code_points([0xd83d, 0xde00]).expect("code points");
    for arm in ["request", "close", "refusal"] {
        let stand = Stand::new("links-unwaited", EXITS_ON_GO, &[LOADED]);
        let (mut links, pid, started) = claimed(&stand).loaded();
        stand.go();
        exits_unreaped(&pid);
        let id: libc::pid_t = pid.parse().expect("the stand-in's id is a number");
        let mut status = -1;
        // SAFETY: `waitpid` writes the status into a local that outlives the call.
        let reaped = unsafe { libc::waitpid(id, &raw mut status, libc::WNOHANG) };
        assert_eq!(
            (reaped, status),
            (id, 0),
            "{arm}: the case's wait takes the exit"
        );
        assert!(gone(&pid, &started), "{arm}: the child is reaped");
        let failure = |lead: &str| Failure(text(&format!("{lead}{unread}")));
        match arm {
            "request" => {
                assert_eq!(links.cases(&text("x")), Err(failure("")));
                assert_eq!(links.definitions(&text("x")), Err(failure("")));
            }
            "close" => assert_eq!(links.close(), Err(failure(""))),
            _ => assert_eq!(links.cases(&pair), Err(failure(unwritten))),
        }
    }
}

/// Once the answers end, the module closes the child's input: a child that closed its answers and
/// reads its input to the end exits with its own status inside [`ENDING`].
#[test]
fn the_end_of_the_answers_closes_the_input_of_the_child() {
    let body = "/bin/cat \"$d/0\"\nexec 1>&-\nwhile IFS= read -r request; do :; done\nexit 9\n";
    let stand = Stand::new("links-input", body, &[LOADED]);
    let (mut links, pid, started) = stand.loaded();
    let asked = Instant::now();
    assert_eq!(
        links.cases(&text("x")),
        Err(Failure(text(&format!("{CLOSED} and exited 9"))))
    );
    assert!(asked.elapsed() < ENDING, "the closed input ends the child");
    assert!(gone(&pid, &started), "the child is reaped");
}

/// A child that closes its answers between two requests, or ends in the middle of an answer, gives
/// its own status; each later request and the close repeat the sentence.
#[test]
fn answers_closed_between_requests_or_cut_in_the_middle_give_the_status_of_the_child() {
    let between = "/bin/cat \"$d/0\"\nIFS= read -r request\n/bin/cat \"$d/1\"\nexit 5\n";
    let cut = "/bin/cat \"$d/0\"\nIFS= read -r request\n/bin/cat \"$d/1\"\nIFS= read -r request\n/bin/cat \"$d/2\"\nexit 0\n";
    let one = "{\"n\": 1, \"ok\": [null]}\n";
    let cases: [(&str, &[&str], &str); 2] = [
        (between, &[LOADED, one], "exited 5"),
        (cut, &[LOADED, one, "{\"n\": 2, \"ok"], "exited 0"),
    ];
    for (body, answers, ending) in cases {
        let stand = Stand::new("links-closed", body, answers);
        let (mut links, pid, started) = stand.loaded();
        assert_eq!(links.cases(&text("x")), Ok(Ok(vec![None])));
        let Err(sentence) = links.cases(&text("x")) else {
            panic!("the child ended");
        };
        assert!(own(&sentence, ending), "{sentence}");
        assert!(gone(&pid, &started), "the child is reaped");
        assert_eq!(links.definitions(&text("x")), Err(sentence.clone()));
        assert_eq!(links.close(), Err(sentence));
    }
}

/// An answer that is no JSON, repeats a key, has another shape for its request or another number,
/// above or below, or comes twice, ends the child by the module's SIGKILL, well inside [`ENDING`],
/// and the sentence says so; the child reads nothing more and would stay for 60 s.
#[test]
fn a_refused_answer_stops_and_reaps_the_child() {
    let json = "an answer of `python3` is no JSON: ";
    let twice = "`python3` wrote more than one answer to a request";
    let rows = [
        ('c', "not json\n", json),
        ('c', "{\"n\": 1, \"ok\": [], \"ok\": []}\n", json),
        ('c', "{\"n\": 1, \"ok\": 7}\n", SHAPE),
        ('c', "{\"n\": 1, \"ok\": [7]}\n", SHAPE),
        ('c', "{\"n\": 1, \"ok\": [[\"A\", 1]]}\n", SHAPE),
        ('c', "{\"n\": 1}\n", SHAPE),
        ('c', "{\"n\": \"1\", \"ok\": []}\n", SHAPE),
        ('c', "{\"n\": 1, \"ok\": [], \"extra\": 1}\n", SHAPE),
        ('c', "{\"n\": 1, \"ok\": [], \"step\": \"read\"}\n", SHAPE),
        (
            'c',
            "{\"n\": 1, \"ok\": [], \"failed\": {\"kind\": \"type\", \"class\": \"list\"}}\n",
            SHAPE,
        ),
        (
            'c',
            "{\"n\": 1, \"failed\": {\"kind\": \"type\", \"class\": \"list\", \"text\": \"\"}}\n",
            SHAPE,
        ),
        (
            'c',
            "{\"n\": 1, \"failed\": {\"kind\": \"type\", \"class\": \"list\", \"more\": 1}}\n",
            SHAPE,
        ),
        (
            'c',
            "{\"n\": 1, \"failed\": {\"kind\": \"exit\", \"class\": \"X\"}}\n",
            SHAPE,
        ),
        (
            'c',
            "{\"n\": 1, \"failed\": {\"kind\": \"other\", \"class\": \"X\", \"text\": \"\"}}\n",
            SHAPE,
        ),
        ('c', "{\"n\": 2, \"ok\": []}\n", NUMBER),
        ('c', "{\"n\": 0, \"ok\": []}\n", NUMBER),
        (
            'c',
            "{\"n\": 1, \"ok\": []}\n{\"n\": 2, \"ok\": []}\n",
            twice,
        ),
        ('d', "{\"n\": 1, \"ok\": {\"names\": [\"A\"]}}\n", SHAPE),
        (
            'd',
            "{\"n\": 1, \"ok\": {\"names\": [\"A\"], \"next\": null}}\n",
            SHAPE,
        ),
        (
            'd',
            "{\"n\": 1, \"ok\": {\"names\": \"A\", \"next\": null}}\n",
            SHAPE,
        ),
        (
            'd',
            "{\"n\": 1, \"ok\": {\"names\": [], \"next\": 1}}\n",
            SHAPE,
        ),
        (
            'd',
            "{\"n\": 1, \"ok\": {\"names\": [], \"next\": null, \"more\": 1}}\n",
            SHAPE,
        ),
        ('i', "{\"n\": 1, \"ok\": [[\"A\"]]}\n", SHAPE),
        ('i', "{\"n\": 1, \"ok\": [[\"A\"], [], []]}\n", SHAPE),
        ('i', "{\"n\": 1, \"ok\": [[\"A\", 1], []]}\n", SHAPE),
        (
            'c',
            "{\"n\": 1, \"step\": \"read\", \"failed\": {\"kind\": \"exception\", \"class\": \"X\", \"text\": \"t\"}}\n",
            SHAPE,
        ),
        ('c', "{\"n\": 2}\n", NUMBER),
        (
            'c',
            "{\"n\": 1, \"failed\": {\"kind\": \"exception\", \"class\": \"X\", \"text\": \"t\", \"more\": 1}}\n",
            SHAPE,
        ),
        (
            'c',
            "{\"n\": 1, \"failed\": {\"kind\": \"pair\"}}\n",
            ANSWERED_PAIR,
        ),
        (
            'd',
            "{\"n\": 1, \"failed\": {\"kind\": \"pair\"}}\n",
            ANSWERED_PAIR,
        ),
        (
            'c',
            "{\"n\": 1, \"failed\": {\"kind\": \"pair\", \"class\": \"X\"}}\n",
            SHAPE,
        ),
    ];
    for (request, answer, refusal) in rows {
        let stand = Stand::new("links-refused", ONE_THEN_STAY, &[LOADED, answer]);
        let (mut links, pid, started) = stand.loaded();
        let asked = Instant::now();
        let outcome = match request {
            'c' => links.cases(&text("x")).map(drop),
            'd' => links.definitions(&text("x")).map(drop),
            _ => links.identifiers(&texts(&["x", "y"])).map(drop),
        };
        let Err(failure) = outcome else {
            panic!("{answer:?} is refused");
        };
        let failure = sentence(&failure);
        assert!(
            failure.starts_with(refusal) && failure.ends_with(KILLED),
            "{answer:?}: {failure}"
        );
        assert!(asked.elapsed() < ENDING, "the module ends the child itself");
        assert!(gone(&pid, &started), "the child is reaped");
    }
}

/// An answer of `file` whose step is neither half, that failed without its step or with a failure of
/// another shape, or whose texts have another shape, is refused.
#[test]
fn a_file_answer_without_its_half_is_refused() {
    for answer in [
        "{\"n\": 1, \"step\": \"other\", \"failed\": {\"kind\": \"type\", \"class\": \"list\"}}\n",
        "{\"n\": 1, \"step\": 1, \"failed\": {\"kind\": \"type\", \"class\": \"list\"}}\n",
        "{\"n\": 1, \"failed\": {\"kind\": \"type\", \"class\": \"list\"}}\n",
        "{\"n\": 1, \"step\": \"read\", \"failed\": {\"kind\": \"exit\", \"class\": \"X\"}}\n",
        "{\"n\": 1, \"ok\": {\"code\": \"x\"}}\n",
        "{\"n\": 1, \"ok\": {\"code\": 1, \"masked\": \"x\"}}\n",
        "{\"n\": 1, \"ok\": {\"code\": \"x\", \"masked\": \"x\", \"more\": 1}}\n",
    ] {
        let stand = Stand::new("links-half", ONE_THEN_STAY, &[LOADED, answer]);
        let (mut links, pid, started) = stand.loaded();
        let path = stand.scratch.0.join("root/a.rs");
        assert_eq!(
            links.file(&text("a.rs"), &path),
            Err(Failure(text(&format!("{SHAPE}{KILLED}")))),
            "{answer:?}"
        );
        assert!(gone(&pid, &started), "the child is reaped");
    }
}

/// A text that holds a high surrogate directly followed by a low one is refused before any byte of
/// its request is written, in each request, and the child is stopped; a lone surrogate of either
/// half goes out.
#[test]
fn a_request_with_a_surrogate_pair_is_refused_unwritten() {
    let observed = "/bin/cat \"$d/0\"\n{ : > \"$d/watching\"; /bin/cat > \"$d/seen\"; : > \"$d/done\"; } <&0 >/dev/null &\nuntil [ -s \"$d/seen\" ]; do /bin/sleep 0.01; done\n/bin/sleep 0.2\n/bin/cat \"$d/1\"\nexec /bin/sleep 60\n";
    let watched = |stand: &Stand| {
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while !stand.scratch.0.join("watching").exists() {
            assert!(Instant::now() < deadline, "the observer starts");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let seen = |stand: &Stand| {
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while !stand.scratch.0.join("done").exists() {
            assert!(Instant::now() < deadline, "the observer reads to the end");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        fs::read(stand.scratch.0.join("seen")).expect("the observer's copy reads")
    };
    let pair = Text::from_code_points([0x61, 0xd83d, 0xde00]).expect("code points");
    let refusal = "a request to `python3` holds a surrogate pair, which its JSON would read as one \
                   character, so nothing was written";
    for request in ['d', 'i', 'c', 'f'] {
        let stand = Stand::new("links-pair", observed, &[LOADED]);
        let (mut links, pid, started) = stand.loaded();
        watched(&stand);
        let outcome = match request {
            'd' => links.definitions(&pair).map(drop),
            'i' => links.identifiers(&[text("x"), pair.clone()]).map(drop),
            'c' => links.cases(&pair).map(drop),
            _ => links.file(&pair, &stand.scratch.0.join("a.rs")).map(drop),
        };
        let Err(failure) = outcome else {
            panic!("the pair is refused");
        };
        assert_eq!(failure, Failure(text(&format!("{refusal}{KILLED}"))));
        assert!(gone(&pid, &started), "the child is reaped");
        assert_eq!(seen(&stand), b"", "nothing was written");
    }
    let lone = Text::from_code_points([0xde00, 0x61, 0xd83d]).expect("code points");
    let stand = Stand::new(
        "links-lone",
        observed,
        &[LOADED, "{\"n\": 1, \"ok\": []}\n"],
    );
    let (mut links, ..) = stand.loaded();
    assert_eq!(links.cases(&lone), Ok(Ok(Vec::new())));
    drop(links);
    assert_eq!(
        seen(&stand),
        b"{\"n\": 1, \"ask\": \"cases\", \"name\": \"\\ude00a\\ud83d\"}\n"
    );
}

const TAKES_A_BYTE: &str = "/bin/dd bs=1 count=1 of=/dev/null 2>/dev/null\nexec 0<&-\n: > \"$d/closed\"\nuntil [ -e \"$d/go\" ]; do /bin/sleep 0.01; done\n";

/// `write_failed` returns once the stand-in has marked its closed input and the asking thread then
/// sleeps in a poll, or once the thread's call has returned. Where the stand-in held the last read
/// end of the request pipe, a poll that still holds that pipe returns at once with the pipe's
/// error, so the sleep shows that the module's write has failed.
fn write_failed(stand: &Stand, asking: &Asking, polls: &[libc::c_long]) {
    let closed = stand.scratch.0.join("closed");
    polls_behind(
        asking,
        polls,
        || closed.exists(),
        "the module's write fails once the child closed its input",
    );
}

/// A request the child does not read whole ends the child by the module's SIGKILL: at once where the
/// child answers after taking one byte of it, and [`ENDING`] after the failed write where the child
/// closed its input and stays.
#[test]
fn a_request_the_child_does_not_take_stops_and_reaps_the_child() {
    let closed = "/bin/cat \"$d/0\"\nexec 0<&-\nexec /bin/sleep 60\n";
    let early = "/bin/cat \"$d/0\"\n/bin/dd bs=1 count=1 of=/dev/null 2>/dev/null\n/bin/cat \"$d/1\"\nexec /bin/sleep 60\n";
    let before = "`python3` answered before its request was whole";
    let long = text(&varied(1 << 20));
    for (body, refusal, waits) in [(closed, UNWRITTEN, true), (early, before, false)] {
        let stand = Stand::new("links-untaken", body, &[LOADED, "{\"n\": 1, \"ok\": []}\n"]);
        let (mut links, pid, started) = stand.loaded();
        let (outcome, took) = timed(|| links.cases(&long));
        assert_eq!(outcome, Err(Failure(text(&format!("{refusal}{KILLED}")))));
        assert_eq!(took >= ENDING, waits, "{refusal}");
        assert!(gone(&pid, &started), "the child is reaped");
    }
}

/// The child closes its input and answers once the module's write has failed, so the write's error
/// stays first in the sentence, and the module's SIGKILL ends the child at the answer.
///
/// The case runs under [`alone`]: a child that another test thread forks while the stand-in starts
/// holds a copy of the request pipe's read end until its `execve`, and the module's write fails
/// only once every read end is closed.
#[test]
fn an_answer_behind_a_failed_write_keeps_the_error_of_the_write_first() {
    if started_again(ALONE).is_none() {
        return alone(LATE);
    }
    let Some(polls) = polls() else {
        return;
    };
    let body = format!("/bin/cat \"$d/0\"\n{TAKES_A_BYTE}/bin/cat \"$d/1\"\nexec /bin/sleep 60\n");
    let stand = Stand::new("links-late", &body, &[LOADED, "{\"n\": 1, \"ok\": []}\n"]);
    let (mut links, pid, started) = claimed(&stand).loaded();
    let long = text(&varied(1 << 20));
    let ((outcome, took), ()) = beside(
        || timed(|| links.cases(&long)),
        |asking| {
            let go = Go(&stand);
            write_failed(&stand, asking, polls);
            drop(go);
        },
    );
    assert_eq!(
        outcome,
        Err(Failure(text(&format!(
            "{UNWRITTEN}; `python3` answered before its request was whole{KILLED}"
        ))))
    );
    assert!(took < ENDING, "the module ends the child at its answer");
    assert!(gone(&pid, &started), "the child is reaped");
}

/// A child that closes its answers and stays running past [`ENDING`] is stopped by the module's
/// SIGKILL, and the sentence gives no status of the child's.
#[test]
fn a_child_that_closes_its_answers_and_stays_is_stopped_by_the_module() {
    let body = "/bin/cat \"$d/0\"\nIFS= read -r request\nexec 1>&-\nexec /bin/sleep 60\n";
    let stand = Stand::new("links-stays", body, &[LOADED]);
    let (mut links, pid, started) = stand.loaded();
    let asked = Instant::now();
    assert_eq!(
        links.cases(&text("x")),
        Err(Failure(text(&format!(
            "{CLOSED} and still ran 5 s after{KILLED}"
        ))))
    );
    assert!(asked.elapsed() >= ENDING, "the module waits out the bound");
    assert!(gone(&pid, &started), "the child is reaped");
}

/// The time between the module's failed write and the end of the answers.
const GAP: Duration = Duration::from_secs(3);

/// The failed write starts the grace period even when the answers end later. Delaying the end of
/// the answers by [`GAP`] separates the two candidate deadlines.
#[test]
fn the_grace_after_a_failed_write_counts_from_the_write() {
    let Some(polls) = polls() else {
        return;
    };
    let body = format!("/bin/cat \"$d/0\"\n{TAKES_A_BYTE}exec 1>&-\nexec /bin/sleep 60\n");
    let stand = Stand::new("links-grace", &body, &[LOADED]);
    let (mut links, pid, started) = stand.loaded();
    let long = text(&varied(1 << 20));
    let ((outcome, elapsed), ()) = beside(
        || timed(|| links.cases(&long)),
        |asking| {
            let go = Go(&stand);
            write_failed(&stand, asking, polls);
            std::thread::sleep(GAP);
            drop(go);
        },
    );
    assert_eq!(
        outcome,
        Err(Failure(text(&format!(
            "{UNWRITTEN}; {CLOSED} and still ran 5 s after that write{KILLED}"
        ))))
    );
    assert!(
        elapsed >= ENDING && elapsed < ENDING + GAP - Duration::from_secs(1),
        "{elapsed:?}"
    );
    assert!(gone(&pid, &started), "the child is reaped");
}

/// A handle dropped without its close stops and reaps the child it holds, which reads nothing and
/// would stay for 60 s.
#[test]
fn a_dropped_handle_stops_and_reaps_its_child() {
    let stand = Stand::new(
        "links-drop",
        "/bin/cat \"$d/0\"\nexec /bin/sleep 60\n",
        &[LOADED],
    );
    let (links, pid, started) = stand.loaded();
    let dropped = Instant::now();
    drop(links);
    assert!(
        dropped.elapsed() < ENDING,
        "the module ends the child itself"
    );
    assert!(gone(&pid, &started), "the dropped child is reaped");
}

/// The close reads the answers to their end: a child that writes once its input closed is refused,
/// and reaped, where one that writes nothing closes clean.
#[test]
fn the_close_refuses_bytes_past_the_last_answer() {
    let body = format!("{ANSWERS}printf 'late\\n'\nexit 0\n");
    let stand = Stand::new("links-surplus", &body, &[LOADED]);
    let (links, pid, started) = stand.loaded();
    let Err(failure) = links.close() else {
        panic!("the surplus is refused");
    };
    assert!(
        sentence(&failure).starts_with("`python3` wrote past its last answer"),
        "{failure}"
    );
    assert!(gone(&pid, &started), "the child is reaped");
    let stand = Stand::new("links-clean", &format!("{ANSWERS}exit 0\n"), &[LOADED]);
    let (links, ..) = stand.loaded();
    assert_eq!(links.close(), Ok(()));
}

const SIGCHLD_ROLE: &str = "KESTRIKE_LINKS_SIGCHLD_ROLE";
const SIGCHLD_STARTED: &str = "KESTRIKE_LINKS_SIGCHLD_STARTED";

#[test]
fn a_start_under_an_auto_reaped_sigchld_is_refused_before_any_child() {
    if started_again(SIGCHLD_STARTED).is_some() {
        let role = std::env::var_os(SIGCHLD_ROLE).expect("the role is given a mode");
        let (mode, dir) = role.as_bytes().split_at(
            role.as_bytes()
                .iter()
                .position(|&byte| byte == b':')
                .expect("a mode"),
        );
        let mode = std::str::from_utf8(mode).expect("the mode is UTF-8");
        let dir = std::path::PathBuf::from(OsStr::from_bytes(&dir[1..]));
        // SAFETY: all-zero bytes are a valid `sigaction`, and `sigaction` only reads the local record.
        let set = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            match mode {
                "ignored" => action.sa_sigaction = libc::SIG_IGN,
                "nocldwait" => action.sa_flags = libc::SA_NOCLDWAIT,
                _ => {}
            }
            libc::sigaction(libc::SIGCHLD, &raw const action, std::ptr::null_mut())
        };
        assert_eq!(set, 0, "the role sets SIGCHLD");
        let env = vec![("PATH".into(), single_path(&dir))];
        let refusal = match mode {
            "ignored" => Some(crate::process::SIGCHLD_IGNORED),
            "nocldwait" => Some(crate::process::SIGCHLD_NOCLDWAIT),
            _ => None,
        };
        match (start(&dir.join("root"), &env, null()), refusal) {
            (Err(failure), Some(reason)) => assert_eq!(
                failure,
                Failure(text(&format!("`python3` is not started: {reason}")))
            ),
            (Ok(Started::Loaded(links)), None) => assert_eq!(links.close(), Ok(())),
            (other, _) => panic!("{mode}: {other:?}"),
        }
        fs::write(dir.join(format!("ran.{mode}")), "").expect("the role records its run");
        return;
    }
    for mode in ["ignored", "nocldwait", "default"] {
        let stand = Stand::new("links-sigchld", ANSWERS, &[LOADED]);
        let mut role = std::ffi::OsString::from(format!("{mode}:"));
        role.push(&stand.scratch.0);
        let mut command =
            std::process::Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args([
                "links::tests::a_start_under_an_auto_reaped_sigchld_is_refused_before_any_child",
                "--exact",
                "--test-threads=1",
                "-q",
            ])
            .env(SIGCHLD_ROLE, role)
            .stdin(std::process::Stdio::null());
        let started = Start::of(&mut command, SIGCHLD_STARTED);
        let output = command.output().expect("the role runs");
        assert!(
            output.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        started.expect_taken();
        assert!(
            stand.scratch.0.join(format!("ran.{mode}")).exists(),
            "{mode}: the role ran"
        );
        assert_eq!(
            stand.scratch.0.join("pid").exists(),
            mode == "default",
            "{mode}: whether a child started"
        );
    }
}

#[test]
fn the_sigchld_role_runs_only_with_the_token_of_its_start() {
    crate::restart::runs_its_own_rows(
        module_path!(),
        "a_start_under_an_auto_reaped_sigchld_is_refused_before_any_child",
        SIGCHLD_STARTED,
        &[SIGCHLD_ROLE],
        3,
    );
}

/// `state` is field 3 of `/proc/<pid>/stat`, or `None` where no process has that id.
fn state(pid: &str) -> Option<char> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, fields) = stat.rsplit_once(')')?;
    fields.split_whitespace().next()?.chars().next()
}

#[test]
fn a_refusal_after_the_child_exited_sends_no_signal() {
    let stand = Stand::new("links-exited", EXITS_ON_GO, &[LOADED]);
    let (mut links, pid, started) = stand.loaded();
    stand.go();
    exits_unreaped(&pid);
    let pair = Text::from_code_points([0xd83d, 0xde00]).expect("code points");
    assert_eq!(
        links.cases(&pair),
        Err(Failure(text(
            "a request to `python3` holds a surrogate pair, which its JSON would read as one \
             character, so nothing was written"
        )))
    );
    assert!(gone(&pid, &started), "the child is reaped");
}

#[test]
fn an_answer_queued_before_a_short_request_is_refused() {
    let body = "/bin/cat \"$d/0\"\nuntil [ -e \"$d/go\" ]; do /bin/sleep 0.01; done\n/bin/cat \"$d/1\"\n: > \"$d/sent\"\nexec /bin/sleep 60\n";
    let stand = Stand::new("links-queued", body, &[LOADED, "{\"n\": 1, \"ok\": []}\n"]);
    let (mut links, pid, started) = stand.loaded();
    stand.go();
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while !stand.scratch.0.join("sent").exists() {
        assert!(Instant::now() < deadline, "the stand-in queues its answer");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        links.cases(&text("x")),
        Err(Failure(text(&format!(
            "`python3` answered before its request was whole{KILLED}"
        ))))
    );
    assert!(gone(&pid, &started), "the child is reaped");
}

/// `inheritable_pipe` makes a pipe whose two ends stay open across an `execve`, the reading end
/// first. It panics ahead of the pipe in a process that carries [`UNCLAIMED`].
fn inheritable_pipe<T>(stand: &T) -> (OwnedFd, OwnedFd) {
    use std::os::fd::FromRawFd;
    let _ = claimed(stand);
    let mut fds = [0; 2];
    // SAFETY: `pipe` writes two descriptors into the local array `fds`, which outlives the call.
    assert_eq!(
        unsafe { libc::pipe(fds.as_mut_ptr()) },
        0,
        "the pipe is made"
    );
    // SAFETY: `pipe` made both descriptors, and each has this single owner.
    unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
}

/// The stand-in lists each pipe among its descriptors with the descriptor's number, the access mode
/// of its entry and the pipe's name. The listing names the case's pipe at two numbers: descriptor 2,
/// open for writing, the end that the start receives as the standard error without close-on-exec,
/// and the reading end's number, open for reading. The reading end is the control arm: it is
/// inheritable too and reaches the child through ordinary inheritance.
///
/// A child started while a process holds an inheritable descriptor can inherit it and keep the pipe
/// open, so [`alone`] isolates the pipe's creation to a process that runs this one case on one test
/// thread. Descriptor inheritance is confined to the stand-in and its descendants, including
/// `/usr/bin/find`.
#[test]
fn an_inheritable_standard_error_above_two_stays_out_of_the_child() {
    if started_again(ALONE).is_none() {
        return alone(INHERITABLE);
    }
    let listing = "/usr/bin/find /proc/$$/fd -mindepth 1 -lname 'pipe:*' -printf '%f %m %l\\n'";
    let body = format!("{listing} > \"$d/fds\" || exit 105\n{ANSWERS}");
    let stand = Stand::new("links-errors", &body, &[LOADED]);
    let (reader, writer) = inheritable_pipe(&stand);
    let kept = reader.as_raw_fd().to_string();
    let pipe = fs::read_link(format!("/proc/self/fd/{kept}")).expect("the pipe has a name");
    let pipe = pipe.to_str().expect("the pipe's name is text");
    let root = claimed(&stand).scratch.0.join("root");
    let Ok(Started::Loaded(links)) = start(&root, &stand.env, writer) else {
        panic!("the stand-in loads");
    };
    assert_eq!(links.close(), Ok(()));
    let listed = stand.read("fds");
    let mut holds: Vec<(&str, &str)> = listed
        .lines()
        .map(|line| {
            let mut fields = line.splitn(3, ' ');
            let mut field = || fields.next().expect("a number, a mode and a name");
            (field(), field(), field())
        })
        .filter(|(_, _, name)| *name == pipe)
        .map(|(number, mode, _)| (number, mode))
        .collect();
    holds.sort_unstable();
    let mut expected = [("2", "300"), (kept.as_str(), "500")];
    expected.sort_unstable();
    assert_eq!(holds, expected, "{listed}");
    drop(reader);
}

/// The path rule refuses an empty path, which normalizes to `.`, and passes `.` itself, which a
/// pure POSIX path keeps as its own normal form.
#[test]
fn the_anchor_path_rule_refuses_the_empty_path_and_passes_one_dot() {
    let spelled = |path: &str| super::anchor::spelled(&Text::from(path));
    assert!(!spelled(""));
    assert!(spelled("."));
    assert!(spelled("crates/planted/item.rs"));
    for path in [
        "./x", "x//y", "x/", "x/./y", "x/.", "/x", "//x", "x/../y", "..",
    ] {
        assert!(!spelled(path), "{path}");
    }
}

#[test]
fn the_places_of_a_quote_overlap_reach_the_last_code_point_and_stop_at_a_longer_quote() {
    let points = |text: &str| text.chars().map(u32::from).collect::<Vec<u32>>();
    let places = |code: &str, quote: &str| {
        let code = points(code);
        super::anchor::places(&code, &code, &points(quote))
    };
    assert_eq!(places("aaa", "aa"), [0, 1]);
    assert_eq!(places("xya", "a"), [2]);
    assert_eq!(places("ab", "abc"), Vec::<usize>::new());
    let (code, masked) = (points("say(\"ok\")"), points("say(\"   )"));
    assert_eq!(
        super::anchor::places(&code, &masked, &points("ok")),
        Vec::<usize>::new()
    );
    assert_eq!(super::anchor::places(&code, &masked, &points("\"ok")), [4]);
}

#[path = "../tests/links/deadline.rs"]
mod deadline;

fn cited_text(label: &str) -> (Scratch, std::path::PathBuf) {
    let scratch = Scratch::new(label);
    let path = scratch.0.join("cited.txt");
    fs::write(&path, "one\n").expect("the cited file is written");
    (scratch, path)
}

/// A `..` after `docs/loop` cannot bypass the loop: the walk must resolve `docs/loop` before it can
/// visit the parent.
#[test]
fn the_anchor_resolve_refuses_a_walk_that_stops_at_a_looping_link() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new("links-resolve");
    let root = scratch.0.join("root");
    fs::create_dir_all(root.join("docs")).expect("the tree is made");
    fs::write(scratch.0.join("outside.txt"), "one\n").expect("the outside file is written");
    fs::write(root.join("docs/in.txt"), "one\n").expect("the inside file is written");
    symlink("loop", root.join("docs/loop")).expect("the loop is made");
    symlink(scratch.0.join("outside.txt"), root.join("docs/out.txt")).expect("the link is made");
    symlink("loop/../out.txt", root.join("docs/via-out.txt")).expect("the link is made");
    symlink("loop/../in.txt", root.join("docs/via-in.txt")).expect("the link is made");
    symlink("in.txt", root.join("docs/direct.txt")).expect("the link is made");
    let inside = Some(root.join("docs/in.txt"));
    let rows = [
        ("docs/via-out.txt", false, None),
        ("docs/via-in.txt", false, None),
        ("docs/out.txt", true, None),
        ("docs/direct.txt", true, inside.clone()),
        ("docs/in.txt", true, inside),
    ];
    for (cited, whole, resolved) in rows {
        let walked = crate::paths::walks_whole(root.join(cited).as_os_str().as_bytes());
        assert_eq!(walked.expect("the path is walked"), whole, "{cited}");
        let found = super::anchor::resolved_under(&root, &Text::from(cited));
        assert_eq!(found, resolved, "{cited}");
    }
}

/// `opened` finds a regular file at the name ahead of its open, and a writerless FIFO takes the
/// name behind that test. The open returns for the FIFO, the test of the opened file finds no
/// regular file, and `opened` returns before the deadline. In the control, `opened` returns the
/// original file's text.
#[test]
fn a_fifo_that_takes_the_name_of_a_text_file_ahead_of_its_open_is_no_file() {
    use super::anchor::{Opened, Step, opened};
    for swapped in [true, false] {
        let (scratch, path) = cited_text("links-swap");
        let fifo = scratch.0.join("fifo");
        mkfifo(&fifo);
        let mut swap = |step: Step, _: Option<&fs::File>| {
            if swapped && step == Step::Named {
                fs::rename(&fifo, &path).expect("the FIFO takes the name");
            }
        };
        let (read, released) = deadline::within(&path, || opened(&path, &mut || false, &mut swap));
        assert!(
            !released,
            "{swapped}: the open returns with no writer opened on the FIFO, which {:?} allow",
            deadline::DEADLINE
        );
        let expected = if swapped {
            Opened::NoFile
        } else {
            Opened::Text("one\n".to_owned())
        };
        assert_eq!(read, expected, "{swapped}");
    }
}

fn text_of(path: &std::path::Path) -> super::anchor::Opened {
    super::anchor::opened(path, &mut || false, &mut |_, _| {})
}

/// A fresh `opened` call confirms that the path resolves to the replacement, so the original text
/// distinguishes a read from the open file from a second lookup by name.
#[test]
fn the_read_is_of_the_tested_file_whatever_takes_its_name() {
    use super::anchor::{Opened, Step, opened};
    for (taken_by_fifo, at) in [
        (true, Step::Opened),
        (false, Step::Opened),
        (true, Step::Tested),
        (false, Step::Tested),
    ] {
        let arm = format!("FIFO {taken_by_fifo}, at {at:?}");
        let (scratch, path) = cited_text("links-pin");
        let other = scratch.0.join("other");
        if taken_by_fifo {
            mkfifo(&other);
        } else {
            fs::write(&other, "two\n").expect("the second file is written");
        }
        let mut swap = |step: Step, _: Option<&fs::File>| {
            if step == at {
                fs::rename(&other, &path).expect("the other entry takes the name");
            }
        };
        let (read, released) = deadline::within(&path, || opened(&path, &mut || false, &mut swap));
        assert!(!released, "{arm}: the read opens no FIFO");
        assert_eq!(read, Opened::Text("one\n".to_owned()), "{arm}");
        let (anew, released) = deadline::within(&path, || text_of(&path));
        assert!(!released, "{arm}: the new open waits on no FIFO");
        let named = if taken_by_fifo {
            Opened::NoFile
        } else {
            Opened::Text("two\n".to_owned())
        };
        assert_eq!(anew, named, "{arm}");
    }
}

/// The regular-file control isolates the symlink as the cause of `Opened::NoFile`.
#[test]
fn a_link_that_takes_the_name_of_a_text_file_ahead_of_its_open_is_no_file() {
    use super::anchor::{Opened, Step, opened};
    for linked in [true, false] {
        let (scratch, path) = cited_text("links-swapped-link");
        let away = Scratch::new("links-swapped-link-outside");
        let outside = away.0.join("outside.txt");
        fs::write(&outside, "two\n").expect("the outside file is written");
        let other = scratch.0.join("other");
        if linked {
            std::os::unix::fs::symlink(&outside, &other).expect("the link is made");
        } else {
            fs::write(&other, "two\n").expect("the second file is written");
        }
        let mut swap = |step: Step, _: Option<&fs::File>| {
            if step == Step::Named {
                fs::rename(&other, &path).expect("the other entry takes the name");
            }
        };
        let read = opened(&path, &mut || false, &mut swap);
        let expected = if linked {
            Opened::NoFile
        } else {
            Opened::Text("two\n".to_owned())
        };
        assert_eq!(read, expected, "{linked}");
        assert_eq!(text_of(&outside), Opened::Text("two\n".to_owned()));
    }
}

/// Reading each target directly confirms that the symlink accounts for `Opened::NoFile`.
#[test]
fn a_link_at_the_name_of_a_text_file_is_no_file() {
    use super::anchor::Opened;
    let (scratch, target) = cited_text("links-final-link");
    let (away, outside) = cited_text("links-final-link-outside");
    for (name, to) in [("beside.txt", &target), ("away.txt", &outside)] {
        let link = scratch.0.join(name);
        std::os::unix::fs::symlink(to, &link).expect("the link is made");
        assert!(link.is_file(), "{name}: the link names a regular file");
        assert_eq!(text_of(&link), Opened::NoFile, "{name}");
        assert_eq!(text_of(to), Opened::Text("one\n".to_owned()), "{name}");
    }
    drop(away);
}

/// The value of `F_SETSIG` in Linux's `fcntl.h`.
const F_SETSIG: libc::c_int = 10;

/// [`Lease::over`] retries `F_SETLEASE` on `EAGAIN` until this timeout expires.
const LEASE_WAIT: Duration = Duration::from_secs(2);

/// The [`Lease`] watchdog requests an unlock if its wait on `ended` times out after `LEASE_RESCUE`.
const LEASE_RESCUE: Duration = Duration::from_secs(20);

/// `Lease` owns the descriptor that holds the process's write lease. The kernel signals a lease break
/// with `SIGURG`, which the process ignores by default. The watchdog requests an unlock if its wait on
/// `ended` times out after [`LEASE_RESCUE`]. If the watchdog times out, `Lease::drop` panics unless
/// the dropping thread is already panicking. Dropping `Lease` ends the watchdog and closes the
/// descriptor.
struct Lease {
    file: std::sync::Arc<fs::File>,
    done: Option<std::sync::mpsc::Sender<()>>,
    watchdog: Option<std::thread::JoinHandle<bool>>,
}

impl Lease {
    /// `take` creates `path` with `text` and takes the lease through that same open file description,
    /// so a child forked by another test thread shares the leased open file description.
    /// `take` is `None` where `F_SETLEASE` fails with `EINVAL`, or still answers `EAGAIN` after
    /// [`LEASE_WAIT`] for a file on NFS or SMB.
    ///
    /// # Panics
    ///
    /// `take` panics if the create, the write or `F_SETSIG` fails, `F_SETLEASE` fails with another
    /// error, or `F_SETLEASE` still answers `EAGAIN` after [`LEASE_WAIT`] on another file system.
    fn take(path: &std::path::Path, text: &str) -> Option<Self> {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)
            .expect("the leased file is created");
        Self::over(file, text, path)
    }

    /// `unnamed` creates a file that no directory entry names, on the file system of the directory
    /// `dir`, writes `text` to it and takes the lease through that same open file description.
    /// [`Lease::name`] gives the file its first directory entry. `unnamed` is `None` where
    /// [`Lease::take`] is, and where the open with `O_TMPFILE` fails with `EOPNOTSUPP`, the error of
    /// a file system without unnamed files, or with `EISDIR`, the error of a kernel without
    /// `O_TMPFILE`.
    ///
    /// # Panics
    ///
    /// `unnamed` panics if the open fails with another error, and where [`Lease::take`] panics
    /// after its create.
    fn unnamed(dir: &std::path::Path, text: &str) -> Option<Self> {
        let file = match Disk.open_unnamed(dir) {
            Ok(file) => file,
            Err(error) if matches!(error.raw_os_error(), Some(libc::EOPNOTSUPP | libc::EISDIR)) => {
                return None;
            }
            Err(error) => panic!("{}: O_TMPFILE: {error}", dir.display()),
        };
        Self::over(file, text, dir)
    }

    /// `over` writes `text` to `file` and takes the write lease through its open file description.
    /// The `F_SETLEASE` panic message includes `shown`.
    fn over(mut file: fs::File, text: &str, shown: &std::path::Path) -> Option<Self> {
        std::io::Write::write_all(&mut file, text.as_bytes()).expect("the leased file is written");
        // SAFETY: `file` keeps the descriptor open, and `F_SETSIG` takes an integer argument.
        let set = unsafe { libc::fcntl(file.as_raw_fd(), F_SETSIG, libc::SIGURG) };
        assert_eq!(set, 0, "F_SETSIG: {}", std::io::Error::last_os_error());
        let begun = Instant::now();
        loop {
            // SAFETY: `file` keeps the descriptor open, and `F_SETLEASE` takes an integer argument.
            if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLEASE, libc::F_WRLCK) } == 0 {
                break;
            }
            let error = std::io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::EINVAL) => return None,
                Some(libc::EAGAIN) if begun.elapsed() < LEASE_WAIT => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Some(libc::EAGAIN) if on_a_network_file_system(&file) => return None,
                _ => panic!("{}: F_SETLEASE: {error}", shown.display()),
            }
        }
        let file = std::sync::Arc::new(file);
        let (done, ended) = std::sync::mpsc::channel::<()>();
        let held = std::sync::Arc::clone(&file);
        let watchdog = std::thread::spawn(move || {
            let late =
                ended.recv_timeout(LEASE_RESCUE) == Err(std::sync::mpsc::RecvTimeoutError::Timeout);
            if late {
                // SAFETY: `held` keeps the descriptor open, and the command takes an integer argument.
                unsafe { libc::fcntl(held.as_raw_fd(), libc::F_SETLEASE, libc::F_UNLCK) };
            }
            late
        });
        Some(Self {
            file,
            done: Some(done),
            watchdog: Some(watchdog),
        })
    }

    /// # Panics
    ///
    /// `breaking` panics if `F_GETLEASE` fails.
    fn breaking(&self) -> bool {
        // SAFETY: the value keeps the descriptor open, and `F_GETLEASE` takes no argument.
        let held = unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_GETLEASE) };
        assert!(held >= 0, "F_GETLEASE: {}", std::io::Error::last_os_error());
        held != libc::F_WRLCK
    }

    /// `name` links the leased file as `name` in the open `directory`, which lies on the file's own
    /// file system. Linking preserves the write lease; opening or truncating the file triggers a
    /// lease break.
    fn name(&self, directory: &fs::File, name: &str) {
        Disk.link(&self.file, directory, OsStr::new(name))
            .expect("the leased file is linked");
    }

    fn names(&self) -> u64 {
        use std::os::unix::fs::MetadataExt;
        let status = self
            .file
            .metadata()
            .expect("the leased file's status reads");
        status.nlink()
    }

    fn give_up(&self) {
        // SAFETY: the value keeps the descriptor open, and the command takes an integer argument.
        let removed =
            unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_SETLEASE, libc::F_UNLCK) };
        assert_eq!(
            removed,
            0,
            "F_SETLEASE: {}",
            std::io::Error::last_os_error()
        );
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        drop(self.done.take());
        let late = self
            .watchdog
            .take()
            .is_some_and(|watchdog| watchdog.join().unwrap_or(false));
        if late && !std::thread::panicking() {
            panic!("the write lease stood for {LEASE_RESCUE:?}, and its watchdog removed it");
        }
    }
}

/// Whether `file` stands on NFS or SMB, whose clients answer `F_SETLEASE` with `EAGAIN` where the
/// server grants no delegation.
fn on_a_network_file_system(file: &fs::File) -> bool {
    // SAFETY: all-zero bytes are a valid `statfs`, which `fstatfs` overwrites for the open descriptor
    // of `file`.
    let kind = unsafe {
        let mut status: libc::statfs = std::mem::zeroed();
        assert_eq!(libc::fstatfs(file.as_raw_fd(), &mut status), 0);
        status.f_type
    };
    [0x6969, 0x517b, 0xff53_4d42, 0xfe53_4d42].contains(&kind)
}

fn leased(label: &str) -> Option<(Scratch, std::path::PathBuf, Lease)> {
    let scratch = Scratch::new(label);
    let path = scratch.0.join("cited.txt");
    let Some(lease) = Lease::take(&path, "one\n") else {
        eprintln!("the filesystem refuses a write lease, so the property is not exercised");
        return None;
    };
    Some((scratch, path, lease))
}

/// A descriptor of this process holds a write lease on the cited file. The first open begins the
/// lease break and fails with `EWOULDBLOCK`. The probe checks `lease.breaking()` before releasing the
/// lease to verify that the open triggered the break.
#[test]
fn a_text_file_under_a_write_lease_is_read_once_the_lease_breaks() {
    use super::anchor::{Opened, opened};
    let Some((_scratch, path, lease)) = leased("links-lease") else {
        return;
    };
    let mut broken = Vec::new();
    let mut probe = || {
        broken.push(lease.breaking());
        lease.give_up();
        false
    };
    let read = opened(&path, &mut probe, &mut |_, _| {});
    assert_eq!(read, Opened::Text("one\n".to_owned()));
    assert_eq!(
        broken,
        [true],
        "the probe is asked once, under the broken lease"
    );
}

#[test]
fn a_write_lease_that_stands_across_two_retries_is_waited_out() {
    use super::anchor::{Opened, Step, opened};
    let Some((_scratch, path, lease)) = leased("links-lease-held") else {
        return;
    };
    let opens = std::cell::Cell::new(0_usize);
    let mut broken = Vec::new();
    let mut probe = || {
        broken.push((opens.get(), lease.breaking()));
        if broken.len() == 3 {
            lease.give_up();
        }
        false
    };
    let mut count = |step: Step, _: Option<&fs::File>| {
        if step == Step::Named {
            opens.set(opens.get() + 1);
        }
    };
    let read = opened(&path, &mut probe, &mut count);
    assert_eq!(read, Opened::Text("one\n".to_owned()));
    assert_eq!(
        broken,
        [(1, true), (2, true), (3, true)],
        "each ask follows an open of its own under the breaking lease"
    );
    assert_eq!(opens.get(), 4, "the fourth open reads the file");
}

#[test]
fn a_probe_that_says_stop_under_a_write_lease_ends_the_wait() {
    use super::anchor::{Opened, opened};
    let Some((_scratch, path, lease)) = leased("links-lease-stop") else {
        return;
    };
    let read = opened(&path, &mut || true, &mut |_, _| {});
    assert!(lease.breaking(), "the open breaks the lease");
    assert_eq!(read, Opened::Stopped);
}

/// A registry whose one row cites the text file `docs/cited.txt`, which the check reads itself.
const CITING: &str = r#"{"models": [{"path": "tla/Lifecycle.tla", "kinds": ["action"]}], "rows": [{"model": "tla/Lifecycle.tla", "kind": "action", "name": "A", "note": "n", "anchors": [{"path": "docs/cited.txt", "quote": "one"}]}]}"#;

/// After `LOADED`, the replies give the definitions of a model `Next == A`, the identifiers of its one
/// disjunct and of its body, and its cases.
const CITED: [&str; 4] = [
    LOADED,
    "{\"n\": 1, \"ok\": {\"names\": [\"A\", \"Next\"], \"next\": \" A\"}}\n",
    "{\"n\": 2, \"ok\": [[\"A\"], [\"A\"]]}\n",
    "{\"n\": 3, \"ok\": [[\"A\"]]}\n",
];

/// The probe answers with the lease's state, so it says stop at the one ask that `check` makes while
/// the cited file's lease is breaking. In the control the probe gives the lease up at that ask and
/// returns `false`; `check` returns `Outcome::Refused(Vec::new())`.
///
/// Where the file system makes an unnamed file, the probe asserts a zero link count at each of the
/// first four readings and links the cited file into the tree after the fourth, at the last ask
/// before `check` opens the file. Those readings therefore hold whatever another process opens by
/// a name of the tree. From the link on, whichever conflicting open comes first begins the lease
/// break, and the check's open fails with `EWOULDBLOCK` in either order. With `ahead`, the probe
/// attempts a conflicting open before `check` through a second open file description, and the
/// readings and both outcomes are the same.
///
/// The last reading is `true` from the first conflicting open, whichever process makes it. A run
/// shows that the last ask follows the check's own failed open only where that open is the first:
/// in the arms without `ahead`, with no open of the linked file by another process.
///
/// Where the file system makes no unnamed file, the cited file has its name from the start, and an
/// open by another process before the fourth reading fails the case.
#[test]
fn a_probe_that_says_stop_under_a_write_lease_stops_the_check() {
    const READINGS: [bool; 5] = [false, false, false, false, true];
    for (stopping, ahead) in [(true, false), (false, false), (true, true), (false, true)] {
        let stand = Stand::new("links-lease-check", ANSWERS, &CITED);
        let root = fs::canonicalize(stand.scratch.0.join("root")).expect("the root resolves");
        for dir in ["verification/models", "tla", "docs"] {
            fs::create_dir_all(root.join(dir)).expect("a directory of the tree is made");
        }
        fs::write(root.join("verification/models/links.json"), CITING).expect("written");
        fs::write(root.join("tla/Lifecycle.tla"), "Next == A\n").expect("written");
        let cited = root.join("docs/cited.txt");
        let docs = fs::File::open(root.join("docs")).expect("the cited file's directory opens");
        let unnamed = Lease::unnamed(&root.join("docs"), "one\n");
        let links_late = unnamed.is_some();
        let Some(lease) = unnamed.or_else(|| Lease::take(&cited, "one\n")) else {
            eprintln!("the filesystem refuses a write lease, so the property is not exercised");
            return;
        };
        if !links_late {
            eprintln!(
                "the filesystem makes no unnamed file, so the cited file has its name from the start"
            );
        }
        let mut asked = Vec::new();
        let mut stop = || {
            let breaking = lease.breaking();
            asked.push(breaking);
            if links_late && asked.len() < READINGS.len() {
                assert_eq!(
                    lease.names(),
                    0,
                    "ask {}: the cited file has no name",
                    asked.len()
                );
            }
            if asked.len() == READINGS.len() - 1 {
                if links_late {
                    lease.name(&docs, "cited.txt");
                }
                if ahead {
                    let first = fs::OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open(&cited);
                    assert_eq!(
                        first.map(drop).map_err(|error| error.raw_os_error()),
                        Err(Some(libc::EWOULDBLOCK)),
                        "an open ahead of the check's own finds the lease"
                    );
                }
            }
            if breaking && !stopping {
                lease.give_up();
            }
            breaking && stopping
        };
        let outcome = super::check(&root, &stand.env, null(), &mut stop);
        let expected = if stopping {
            super::Outcome::Stopped
        } else {
            super::Outcome::Refused(Vec::new())
        };
        assert_eq!(
            outcome, expected,
            "{stopping} {ahead}: the probe read {asked:?}"
        );
        assert_eq!(
            asked, READINGS,
            "{stopping} {ahead}: the start, three requests, and one ask under the breaking lease"
        );
    }
}

/// A writerless FIFO takes the name at the probe's first call, while the lease is held. The name
/// test ahead of the next open finds the FIFO, and `opened` returns `Opened::NoFile` before the
/// deadline.
#[test]
fn a_fifo_that_takes_the_name_of_a_leased_text_file_is_no_file() {
    use super::anchor::{Opened, opened};
    let Some((scratch, path, lease)) = leased("links-lease-fifo") else {
        return;
    };
    let fifo = scratch.0.join("fifo");
    mkfifo(&fifo);
    let mut broken = Vec::new();
    let mut probe = || {
        if broken.is_empty() {
            fs::rename(&fifo, &path).expect("the FIFO takes the name");
        }
        broken.push(lease.breaking());
        false
    };
    let (read, released) = deadline::within(&path, || opened(&path, &mut probe, &mut |_, _| {}));
    assert!(!released, "no open waits on the FIFO");
    assert_eq!(read, Opened::NoFile);
    assert_eq!(
        broken,
        [true],
        "the probe is asked once, under the broken lease"
    );
}

/// The caller must keep the thread identified by `id` alive while `waits_in` reads its
/// `/proc/self/task/{id}` records. `waits_in` holds where the thread sleeps and both reads of its
/// system call, one before the `stat` read and one after, each yield a syscall number in `calls`.
///
/// # Panics
///
/// `waits_in` panics at the first read of a record that fails.
fn waits_in(id: libc::pid_t, calls: &[libc::c_long]) -> bool {
    let [before, stat, after] = ["syscall", "stat", "syscall"].map(|record| {
        let path = format!("/proc/self/task/{id}/{record}");
        fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!(
                "the thread's wait is read from /proc/self/task/{id}/syscall and \
                 /proc/self/task/{id}/stat, and {path} cannot be read: {error}"
            )
        })
    });
    let waiting = |call: &str| {
        let number = call.split_whitespace().next().and_then(|n| n.parse().ok());
        number.is_some_and(|number| calls.contains(&number))
    };
    let asleep = stat
        .rsplit_once(") ")
        .is_some_and(|(_, state)| state.starts_with('S'));
    waiting(&before) && asleep && waiting(&after)
}

/// A thread waits in its blocking open of a FIFO for writing, and any open of that FIFO for
/// reading wakes it. With the FIFO at the cited name, `opened` returns `Opened::NoFile` and the
/// writer still waits. In the control the FIFO takes the name behind the name test, the reading
/// open of `opened` wakes the writer, and `opened` returns `Opened::NoFile` from the test of the
/// opened file. After `openat` returns, the writer waits on `stays` so the test can still read the
/// thread's records. The writer calls `openat` once, so observing `SYS_openat` both before and
/// after the `stat` read places the sampled state within that call.
#[test]
fn a_fifo_at_the_name_of_a_text_file_gets_no_reading_open() {
    use super::anchor::{Opened, Step, opened};
    use std::os::fd::FromRawFd;
    for at_the_name in [true, false] {
        let (scratch, path) = cited_text("links-fifo-unopened");
        let fifo = scratch.0.join("fifo");
        mkfifo(&fifo);
        let (named, name) = std::sync::mpsc::channel();
        let (read_out, stays) = std::sync::mpsc::channel::<()>();
        let to_open = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("no NUL");
        let writer = std::thread::spawn(move || {
            // SAFETY: `sigfillset` initializes the signal set before `pthread_sigmask` reads
            // it, and `to_open` is a NUL-terminated path that outlives `openat`.
            let opened = unsafe {
                let mut all: libc::sigset_t = std::mem::zeroed();
                libc::sigfillset(&mut all);
                libc::pthread_sigmask(libc::SIG_BLOCK, &all, std::ptr::null_mut());
                let _ = named.send(libc::gettid());
                let flags = libc::O_WRONLY | libc::O_CLOEXEC;
                libc::openat(libc::AT_FDCWD, to_open.as_ptr(), flags)
            };
            assert!(opened >= 0, "{}", std::io::Error::last_os_error());
            // SAFETY: `openat` gives the caller sole ownership of `opened`.
            drop(unsafe { OwnedFd::from_raw_fd(opened) });
            let _ = stays.recv();
        });
        let id = name.recv().expect("the writer names its thread");
        let begun = Instant::now();
        while !waits_in(id, &[libc::SYS_openat]) {
            let waited = begun.elapsed() < std::time::Duration::from_secs(60);
            assert!(waited, "{at_the_name}: the writer reaches its open");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let mut taken = false;
        let mut swap = |step: Step, _: Option<&fs::File>| {
            if step == Step::Named {
                fs::rename(&fifo, &path).expect("the FIFO takes the name");
                taken = true;
            }
        };
        if at_the_name {
            swap(Step::Named, None);
        }
        let read = opened(&path, &mut || false, &mut swap);
        let waiting = waits_in(id, &[libc::SYS_openat]);
        let reader = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(if taken { &path } else { &fifo })
            .expect("the FIFO opens for reading");
        drop(read_out);
        writer.join().expect("the writer's open returns");
        drop(reader);
        assert_eq!(read, Opened::NoFile, "{at_the_name}");
        assert_eq!(waiting, at_the_name, "{at_the_name}: the writer waits");
        assert!(taken, "{at_the_name}: the FIFO took the name");
    }
}

/// `opened` clears `O_NONBLOCK` ahead of the read. In the control, a descriptor that the case
/// opens with `OPEN_FLAGS` holds the flag.
#[test]
fn the_read_of_a_text_file_is_a_blocking_one() {
    use super::anchor::{OPEN_FLAGS, Opened, Step, opened};
    let (_scratch, path) = cited_text("links-blocking-read");
    let nonblocking = |file: &fs::File| {
        // SAFETY: `file` keeps the descriptor open, and `F_GETFL` touches no memory of the caller.
        let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
        assert!(flags >= 0, "{}", std::io::Error::last_os_error());
        flags & libc::O_NONBLOCK != 0
    };
    let mut at_the_read = None;
    let mut see = |step: Step, file: Option<&fs::File>| {
        if step == Step::Tested {
            at_the_read = file.map(nonblocking);
        }
    };
    let read = opened(&path, &mut || false, &mut see);
    assert_eq!(read, Opened::Text("one\n".to_owned()));
    assert_eq!(at_the_read, Some(false), "the flag is clear at the read");
    let control = fs::OpenOptions::new()
        .read(true)
        .custom_flags(OPEN_FLAGS)
        .open(&path)
        .expect("the cited file opens");
    assert!(nonblocking(&control), "the open sets the flag");
}

/// The judge of the cases under the host's interpreter: its first statement marks its start beside its
/// file, it requires the runner to have finished loading, marks its own load, reads a cited file with a
/// strict UTF-8 reader and returns that text unchanged from both `code_text` and `masked_literals`.
const HOST_JUDGE: &str = "open(__file__ + '.started', 'w').close()\n\
     import sys\n\
     if not getattr(sys.modules['model_links_runner'], 'LOADED', False):\n\
     \x20   raise RuntimeError('the runner is not loaded')\n\
     open(__file__ + '.ran', 'w').close()\n\
     def source_text(path):\n\
     \x20   with open(path, encoding='utf-8') as file:\n\
     \x20       return file.read()\n\
     def code_text(text, cited):\n\
     \x20   return text\n\
     def masked_literals(code):\n\
     \x20   return code\n";

/// `definitions` raises `RuntimeError` for `raise`; otherwise it returns entries for `Next` and `A`, with
/// the body of `Next` naming `A`. `IDENTIFIER` matches a name that starts with a capital letter.
/// `exit_status` returns 0 for the label `scratch` and 12 for every other label. `cases` yields three
/// cases: `M.tla` under `scratch` covering `A` and `B`, `M.tla` under `completes`, and `Other.tla`
/// under `scratch`. The runner sets `LOADED` as its last statement.
const HOST_RUNNER: &str = "import re\n\
     IDENTIFIER = re.compile(r'[A-Z][A-Za-z0-9_]*')\n\
     def definitions(text):\n\
     \x20   if text == 'raise':\n\
     \x20       raise RuntimeError('the request as it stands')\n\
     \x20   return {'Next': (0, 0, 'A'), 'A': (0, 0, '')}\n\
     class Case:\n\
     \x20   def __init__(self, target, expected, coverage):\n\
     \x20       self.target, self.expected, self.coverage = target, expected, coverage\n\
     def cases():\n\
     \x20   yield Case('M.tla', 'scratch', ('A', 'B'))\n\
     \x20   yield Case('M.tla', 'completes', ('C',))\n\
     \x20   yield Case('Other.tla', 'scratch', ('D',))\n\
     def exit_status(expected):\n\
     \x20   return 0 if expected == 'scratch' else 12\n\
     LOADED = True\n";

/// A root whose question runs under the host's `python3`: `bin`, the whole `PATH`, holds a `python3`
/// that changes into `here` and becomes `/usr/bin/python3`, and `root` holds the runner and the judge the
/// case writes. `Host::new` panics unless `/usr/bin/python3` is a file.
struct Host {
    scratch: Scratch,
    env: Environ,
}

impl Host {
    fn new(label: &str, runner: &str) -> Self {
        assert!(
            std::path::Path::new("/usr/bin/python3").is_file(),
            "the case runs the question under /usr/bin/python3, which this host lacks"
        );
        let scratch = Scratch::new(label);
        for dir in ["bin", "here", "root", "root/tla", "root/scripts"] {
            fs::create_dir(scratch.0.join(dir)).expect("a directory of the case is made");
        }
        let here = scratch.0.join("here");
        let here = here.to_str().expect("the scratch path is text");
        assert!(!here.contains('\''), "{here} is quoted whole");
        crate::fixtures::tests::script(
            &scratch.0.join("bin/python3"),
            &format!("#!/bin/sh\ncd '{here}' && exec /usr/bin/python3 -S \"$@\"\n"),
        );
        fs::write(scratch.0.join("root/tla/check.py"), runner).expect("the runner is written");
        fs::write(scratch.0.join("root/scripts/judge-verus.py"), HOST_JUDGE)
            .expect("the judge is written");
        let env = vec![("PATH".into(), single_path(&scratch.0.join("bin")))];
        Self { scratch, env }
    }

    fn root(&self) -> std::path::PathBuf {
        self.scratch.0.join("root")
    }

    fn start(&self) -> Result<Started, Failure> {
        start(&self.root(), &self.env, null())
    }
}

/// Under `/usr/bin/python3`, one session loads the judge behind the whole runner, answers a request
/// whose runner call raises as a failed step and goes on, reads a file whose name holds a byte outside
/// UTF-8, and returns a read failure for invalid UTF-8 in a file's contents.
#[test]
fn the_host_s_python_runs_the_question_through_one_session() {
    let host = Host::new("links-host-session", HOST_RUNNER);
    let Ok(Started::Loaded(mut links)) = host.start() else {
        panic!("the question loads the runner and then the judge");
    };
    assert_eq!(
        links.definitions(&text("raise")),
        Ok(Err(raised("RuntimeError", "the request as it stands")))
    );
    assert_eq!(
        links.definitions(&text("Next == A")),
        Ok(Ok(Definitions {
            names: texts(&["Next", "A"]),
            next: Some(text("A")),
        }))
    );
    assert_eq!(
        links.identifiers(&texts(&["A \\/ B_2 \\/ c", "9 + (c)"])),
        Ok(Ok(vec![texts(&["A", "B_2"]), Vec::new()]))
    );
    assert_eq!(
        links.cases(&text("M.tla")),
        Ok(Ok(vec![Some(texts(&["A", "B"])), None, None]))
    );
    let named = host.root().join(OsStr::from_bytes(b"a\xff.rs"));
    fs::write(&named, "fn a() {}\n").expect("the file is written");
    assert_eq!(
        links.file(&text("a.rs"), &named),
        Ok(Ok(Source {
            code: text("fn a() {}\n"),
            masked: text("fn a() {}\n"),
        }))
    );
    let undecoded = host.root().join("b.rs");
    fs::write(&undecoded, b"fn b() { \xff }\n").expect("the file is written");
    let read = links.file(&text("b.rs"), &undecoded);
    assert!(
        matches!(read, Ok(Err((Half::Read, Failed::Exception { .. })))),
        "{read:?}"
    );
    assert_eq!(links.close(), Ok(()));
}

/// `definitions` returns the entries `A`, `Next` and `B` in a `dict` subclass whose `__iter__`
/// raises `StopIteration` for `stops`, gives two names of one hash whose comparison raises
/// `LookupError` for `same`, and otherwise gives the keys last to first and raises on a second call.
/// For `rehash` it returns an exact `dict` with a key whose second hash raises.
/// `IDENTIFIER.findall` returns a `list` subclass whose `__iter__` raises `StopIteration` for
/// `stops`, and gives an unhashable name and then raises `ValueError` for `late`; an exact `list` of
/// the two names of one hash for `same`; and otherwise `B`, `A`, `B` in a `list` subclass whose
/// `__iter__` raises on a second call. The runner sets `LOADED` as its last statement.
const ITERATING_RUNNER: &str = "class Stops(dict):\n\
     \x20   def __iter__(self):\n\
     \x20       raise StopIteration\n\
     class Backward(dict):\n\
     \x20   def __iter__(self):\n\
     \x20       assert not hasattr(self, 'read'), 'a second iteration'\n\
     \x20       self.read = True\n\
     \x20       return reversed(list(self.keys()))\n\
     class Once(list):\n\
     \x20   def __iter__(self):\n\
     \x20       assert not hasattr(self, 'read'), 'a second iteration'\n\
     \x20       self.read = True\n\
     \x20       return list.__iter__(self)\n\
     class Found(list):\n\
     \x20   def __iter__(self):\n\
     \x20       raise StopIteration\n\
     class Late(list):\n\
     \x20   def __iter__(self):\n\
     \x20       yield []\n\
     \x20       raise ValueError('behind the name')\n\
     class Same(str):\n\
     \x20   def __hash__(self):\n\
     \x20       return 7\n\
     \x20   def __eq__(self, other):\n\
     \x20       raise LookupError('two names compared')\n\
     class Colliding(dict):\n\
     \x20   def __iter__(self):\n\
     \x20       return iter([Same('a'), Same('b')])\n\
     class Twice:\n\
     \x20   def __hash__(self):\n\
     \x20       assert not hasattr(self, 'hashed'), 'a second hash'\n\
     \x20       self.hashed = True\n\
     \x20       return 7\n\
     class Pattern:\n\
     \x20   def findall(self, text):\n\
     \x20       if text == 'same':\n\
     \x20           return [Same('a'), Same('b')]\n\
     \x20       return {'stops': Found, 'late': Late}.get(text, Once)(['B', 'A', 'B'])\n\
     IDENTIFIER = Pattern()\n\
     def definitions(text):\n\
     \x20   if text == 'rehash':\n\
     \x20       return {'Next': (0, 0, 'A'), Twice(): (0, 0, '')}\n\
     \x20   entries = {'A': (0, 0, ''), 'Next': (0, 0, 'A'), 'B': (0, 0, '')}\n\
     \x20   return {'stops': Stops, 'same': Colliding}.get(text, Backward)(entries)\n\
     LOADED = True\n";

/// Under `/usr/bin/python3`, the question reads a result other than an exact `dict` in one
/// iteration and adds each name to a set as the iterator yields it. The question reports
/// `StopIteration` when `__iter__` on a `definitions` or `findall` result raises it, and
/// `LookupError` when the set compares colliding names and their `__eq__` raises it. The answer
/// preserves iteration order, including duplicate names. If a `findall` iterator yields an
/// unhashable name and then raises, the question reports the `TypeError` because it hashes the name
/// before advancing the iterator. The question uses an exact `dict`'s stored hashes, so it reports
/// the `Twice` key as `Failed::Type { class: text("Twice") }`.
#[test]
fn the_host_s_python_answers_an_error_of_a_result_s_iteration_under_its_own_class() {
    let host = Host::new("links-host-iterating", ITERATING_RUNNER);
    let Ok(Started::Loaded(mut links)) = host.start() else {
        panic!("the question loads the runner and then the judge");
    };
    let reading = |class: &str, error: &str| Failed::Reading {
        class: text(class),
        text: text(error),
    };
    assert_eq!(
        links.definitions(&text("stops")),
        Ok(Err(reading("StopIteration", "")))
    );
    assert_eq!(
        links.definitions(&text("same")),
        Ok(Err(reading("LookupError", "two names compared")))
    );
    assert_eq!(
        links.definitions(&text("rehash")),
        Ok(Err(Failed::Type {
            class: text("Twice")
        }))
    );
    assert_eq!(
        links.definitions(&text("backward")),
        Ok(Ok(Definitions {
            names: texts(&["B", "Next", "A"]),
            next: Some(text("A")),
        }))
    );
    assert_eq!(
        links.identifiers(&texts(&["once"])),
        Ok(Ok(vec![texts(&["B", "A", "B"])]))
    );
    assert_eq!(
        links.identifiers(&texts(&["stops"])),
        Ok(Err(raised("StopIteration", "")))
    );
    assert_eq!(
        links.identifiers(&texts(&["same"])),
        Ok(Err(raised("LookupError", "two names compared")))
    );
    let hashed = links.identifiers(&texts(&["late"]));
    assert!(
        matches!(&hashed, Ok(Err(Failed::Exception { class, .. })) if *class == text("TypeError")),
        "{hashed:?}"
    );
    assert_eq!(links.close(), Ok(()));
}

/// Under `/usr/bin/python3`, a start whose runner raises at its load answers with the runner's file and
/// message. The judge runs only after the runner loads successfully.
///
/// The interpreter exits behind the failed load's answer, and the two starts run under [`alone`].
#[test]
fn the_host_s_python_runs_no_judge_behind_a_runner_that_raises_at_its_load() {
    if started_again(ALONE).is_none() {
        return alone(HOST_LOAD);
    }
    let host = Host::new("links-host-loaded", HOST_RUNNER);
    let Ok(Started::Loaded(links)) = claimed(&host).start() else {
        panic!("the question loads the runner and then the judge");
    };
    assert_eq!(links.close(), Ok(()));
    for marker in ["started", "ran"] {
        let marker = host.root().join(format!("scripts/judge-verus.py.{marker}"));
        assert!(marker.exists(), "{}", marker.display());
    }
    let host = Host::new(
        "links-host-refused",
        "raise RuntimeError('the runner as it stands')\n",
    );
    match claimed(&host).start() {
        Ok(Started::Refused { file, error }) => {
            assert_eq!(
                (file, error),
                ("tla/check.py", text("the runner as it stands"))
            );
        }
        other => panic!("the start answers with the runner's load: {other:?}"),
    }
    assert!(!host.root().join("scripts/judge-verus.py.started").exists());
}
