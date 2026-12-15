//! A holders' FIFO reads its end of file once every writer has closed its descriptor: the stand-in
//! opens the FIFO for writing as descriptor 3 and writes one byte, each process it starts inherits
//! that descriptor, and the case opens the read end without blocking ahead of the stand-in's start,
//! so the end of file that follows the byte comes from the last holder's close or end.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::bounded_start::{Bounds, Ended, start};
use kestrike_tools::json::Integer;
use kestrike_tools::process::Interrupt;
use kestrike_tools::temp_dir::make_temp_dir;

use crate::pre_push_checks::push::{BINARY, Tool, finished};
use crate::restart::{Start, started_again};

/// The longest wait of a case for a process it watches.
pub(super) const PATIENCE: Duration = Duration::from_secs(60);

/// `Scratch` removes its directory on drop.
pub(super) struct Scratch(PathBuf);

impl Scratch {
    /// `new` makes a directory of mode 0700 under the scratch root and keeps the path that the
    /// kernel gives for an open descriptor of it, so a link in the root's path stands resolved.
    pub(super) fn new() -> Self {
        let made = make_temp_dir("bounded-start-", crate::scratch_support::scratch_root())
            .expect("the scratch directory is made");
        let opened = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&made)
            .expect("the scratch directory opens");
        let place = fs::read_link(format!("/proc/self/fd/{}", opened.as_raw_fd()))
            .expect("the kernel names the scratch directory");
        Self(place)
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }

    pub(super) fn stand_in(&self, name: &str, body: &str) -> PathBuf {
        let path = self.0.join(name);
        crate::restart::executable(&path, &format!("#!/bin/sh\n{body}"));
        path
    }

    /// `holders` makes the FIFO `name` with mode 0600 and opens its read end.
    pub(super) fn holders(&self, name: &str) -> (Holders, PathBuf) {
        let path = self.fifo(name);
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .expect("the FIFO's read end opens");
        (Holders { file, seen: 0 }, path)
    }

    pub(super) fn fifo(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        let made = Command::new("/usr/bin/mkfifo")
            .args(["-m", "600"])
            .arg(&path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("mkfifo starts");
        assert!(made.success(), "the FIFO {} is made", path.display());
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `Holders` owns the FIFO's read end and counts the bytes it has read.
pub(super) struct Holders {
    file: File,
    seen: usize,
}

impl Holders {
    /// `read` takes what the FIFO holds and returns `true` at its end of file behind a byte.
    fn read(&mut self) -> bool {
        let mut bytes = [0; 64];
        for _ in 0..64 {
            match self.file.read(&mut bytes) {
                Ok(0) => return self.seen > 0,
                Ok(count) => self.seen += count,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return false,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => panic!("the holders' FIFO is read: {error}"),
            }
        }
        false
    }

    /// `started` waits up to [`PATIENCE`] for a holder's byte.
    pub(super) fn started(&mut self) -> bool {
        let begun = Instant::now();
        while begun.elapsed() < PATIENCE {
            let ended = self.read();
            if self.seen > 0 || ended {
                return true;
            }
            thread::sleep(Duration::from_millis(2));
        }
        false
    }

    /// `ended` waits up to [`PATIENCE`] for the end of file behind a holder's byte.
    pub(super) fn ended(&mut self) -> bool {
        let begun = Instant::now();
        while begun.elapsed() < PATIENCE {
            if self.read() {
                return true;
            }
            thread::sleep(Duration::from_millis(2));
        }
        false
    }

    /// `held` returns `true` when `seen` is positive and the FIFO's read stops with `WouldBlock`.
    pub(super) fn held(&mut self) -> bool {
        !self.read() && self.seen > 0
    }

    /// `reached` waits up to [`PATIENCE`] for `count` bytes of the holders.
    pub(super) fn reached(&mut self, count: usize) -> bool {
        let begun = Instant::now();
        while begun.elapsed() < PATIENCE {
            let ended = self.read();
            if self.seen >= count || ended {
                return self.seen >= count;
            }
            thread::sleep(Duration::from_millis(2));
        }
        false
    }
}

pub(super) fn bounds(seconds: u64, bytes: u64) -> Bounds {
    Bounds::new(&Integer::from(seconds), &Integer::from(bytes)).expect("the bounds hold")
}

/// The variable that names the directory of a started role, which holds its request and its end.
const PLACE: &str = "BOUNDED_START_PLACE";

const PLANTED: &str = "trap '' ALRM; exec 9</dev/null; exec \"$0\" \"$@\"";

pub(super) const SCRATCH: &str = "BOUNDED_START_SCRATCH";

const ROLE: &str = "bounded_start::support::a_started_role_supervises_the_start_its_request_names";

pub(super) const SIGNALLED: &str = "signalled";

pub(super) const PIDFD_REFUSED: &str = "pidfd-refused";

pub(super) const WAIT_REFUSED: &str = "pidfd-wait-refused";

pub(super) const WAIT_CHILDLESS: &str = "pidfd-wait-childless";

pub(super) const WAIT_INTERRUPTED: &str = "pidfd-wait-interrupted";

pub(super) const WAIT_RUNNING: &str = "pidfd-wait-running";

pub(super) const WAITPID_REFUSED: &str = "waitpid-refused";

pub(super) const THREADS_REFUSED: &str = "threads-refused";

pub(super) const WAIT_BY_ID_REFUSED: &str = "wait-by-id-refused";

/// `Some((mask, value))` matches a call when the low 32 bits of its first argument, ANDed with
/// `mask`, equal `value`.
type First = Option<(u32, u32)>;

/// `waitid` on a process descriptor.
const PIDFD: First = Some((u32::MAX, libc::P_PIDFD));

const BY_ID: First = Some((u32::MAX, libc::P_PID));

/// `clone` of a thread.
const THREAD: First = Some((
    libc::CLONE_THREAD.cast_unsigned(),
    libc::CLONE_THREAD.cast_unsigned(),
));

/// Each entry specifies a setting, a system call, an optional first-argument match, and an
/// `errno`. `None` matches every invocation of the specified system call. An `errno` of 0 returns
/// success and skips the call. `waitpid` is the call `wait4`, and the C library starts a thread
/// through `clone3` or `clone`.
const FILTERS: [(&str, libc::c_long, First, libc::c_int); 9] = [
    (PIDFD_REFUSED, libc::SYS_pidfd_open, None, libc::EPERM),
    (WAIT_REFUSED, libc::SYS_waitid, PIDFD, libc::EPERM),
    (WAIT_CHILDLESS, libc::SYS_waitid, PIDFD, libc::ECHILD),
    (WAIT_INTERRUPTED, libc::SYS_waitid, PIDFD, libc::EINTR),
    (WAIT_RUNNING, libc::SYS_waitid, PIDFD, 0),
    (WAITPID_REFUSED, libc::SYS_wait4, None, libc::EPERM),
    (THREADS_REFUSED, libc::SYS_clone3, None, libc::EAGAIN),
    (THREADS_REFUSED, libc::SYS_clone, THREAD, libc::EAGAIN),
    (WAIT_BY_ID_REFUSED, libc::SYS_waitid, BY_ID, libc::EPERM),
];

pub(super) const DESCRIPTORS_SPENT: &str = "descriptors-spent";

/// `spent` lowers the soft limit of open descriptors to at most 64 and opens the null device until
/// an open fails with `EMFILE`, so the next open of a descriptor by this process fails with
/// `EMFILE` while the returned files stay open.
fn spent() -> Vec<File> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid `rlimit`, which `getrlimit` writes during the call alone.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) };
    assert_eq!(read, 0, "{}", io::Error::last_os_error());
    limit.rlim_cur = limit.rlim_cur.min(64);
    // SAFETY: `limit` is a valid `rlimit`, which `setrlimit` reads during the call alone.
    let set = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) };
    assert_eq!(set, 0, "{}", io::Error::last_os_error());
    let mut held = Vec::new();
    loop {
        match File::open("/dev/null") {
            Ok(file) => held.push(file),
            Err(error) if error.raw_os_error() == Some(libc::EMFILE) => return held,
            Err(error) => panic!("the null device opens: {error}"),
        }
    }
}

/// The supervisor runs [`start`] in a separate test process, so only the supervisor's descendants
/// inherit the start's pipes.
pub(super) struct Isolated {
    child: Child,
    start: Start,
}

impl Isolated {
    /// `new` starts the role on `program` with `args` under `seconds` and `bytes`, with `input` as
    /// the role's standard input, which [`start`] watches as the requester's descriptor.
    pub(super) fn new(
        program: &Path,
        args: &[&str],
        seconds: u64,
        bytes: u64,
        input: Stdio,
    ) -> Self {
        Self::with(program, args, seconds, bytes, input, &[])
    }

    /// `with` is [`Isolated::new`] with `settings` for the role: [`SIGNALLED`] records SIGTERM in
    /// the role's interrupt record ahead of the start, and each name of [`FILTERS`] installs that
    /// row's seccomp filter in the role's thread and its children.
    pub(super) fn with(
        program: &Path,
        args: &[&str],
        seconds: u64,
        bytes: u64,
        input: Stdio,
        settings: &[&str],
    ) -> Self {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", PLANTED])
            .arg(std::env::current_exe().expect("the test executable"))
            .args(["--exact", ROLE, "--test-threads", "1"])
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let start = Start::of(&mut command, PLACE);
        let program = program
            .to_str()
            .filter(|program| !program.contains('\n'))
            .expect("the program's path is UTF-8 with no line feed");
        let settings = settings.join(" ");
        let mut request = format!("{seconds}\n{bytes}\n{settings}\n{program}\n");
        for arg in args {
            assert!(
                !arg.contains('\n'),
                "the argument {arg:?} holds no line feed"
            );
            request.push_str(arg);
            request.push('\n');
        }
        written(&start.place().join("request"), request.as_bytes());
        let child = command.spawn().expect("the role starts");
        Self { child, start }
    }

    pub(super) fn input(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }

    /// `ended` waits for the role through [`finished`] and reads the end it wrote.
    pub(super) fn ended(self) -> Ended {
        self.timed().0
    }

    pub(super) fn timed(self) -> (Ended, Duration) {
        let ran = finished(Tool::from(self.child));
        let shown = format!("{ran:?}");
        assert_eq!(ran.code, Some(0), "the role ran: {shown}");
        let place = self.start.place();
        let read = |name: &str| {
            fs::read(place.join(name)).unwrap_or_else(|error| panic!("{name}: {error}: {shown}"))
        };
        let text = |name: &str| String::from_utf8(read(name)).expect("the role writes UTF-8");
        let elapsed = Duration::from_millis(text("elapsed").parse().expect("milliseconds"));
        let kind = text("kind");
        let ended = match kind.split_once(' ') {
            Some(("clean", code)) => Ended::Clean {
                code: code.parse().expect("an exit code"),
                stdout: read("stdout"),
                stderr: read("stderr"),
            },
            _ if kind == "refused" => Ended::Refused(text("reason")),
            _ if kind == "stopped" => Ended::Stopped(text("reason")),
            _ => panic!("the role wrote the end {kind:?}"),
        };
        (ended, elapsed)
    }
}

fn written(path: &Path, bytes: &[u8]) {
    File::create_new(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `assert_childless` asks the kernel for any child of the role, running or ended, without reaping
/// one, and requires the answer `ECHILD`.
fn assert_childless() {
    // SAFETY: zero bytes are a valid `siginfo_t`, which `waitid` writes only during the call.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `info` outlives the call, and `P_ALL` reads no id.
    let asked = unsafe { libc::waitid(libc::P_ALL, 0, &mut info, flags) };
    let error = io::Error::last_os_error();
    assert!(
        asked == -1 && error.raw_os_error() == Some(libc::ECHILD),
        "the role holds no child: {asked} {error}"
    );
}

/// `threads` counts the threads of this process as `/proc/self/task` lists them. A joined thread
/// can stay listed until the kernel has released its task.
fn threads() -> usize {
    fs::read_dir("/proc/self/task")
        .expect("the role's threads list")
        .count()
}

/// `refused` installs a seccomp filter in the calling thread that fails the system call `call` with
/// a positive `errno` or returns success for zero. The filter skips the matched call and allows
/// all others. With `first` set to `Some((mask, value))`, the filter matches `call` only when the
/// low 32 bits of its first argument, ANDed with `mask`, equal `value`. The thread's children
/// inherit the filter.
fn refused(call: libc::c_long, first: First, errno: libc::c_int) {
    let statement = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a filter code fits u16"),
        jt,
        jf,
        k,
    };
    let call = u32::try_from(call).expect("a call number fits u32");
    let errno = u32::try_from(errno).expect("an errno fits u32");
    let load = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let mut filter = vec![
        statement(load, 0, 0, 0),
        statement(equal, 0, if first.is_some() { 4 } else { 1 }, call),
    ];
    if let Some((mask, value)) = first {
        let low = if cfg!(target_endian = "big") { 4 } else { 0 };
        let at = std::mem::offset_of!(libc::seccomp_data, args) + low;
        let at = u32::try_from(at).expect("an offset fits u32");
        filter.push(statement(load, 0, 0, at));
        filter.push(statement(
            libc::BPF_ALU | libc::BPF_AND | libc::BPF_K,
            0,
            0,
            mask,
        ));
        filter.push(statement(equal, 0, 1, value));
    }
    filter.push(statement(
        libc::BPF_RET | libc::BPF_K,
        0,
        0,
        libc::SECCOMP_RET_ERRNO | errno,
    ));
    filter.push(statement(
        libc::BPF_RET | libc::BPF_K,
        0,
        0,
        libc::SECCOMP_RET_ALLOW,
    ));
    let program = libc::sock_fprog {
        len: u16::try_from(filter.len()).expect("a filter's length fits u16"),
        filter: filter.as_mut_ptr(),
    };
    const ZERO: libc::c_ulong = 0;
    // SAFETY: `prctl` reads four `c_ulong` words, and reads them as integers alone for
    // `PR_SET_NO_NEW_PRIVS`.
    let private = unsafe {
        libc::prctl(
            libc::PR_SET_NO_NEW_PRIVS,
            1 as libc::c_ulong,
            ZERO,
            ZERO,
            ZERO,
        )
    };
    assert_eq!(private, 0, "{}", io::Error::last_os_error());
    let address = (&raw const program).expose_provenance() as libc::c_ulong;
    // SAFETY: `prctl` reads four `c_ulong` words. The second is the address of `program`, which
    // points at `filter`, initialized statements that outlive the call, which the kernel copies.
    let filtered = unsafe {
        libc::prctl(
            libc::PR_SET_SECCOMP,
            libc::c_ulong::from(libc::SECCOMP_MODE_FILTER),
            address,
            ZERO,
            ZERO,
        )
    };
    assert_eq!(filtered, 0, "{}", io::Error::last_os_error());
}

/// `started` runs [`start`] in a role on `program` with `args` under a requester pipe whose write
/// end this thread holds for the whole start.
pub(super) fn started(program: &Path, args: &[&str], seconds: u64, bytes: u64) -> Ended {
    let mut isolated = Isolated::new(program, args, seconds, bytes, Stdio::piped());
    let input = isolated.input();
    let ended = isolated.ended();
    drop(input);
    ended
}

/// In a process started by [`Isolated::new`], the role reads its request, runs [`start`] with
/// its own standard input as the requester's descriptor and writes the end; in every other process
/// it returns at once.
///
/// After the start returns, the role asserts that the kernel holds no child of it and that it has
/// as many threads as ahead of the start, which it reads again for up to [`PATIENCE`].
#[test]
fn a_started_role_supervises_the_start_its_request_names() {
    let Some(place) = started_again(PLACE) else {
        return;
    };
    let request = fs::read_to_string(place.join("request")).expect("the request reads");
    let mut lines = request.lines();
    let mut number = || {
        lines
            .next()
            .and_then(|line| line.parse().ok())
            .expect("a number")
    };
    let (seconds, bytes) = (number(), number());
    let settings = lines.next().expect("the settings");
    let settings: Vec<&str> = settings.split_whitespace().collect();
    let program = PathBuf::from(lines.next().expect("a program"));
    let args: Vec<OsString> = lines.map(OsString::from).collect();
    assert!(
        fs::metadata("/proc/self/fd/9").is_ok(),
        "the role holds the planted descriptor 9"
    );
    let interrupt = Interrupt::new();
    if settings.contains(&SIGNALLED) {
        interrupt.record(libc::SIGTERM);
    }
    for (name, call, first, errno) in FILTERS {
        if settings.contains(&name) {
            refused(call, first, errno);
        }
    }
    let stdin = io::stdin();
    let threads = threads();
    let spent = settings.contains(&DESCRIPTORS_SPENT).then(spent);
    let begun = Instant::now();
    let ended = start(
        &program,
        &args,
        bounds(seconds, bytes),
        stdin.as_fd(),
        &interrupt,
    );
    let elapsed = begun.elapsed().as_millis().to_string();
    drop(spent);
    assert_childless();
    let joined = Instant::now();
    while self::threads() != threads && joined.elapsed() < PATIENCE {
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(self::threads(), threads, "the start left a thread");
    let (kind, reason, stdout, stderr) = match ended {
        Ended::Clean {
            code,
            stdout,
            stderr,
        } => (format!("clean {code}"), String::new(), stdout, stderr),
        Ended::Refused(reason) => ("refused".to_owned(), reason, Vec::new(), Vec::new()),
        Ended::Stopped(reason) => ("stopped".to_owned(), reason, Vec::new(), Vec::new()),
    };
    written(&place.join("stdout"), &stdout);
    written(&place.join("stderr"), &stderr);
    written(&place.join("reason"), reason.as_bytes());
    written(&place.join("elapsed"), elapsed.as_bytes());
    written(&place.join("kind"), kind.as_bytes());
}

/// `tool` returns a `Command` that runs the built binary's tool `words[0]` with the words behind
/// it, through `wrapper` when nonempty, in `scratch`, with `scratch` first on `PATH` so the tool
/// `scan-research-artifacts` starts the stand-in `git` there, with `scratch` as the value of
/// [`SCRATCH`], and with both output streams piped.
pub(super) fn tool(scratch: &Scratch, wrapper: &[&str], words: &[&str]) -> Command {
    let mut path = scratch.path().as_os_str().to_owned();
    if let Some(host) = std::env::var_os("PATH") {
        path.push(":");
        path.push(host);
    }
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut command = match wrapper.split_first() {
        Some((program, words)) => {
            let mut command = Command::new(program);
            command.args(words).arg(BINARY);
            command
        }
        None => Command::new(BINARY),
    };
    command
        .arg(top)
        .args(words)
        .env("PATH", path)
        .env(SCRATCH, scratch.path())
        .current_dir(scratch.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

pub(super) fn supervisor(scratch: &Scratch, wrapper: &[&str], args: &[&str]) -> Command {
    tool(scratch, wrapper, &[&["bounded-start"], args].concat())
}
