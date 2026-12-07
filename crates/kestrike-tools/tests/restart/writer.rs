//! [`executable`] confines a stand-in's descriptor for writing to a writer child, so a child that
//! another test thread forks from the test process cannot inherit it.
//!
//! `execve` refuses a file that some process holds open for writing (`ETXTBSY`). A child forked by
//! another test thread inherits the test process's descriptors and keeps a close-on-exec descriptor
//! until its own `execve`. A file the test process opened for writing can therefore be busy at its
//! start after the test process has closed it.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::sigchld::waitable;

/// The longest run of the writer's child.
const LIMIT: Duration = Duration::from_secs(120);

/// `UNWRITTEN` is the writer child's exit status for a `printf` or redirection failure.
const UNWRITTEN: i32 = 3;

/// `executable` puts `text` at `path` with mode 0755: the file is written, closed and made
/// executable so that no descriptor open for writing on it stands in the test process when a child
/// is forked. The write descriptor created by this call belongs exclusively to the writer child.
/// The test process changes the mode by path, preserving the writer child's exclusive ownership
/// of the write descriptor. A child that another test thread forks between the writer's open and
/// its close inherits the test process's descriptors alone. A later start of the file is
/// therefore safe from an `ETXTBSY` caused by this call.
///
/// Passing `text` as one argument subjects it to the kernel's per-argument size limit, 128 KiB on
/// Linux with 4 KiB pages, and lets the writer finish independently of the test process's
/// descriptors. The writer inherits the test process's process group, so group signals reach the
/// writer. Its empty environment keeps the caller's shell options out of it.
///
/// # Panics
///
/// `executable` panics before it starts the child where [`waitable`] fails.
/// `executable` panics at child startup if `text` exceeds the argument size limit or contains a
/// NUL byte. The call also panics on an unsuccessful exit of the child and on a failed change of
/// mode. If `try_wait` reports the writer still running and elapsed time exceeds [`LIMIT`],
/// `finished` calls `kill` and then `wait` before panicking.
pub fn executable(path: &Path, text: &str) {
    let writer = started(path, text);
    finished(path, writer, LIMIT);
}

/// The caller assumes responsibility for reaping the returned child.
fn started(path: &Path, text: &str) -> Child {
    let shown = path.display();
    if let Err(reason) = waitable() {
        panic!("{shown} is not written: {reason}");
    }
    let script = format!("printf %s \"$2\" > \"$1\" || exit {UNWRITTEN}");
    Command::new("/bin/sh")
        .args(["-c", &script, "sh"])
        .arg(path)
        .arg(text)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|error| panic!("{shown} is not written: the writer starts: {error}"))
}

/// `finished` is the sole waiter for `writer`.
fn finished(path: &Path, mut writer: Child, limit: Duration) {
    let shown = path.display();
    let begun = Instant::now();
    let status = loop {
        if let Some(status) = writer.try_wait().expect("the writer is waited for") {
            break status;
        }
        if begun.elapsed() > limit {
            let killed = writer.kill();
            let reaped = writer.wait();
            panic!(
                "{shown} is not written: the writer ran past {limit:?}; kill {killed:?}, wait {reaped:?}"
            );
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    assert!(
        status.success(),
        "{shown} is not written: the write failed: {status}"
    );
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|error| panic!("{shown} is not made executable: {error}"));
}

#[cfg(target_os = "linux")]
mod cases {
    use std::fs::{self, File};
    use std::io::{self, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::path::Path;
    use std::process::{Command, ExitStatus, Stdio};
    use std::time::{Duration, Instant};

    use super::super::{Start, bounded, started_again};
    use super::{LIMIT, executable, finished, started, waitable};

    /// The cases identify a run of the stand-in by its exit code 7.
    const TEXT: &str = "#!/bin/sh\nexit 7\n";

    /// The longest run of a case's restarted test executable.
    const RESTART: Duration = Duration::from_secs(300);

    /// `Holder` models another test thread's child between `fork` and `execve`. The child exits
    /// when the release pipe closes.
    struct Holder {
        id: libc::pid_t,
        release: Option<io::PipeWriter>,
    }

    impl Holder {
        fn forked() -> Self {
            let (wait, release) = io::pipe().expect("the pipe is made");
            let (wait_fd, release_fd) = (wait.as_raw_fd(), release.as_raw_fd());
            // SAFETY: after `fork`, the child makes async-signal-safe calls alone until its
            // `_exit`.
            let id = unsafe { libc::fork() };
            if id == 0 {
                // SAFETY: `close`, `read` and `_exit` are async-signal-safe. The descriptors are
                // the child's inherited copies and the byte is on its own stack. On this path
                // `last_os_error` reads `errno` and allocates nothing. `_exit` bypasses inherited
                // exit handlers.
                unsafe {
                    libc::close(release_fd);
                    let mut byte = 0u8;
                    while libc::read(wait_fd, (&raw mut byte).cast(), 1) < 0
                        && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR)
                    {
                    }
                    libc::_exit(0);
                }
            }
            assert!(
                id > 0,
                "the holder is forked: {}",
                io::Error::last_os_error()
            );
            Self {
                id,
                release: Some(release),
            }
        }

        /// `release` records whether `Holder` still owes a wait. Taking `release` makes
        /// subsequent `reap` calls return `None`.
        fn reap(&mut self) -> Option<libc::c_int> {
            drop(self.release.take()?);
            let mut status = 0;
            loop {
                // SAFETY: `waitpid` writes the status into a local of this frame; the holder is
                // this process's child and stands unreaped while `release` is held.
                let reaped = unsafe { libc::waitpid(self.id, &mut status, 0) };
                if reaped == self.id {
                    return Some(status);
                }
                if io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                    return None;
                }
            }
        }

        /// `released` verifies that the holder survived the start, then releases and reaps it.
        fn released(mut self) {
            let id = libc::id_t::try_from(self.id).expect("a process id is positive");
            // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a
            // pointer to a local. `WNOHANG` returns at once and `WNOWAIT` leaves the holder
            // waitable, so `si_pid` reads 0 for a running holder.
            let running = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
                libc::waitid(libc::P_PID, id, &mut info, options) == 0 && info.si_pid() == 0
            };
            let status = self.reap();
            assert!(running, "the holder stood across the start");
            assert_eq!(status, Some(0), "the released holder exits 0");
        }
    }

    impl Drop for Holder {
        fn drop(&mut self) {
            self.reap();
        }
    }

    fn start(file: &Path) -> io::Result<ExitStatus> {
        Command::new(file)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    }

    fn shown(started: io::Result<ExitStatus>) -> Result<Option<i32>, Option<i32>> {
        started
            .map(|status| status.code())
            .map_err(|error| error.raw_os_error())
    }

    fn refusal(ended: std::thread::Result<()>) -> String {
        let payload = ended.expect_err("the writer panics");
        let message = payload.downcast_ref::<String>();
        message
            .expect("the panic carries a formatted message")
            .clone()
    }

    fn absent(path: &Path) -> bool {
        fs::symlink_metadata(path)
            .map_err(|error| error.kind())
            .err()
            == Some(io::ErrorKind::NotFound)
    }

    fn written(path: &Path) {
        let found = fs::symlink_metadata(path).expect("the file stands");
        assert!(found.is_file(), "{}", path.display());
        assert_eq!(found.permissions().mode() & 0o7777, 0o755);
        assert_eq!(fs::read_to_string(path).expect("the file reads"), TEXT);
    }

    /// The start directory's name identifies `arm` to the restarted process.
    fn restarted(case: &str, variable: &str, arm: &str, options: &[&str]) {
        let mut command = Command::new("/usr/bin/env");
        command
            .args(options)
            .arg(std::env::current_exe().expect("the test executable"))
            .args(["--exact", case, "--nocapture", "--test-threads", "1"]);
        let start = Start::named(&mut command, variable, arm);
        let output = bounded(command, RESTART);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let shown = format!(
            "{arm}: {}\n{stdout}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{shown}");
        assert!(stdout.contains("1 passed"), "{shown}");
        assert!(start.taken(), "{shown}");
    }

    fn arm(place: &Path) -> &str {
        let name = place.file_name().and_then(std::ffi::OsStr::to_str);
        name.expect("the directory is named by the arm")
    }

    fn window(place: &Path) {
        let here = place.join("written-here");
        let mut file = File::create(&here).expect("the file opens");
        file.write_all(TEXT.as_bytes())
            .expect("the text is written");
        let holder = Holder::forked();
        drop(file);
        fs::set_permissions(&here, fs::Permissions::from_mode(0o755))
            .expect("the file is made executable");
        let busy = shown(start(&here));
        holder.released();
        assert_ne!(
            busy,
            Ok(Some(7)),
            "this kernel starts a file that is held open for writing, so the case cannot show \
             the window"
        );
        assert_eq!(busy, Err(Some(libc::ETXTBSY)));
        assert_eq!(
            shown(start(&here)),
            Ok(Some(7)),
            "the same file starts once the holder has ended"
        );

        let by_child = place.join("written-by-the-child");
        let writer = started(&by_child, TEXT);
        let holder = Holder::forked();
        finished(&by_child, writer, LIMIT);
        let free = shown(start(&by_child));
        holder.released();
        assert_eq!(free, Ok(Some(7)));
    }

    const WINDOW: &str = "restart::writer::cases::a_fork_during_the_write_busies_a_file_this_process_wrote_and_not_one_the_writer_wrote";
    const WINDOW_AT: &str = "KESTRIKE_TOOLS_WRITER_WINDOW";

    /// The forked child inherits the parent's writable descriptor, so `start` fails with `ETXTBSY`
    /// after the parent closes its copy and succeeds after the child exits. With the writer, only
    /// the writer child holds the file's writable descriptor: the case's one fork falls between
    /// [`started`] and [`finished`], and `start` succeeds while the forked child remains alive. A
    /// dedicated test process isolates descriptor inheritance from the other cases.
    #[test]
    fn a_fork_during_the_write_busies_a_file_this_process_wrote_and_not_one_the_writer_wrote() {
        match started_again(WINDOW_AT) {
            Some(place) => window(&place),
            None => restarted(WINDOW, WINDOW_AT, "window", &[]),
        }
    }

    /// A `waitid` for any child fails with `ECHILD` in a process that has no child, running or
    /// unreaped. `WNOWAIT` leaves a child it finds waitable.
    fn childless() -> bool {
        // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a pointer
        // to a local that lives across the call.
        let waited = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            libc::waitid(libc::P_ALL, 0, &mut info, options)
        };
        waited == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD)
    }

    fn reaped(place: &Path) {
        let file = place.join("stand-in");
        let ignored = crate::fis_support::window::ignores(libc::SIGCHLD);
        if arm(place) == "ignored" {
            assert!(ignored, "the window starts with SIGCHLD ignored");
            let message = refusal(std::panic::catch_unwind(|| executable(&file, TEXT)));
            let reason = "SIGCHLD is ignored, so the kernel reaps the child";
            assert_eq!(
                message,
                format!("{} is not written: {reason}", file.display())
            );
            assert!(childless(), "the refused writer started no child");
            assert!(absent(&file), "no child wrote");
            return;
        }
        assert!(!ignored, "the window starts with SIGCHLD at its default");
        assert_eq!(
            std::env::var("SHELLOPTS").as_deref(),
            Ok("noexec"),
            "the window carries a shell option under which a shell runs no command"
        );
        executable(&file, TEXT);
        written(&file);
        assert_eq!(shown(start(&file)), Ok(Some(7)));
        std::env::set_current_dir(place).expect("the working directory changes");
        executable(Path::new("--help"), TEXT);
        written(&place.join("--help"));
    }

    const REAPED: &str =
        "restart::writer::cases::a_stand_in_is_not_written_where_the_kernel_reaps_the_writer";
    const REAPED_AT: &str = "KESTRIKE_TOOLS_WRITER_REAPED";

    /// An ignored SIGCHLD makes the kernel reap the writer's child, so `executable` refuses ahead
    /// of spawning. The default SIGCHLD disposition provides the control.
    #[test]
    fn a_stand_in_is_not_written_where_the_kernel_reaps_the_writer() {
        match started_again(REAPED_AT) {
            Some(place) => reaped(&place),
            None => {
                restarted(REAPED, REAPED_AT, "ignored", &["--ignore-signal=CHLD"]);
                let options = ["--default-signal=CHLD", "SHELLOPTS=noexec"];
                restarted(REAPED, REAPED_AT, "default", &options);
            }
        }
    }

    fn refused(place: &Path) {
        let below = place.join("missing/stand-in");
        let message = refusal(std::panic::catch_unwind(|| executable(&below, TEXT)));
        assert_eq!(
            message,
            format!(
                "{} is not written: the write failed: exit status: 3",
                below.display()
            )
        );
        assert!(absent(&place.join("missing")), "the writer made no entry");
        let file = place.join("stand-in");
        let message = refusal(std::panic::catch_unwind(|| executable(&file, "a\0b")));
        let prefix = format!("{} is not written: the writer starts: ", file.display());
        assert!(message.starts_with(&prefix), "{message}");
        assert!(childless(), "the writer that could not start left no child");
        assert!(absent(&file), "no child wrote");
    }

    const REFUSED: &str =
        "restart::writer::cases::a_write_that_fails_and_a_writer_that_cannot_start_are_named";
    const REFUSED_AT: &str = "KESTRIKE_TOOLS_WRITER_REFUSED";

    /// A path below a missing directory fails the child's write; a text with a NUL byte fails the
    /// child's start.
    #[test]
    fn a_write_that_fails_and_a_writer_that_cannot_start_are_named() {
        match started_again(REFUSED_AT) {
            Some(place) => refused(&place),
            None => restarted(REFUSED, REFUSED_AT, "refused", &[]),
        }
    }

    fn fifo(place: &Path) -> std::path::PathBuf {
        let fifo = place.join("fifo");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes())
            .expect("a scratch path holds no NUL");
        // SAFETY: `mkfifo` reads the NUL-terminated path, which outlives the call.
        let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
        assert_eq!(made, 0, "{}", io::Error::last_os_error());
        fifo
    }

    /// `environment` reads `/proc/<id>/environ` once `/proc/<id>/stat` shows the process under the
    /// command name `sh`, in state `S`, with a nonzero end of its environment area (field 51).
    /// `execve` sets the command name once the process runs on its own memory, and the shell
    /// sleeps in state `S` in a call of its own, here its open of the FIFO. After any other
    /// reading, `environment` returns an error if elapsed time exceeds [`LIMIT`]; otherwise it
    /// sleeps for one millisecond before retrying.
    fn environment(id: u32) -> Result<Vec<u8>, String> {
        let begun = Instant::now();
        loop {
            let stat = fs::read(format!("/proc/{id}/stat")).map_err(|error| error.to_string())?;
            let stat = String::from_utf8_lossy(&stat);
            let (name, fields) = stat
                .split_once('(')
                .and_then(|(_, named)| named.rsplit_once(')'))
                .ok_or("the record holds no command name")?;
            let mut fields = fields.split_ascii_whitespace();
            let state = fields.next().ok_or("the record holds no state")?;
            let end: u64 = fields
                .nth(47)
                .and_then(|end| end.parse().ok())
                .ok_or("the record holds no end of the environment")?;
            if name == "sh" && state == "S" && end != 0 {
                break;
            }
            if begun.elapsed() > LIMIT {
                return Err(format!(
                    "the writer {id} stood as {name} in state {state} after {LIMIT:?}"
                ));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        fs::read(format!("/proc/{id}/environ")).map_err(|error| error.to_string())
    }

    fn limited(place: &Path) {
        super::super::own_proc();
        let fifo = fifo(place);
        let mode = |path: &Path| {
            let found = fs::symlink_metadata(path).expect("the FIFO stands");
            (found.file_type().is_fifo(), found.permissions().mode())
        };
        let before = mode(&fifo);
        let limit = Duration::from_millis(300);
        let writer = started(&fifo, TEXT);
        let environment = environment(writer.id());
        let begun = Instant::now();
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            finished(&fifo, writer, limit);
        }));
        let lasted = begun.elapsed();
        let inherited = fs::read("/proc/self/environ").expect("this process's environment reads");
        assert!(
            inherited
                .windows(LIMITED_AT.len())
                .any(|name| name == LIMITED_AT.as_bytes()),
            "this process started with a variable that a child inherits"
        );
        let environment = environment.expect("the held writer's environment reads");
        assert_eq!(
            environment.len(),
            0,
            "the writer started with an empty environment"
        );
        assert_eq!(
            refusal(ended),
            format!(
                "{} is not written: the writer ran past 300ms; kill Ok(()), wait \
                 Ok(ExitStatus(unix_wait_status(9)))",
                fifo.display()
            )
        );
        assert!(
            lasted >= limit && lasted < Duration::from_secs(60),
            "{lasted:?}"
        );
        assert!(childless(), "the killed writer is reaped");
        assert_eq!((mode(&fifo), before.0), (before, true));
    }

    const LIMITED: &str =
        "restart::writer::cases::a_writer_past_its_limit_is_killed_reaped_and_named";
    const LIMITED_AT: &str = "KESTRIKE_TOOLS_WRITER_LIMITED";

    /// A FIFO with no reader blocks the child's open of the file, so the child runs until the
    /// limit.
    #[test]
    fn a_writer_past_its_limit_is_killed_reaped_and_named() {
        match started_again(LIMITED_AT) {
            Some(place) => limited(&place),
            None => restarted(LIMITED, LIMITED_AT, "limited", &[]),
        }
    }

    fn held(place: &Path) {
        let fifo = fifo(place);
        let writer = started(&fifo, TEXT);
        File::create_new(place.join("started")).expect("the marker is made");
        finished(&fifo, writer, LIMIT);
    }

    fn runs(needle: &[u8]) -> bool {
        let entries = fs::read_dir("/proc").expect("procfs is mounted");
        entries.filter_map(Result::ok).any(|entry| {
            fs::read(entry.path().join("cmdline")).is_ok_and(|cmdline| {
                let mut windows = cmdline.windows(needle.len());
                windows.any(|window| window == needle)
            })
        })
    }

    const HELD: &str =
        "restart::writer::cases::a_writer_held_at_its_open_ends_with_its_caller_s_process_group";
    const HELD_AT: &str = "KESTRIKE_TOOLS_WRITER_HELD";

    /// The caller's process group includes its writer, which a FIFO blocks. The writer's command
    /// line holds the FIFO's path, which shows the writer running before the kill of that group
    /// and gone after it.
    #[test]
    fn a_writer_held_at_its_open_ends_with_its_caller_s_process_group() {
        if let Some(place) = started_again(HELD_AT) {
            return held(&place);
        }
        waitable().expect("the caller can be waited for");
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args(["--exact", HELD, "--nocapture", "--test-threads", "1"])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let start = Start::named(&mut command, HELD_AT, "held");
        let marker = start.place().join("started");
        let fifo = start.place().join("fifo");
        let needle = [b"\0", fifo.as_os_str().as_encoded_bytes(), b"\0"].concat();
        let mut caller = command.spawn().expect("the test executable starts");
        let begun = Instant::now();
        while !marker.exists() {
            let ended = caller.try_wait().expect("the caller is waited for");
            assert_eq!(ended, None, "the caller ended ahead of its writer's start");
            if begun.elapsed() > RESTART {
                let ended = (caller.kill(), caller.wait());
                panic!("the caller started no writer within {RESTART:?}: {ended:?}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let stood = runs(&needle);
        let group = -libc::pid_t::try_from(caller.id()).expect("a process id fits");
        // SAFETY: A negated leader PID directs `kill` to the process group. The group's leader
        // remains unreaped, since this thread is its one waiter and has reaped no child, so the
        // group is the caller's.
        let killed = unsafe { libc::kill(group, libc::SIGKILL) };
        let reaped = caller.wait().expect("the caller is reaped");
        assert!(
            stood,
            "the writer runs before the kill of its caller's group"
        );
        assert_eq!((killed, reaped.signal()), (0, Some(libc::SIGKILL)));
        let begun = Instant::now();
        while runs(&needle) {
            let waited = begun.elapsed();
            assert!(waited < Duration::from_secs(30), "the writer still runs");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
