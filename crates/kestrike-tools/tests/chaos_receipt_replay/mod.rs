//! `Tree` keeps the tree under replay and the scratch parent in separate directories of one top, so a
//! case reads what the replay left under the scratch parent before the fixture's drop removes both.
//!
//! A started tool is a [`Tool`], which kills and reaps it where its case drops it unfinished, and a
//! judge that a case names is a [`Judge`], which holds the judge's process by a pidfd and kills it at
//! its drop, so a failed assertion leaves neither running.

#![cfg(target_os = "linux")]

mod runs;
mod signals;
mod streams;

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use kestrike_tools::temp_dir::make_temp_dir;

pub use crate::pre_push_checks::push::{BINARY, Run, Tool, executable, finished, waited};

const PYTHON: &str = "#!/bin/sh\n\
if [ \"$1\" != -I ] || [ \"$2\" != -B ]; then exit 9; fi\n\
shift 2\n\
exec /bin/sh \"$@\"\n";

pub const COPY: &str = "here=$(/bin/pwd -P)\n\
[ \"${here%/*}\" = \"$UNDER\" ] || exit 9\n\
case \"${here##*/}\" in chaos-replay-*) ;; *) exit 9 ;; esac\n\
[ \"$(/bin/cat chaos/fixture 2>/dev/null)\" = \"$FIXTURE\" ] || exit 9\n\
pwd > \"$MARK.where\"\n/bin/cp chaos/stored.json \"$5\"\n";

/// A `WAIT` judge publishes the record `/proc/<its id>/stat` holds of it at the path `MARK` names and
/// then runs `sleep` in that same process, so the record's id and start time name the running judge.
pub const WAIT: &str = "read -r stat < /proc/$$/stat\n\
printf '%s\\n' \"$stat\" > \"$MARK.tmp\" && /bin/mv \"$MARK.tmp\" \"$MARK\" && exec /bin/sleep 600\n";

pub const BUILD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

pub fn receipt(detail: &str) -> String {
    format!(
        "{{\"key\": {{\"row\": \"row-a\", \"outcome\": \"held\", \"system_build\": \"{BUILD}\", \
         \"detail\": \"{detail}\"}}, \"run\": {{\"run_id\": \"run-a\", \"judged\": \"t\", \
         \"interpreter\": \"i\"}}}}\n"
    )
}

pub struct Tree {
    top: PathBuf,
    pub root: PathBuf,
    pub tmp: PathBuf,
    pub mark: PathBuf,
    bin: PathBuf,
}

impl Drop for Tree {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.top);
        if !thread::panicking() {
            removed.expect("the case's scratch directory is removed");
        }
    }
}

impl Tree {
    pub fn new(judge: &str) -> Self {
        let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
        fs::create_dir_all(parent).expect("the scratch root is made");
        let top = make_temp_dir("chaos-receipt-replay-", parent).expect("the scratch is made");
        let (root, tmp, bin) = (top.join("tree"), top.join("tmp"), top.join("bin"));
        for dir in [&root, &tmp, &bin] {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .expect("the directory is made");
        }
        let tree = Self {
            mark: top.join("mark"),
            top,
            root,
            tmp,
            bin,
        };
        tree.python(PYTHON);
        tree.write(
            "chaos/ledger.json",
            r#"{"invariants": [{"id": "row-a", "judge": "chaos/judges/judge.sh row-a"}]}"#,
        );
        tree.write("chaos/project.yaml", "out_of_scope:\n  - x\n");
        tree.write("chaos/fixture", &tree.fixture());
        tree.write("chaos/judges/judge.sh", judge);
        tree.write("chaos/receipts/run-a/row-a.json", &receipt("d"));
        tree.write("chaos/stored.json", &receipt("d"));
        tree.write(
            "chaos/runs/run-a/run.json",
            &format!("{{\"system_build\": \"{BUILD}\"}}\n"),
        );
        tree
    }

    fn fixture(&self) -> String {
        self.top
            .file_name()
            .expect("the scratch has a name")
            .to_string_lossy()
            .into_owned()
    }

    /// `python` writes `text` as the stand-in `python3` the tool finds first on its `PATH`.
    pub fn python(&self, text: &str) {
        executable(&self.bin.join("python3"), text);
    }

    pub fn write(&self, name: &str, text: &str) {
        let path = self.root.join(name);
        fs::create_dir_all(path.parent().expect("a file has a parent"))
            .expect("the parent is made");
        fs::write(path, text).expect("the file is written");
    }

    pub fn command(&self) -> Command {
        let mut path = self.bin.clone().into_os_string();
        path.push(":/usr/bin:/bin");
        let mut command = Command::new(BINARY);
        command
            .arg(&self.bin)
            .arg("chaos-receipt-replay")
            .current_dir(&self.root)
            .env_clear()
            .env("PATH", path)
            .env("TMPDIR", &self.tmp)
            .env(
                "UNDER",
                fs::canonicalize(&self.tmp).expect("the scratch parent resolves"),
            )
            .env("FIXTURE", self.fixture())
            .env("MARK", &self.mark)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    pub fn run(&self, args: &[&str]) -> Run {
        finished(started(self.command().args(args)))
    }

    pub fn marked(&self, suffix: &str) -> PathBuf {
        let mut path: OsString = self.mark.clone().into_os_string();
        path.push(suffix);
        PathBuf::from(path)
    }

    pub fn left(&self) -> Vec<PathBuf> {
        scratch_trees(&self.tmp)
    }
}

/// `started` starts `command` as a [`Tool`].
pub fn started(command: &mut Command) -> Tool {
    Tool::from(command.spawn().expect("the tool starts"))
}

pub fn scratch_trees(parent: &Path) -> Vec<PathBuf> {
    fs::read_dir(parent)
        .expect("the scratch parent lists")
        .map(|entry| entry.expect("the scratch parent lists").path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("chaos-replay-"))
        })
        .collect()
}

/// A test process can hold a signal ignored or blocked, and a child inherits both. `defaulted` gives
/// each of `signals` its default disposition in `command`'s child and unblocks it there.
pub fn defaulted(command: &mut Command, signals: &'static [libc::c_int]) {
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `signal`,
    // `sigemptyset`, `sigaddset` and `sigprocmask` on a set that lives on the child's stack.
    unsafe {
        command.pre_exec(move || {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for &signal in signals {
                if libc::signal(signal, libc::SIG_DFL) == libc::SIG_ERR {
                    return Err(io::Error::last_os_error());
                }
                libc::sigaddset(&mut set, signal);
            }
            if libc::sigprocmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut()) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// `recorded` reads a `/proc/<pid>/stat` record: the process id, the state letter and the start time.
pub fn recorded(stat: &[u8]) -> Option<(libc::pid_t, u8, u64)> {
    let text = std::str::from_utf8(stat).ok()?;
    let pid = text.split(' ').next()?.parse().ok()?;
    let mut fields = text[text.rfind(')')? + 1..].split_whitespace();
    let state = *fields.next()?.as_bytes().first()?;
    Some((pid, state, fields.nth(18)?.parse().ok()?))
}

/// A judge named by the record its stand-in published. The pidfd is opened by the record's process id,
/// and the record read behind that open holds the published start time, so the pidfd names the judge
/// from then on, whatever process takes the id later.
pub struct Judge {
    pub pid: libc::pid_t,
    start: u64,
    held: OwnedFd,
}

impl Judge {
    /// `published` waits for the record a stand-in publishes at `path` by a rename and holds the
    /// process it names.
    pub fn published(path: &Path) -> Self {
        assert!(waited(|| path.exists()), "{} is written", path.display());
        let record = fs::read(path).expect("the judge's record reads");
        let (pid, _, start) = recorded(&record).expect("the stand-in published a stat record");
        // SAFETY: `pidfd_open` takes a process id and a flag word and touches no memory of the caller.
        let opened = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        assert!(opened >= 0, "judge {pid}: {}", io::Error::last_os_error());
        let opened = libc::c_int::try_from(opened).expect("a descriptor fits an int");
        // SAFETY: a return of 0 or more is a new descriptor that this call alone owns.
        let held = unsafe { OwnedFd::from_raw_fd(opened) };
        let judge = Self { pid, start, held };
        assert!(
            judge.state().is_some(),
            "the judge {pid} stands with its published start time"
        );
        judge
    }

    /// `state` is the state letter of the judge's record, taken with its start time from one read, and
    /// `None` once the record is gone or holds another start time.
    pub fn state(&self) -> Option<u8> {
        let stat = fs::read(format!("/proc/{}/stat", self.pid)).ok()?;
        recorded(&stat)
            .filter(|(_, _, start)| *start == self.start)
            .map(|(_, state, _)| state)
    }

    /// `running` holds while the judge's record stands with a state other than an ended process's.
    pub fn running(&self) -> bool {
        self.state()
            .is_some_and(|state| state != b'Z' && state != b'X')
    }

    /// `reaped` waits for the judge's record to go, which its parent's reap brings about.
    pub fn reaped(&self) -> bool {
        waited(|| self.state().is_none())
    }

    /// `ended` holds once the judge has ended, reaped or not: its pidfd then polls readable.
    pub fn ended(&self) -> bool {
        let mut polled = libc::pollfd {
            fd: self.held.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
        unsafe { libc::poll(&mut polled, 1, 0) == 1 }
    }

    /// `kill` sends SIGKILL to the judge through its pidfd and waits for its end. Where the judge is
    /// this process's child, as an orphan is under a subreaper, it then reaps it.
    pub fn kill(&self) -> bool {
        // SAFETY: a null `siginfo` and a zero flag word make `pidfd_send_signal` send the signal as
        // `kill` would, to the process the pidfd names, touching no memory of the caller.
        unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.held.as_raw_fd(),
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            );
        }
        let ended = waited(|| self.ended());
        let id = libc::id_t::try_from(self.held.as_raw_fd()).expect("a descriptor is positive");
        // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` overwrites; `WNOHANG` returns
        // at once, and a pidfd of a process that is no child of this one gives `ECHILD`.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(libc::P_PIDFD, id, &mut info, libc::WEXITED | libc::WNOHANG);
        }
        ended
    }
}

impl Drop for Judge {
    fn drop(&mut self) {
        self.kill();
    }
}

/// An inotify watch of one directory: the kernel queues an event as each entry is made in the
/// directory or moved into it, so an entry made and removed again is seen.
pub struct Watch(OwnedFd);

impl Watch {
    pub fn of(directory: &Path) -> Self {
        let path = std::ffi::CString::new(directory.as_os_str().as_bytes()).expect("a path");
        // SAFETY: `inotify_init1` takes a flag word; a return of 0 or more is a new descriptor that this
        // call alone owns. `inotify_add_watch` reads the NUL-terminated `path`, which outlives the call.
        unsafe {
            let fd = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
            assert!(fd >= 0, "{}", io::Error::last_os_error());
            let watch = Self(OwnedFd::from_raw_fd(fd));
            let added = libc::inotify_add_watch(
                watch.0.as_raw_fd(),
                path.as_ptr(),
                libc::IN_CREATE | libc::IN_MOVED_TO,
            );
            assert!(added >= 0, "{}", io::Error::last_os_error());
            watch
        }
    }

    /// `made` takes the queued events and returns the names of the entries made or moved in.
    pub fn made(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            // SAFETY: `read` writes at most `buffer.len()` bytes into `buffer`.
            let count =
                unsafe { libc::read(self.0.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len()) };
            let Ok(count) = usize::try_from(count) else {
                let error = io::Error::last_os_error();
                assert_eq!(error.kind(), io::ErrorKind::WouldBlock, "{error}");
                return names;
            };
            // An event is a header of four 32-bit words, the last the length of the name that follows,
            // which is padded with NUL bytes.
            let mut at = 0;
            while at < count {
                let length = u32::from_ne_bytes(
                    buffer[at + 12..at + 16]
                        .try_into()
                        .expect("the length word"),
                ) as usize;
                let name = &buffer[at + 16..at + 16 + length];
                let end = name.iter().position(|&byte| byte == 0).unwrap_or(length);
                names.push(String::from_utf8_lossy(&name[..end]).into_owned());
                at += 16 + length;
            }
            if count == 0 {
                return names;
            }
        }
    }
}
