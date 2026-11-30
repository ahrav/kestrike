//! `Tree` keeps the tree under replay and the scratch parent in separate directories of one top, so a
//! case reads what the replay left under the scratch parent before the fixture's drop removes both.

#![cfg(target_os = "linux")]

mod runs;
mod signals;
mod streams;
mod watch;

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use kestrike_tools::temp_dir::make_temp_dir;

pub use crate::pre_push_checks::push::{BINARY, Run, Tool, executable, finished, waited};
pub use watch::Watch;

const PYTHON: &str = "#!/bin/sh\n\
if [ \"$1\" != -I ] || [ \"$2\" != -B ]; then exit 9; fi\n\
shift 2\n\
exec /bin/sh \"$@\"\n";

pub const COPY: &str = "here=$(/bin/pwd -P)\n\
[ \"${here%/*}\" = \"$UNDER\" ] || exit 9\n\
case \"${here##*/}\" in chaos-replay-*) ;; *) exit 9 ;; esac\n\
[ \"$(/bin/cat chaos/fixture 2>/dev/null)\" = \"$FIXTURE\" ] || exit 9\n\
pwd > \"$MARK.where\"\n/bin/cp chaos/stored.json \"$5\"\n";

pub const WAIT: &str = "read -r stat < /proc/$$/stat\n\
printf '%s\\n' \"$stat\" > \"$MARK.tmp\" && /bin/mv \"$MARK.tmp\" \"$MARK\" && exec /bin/sleep 600\n";

pub const ANSWER: &str = "read -r stat < /proc/$$/stat\n\
printf '%s\\n' \"$stat\" > \"$MARK.tmp\" && /bin/mv \"$MARK.tmp\" \"$MARK\"\n\
i=0\n\
while [ $i -lt 12000 ]; do\n\
  if [ -e \"$MARK.ask\" ] && [ ! -e \"$MARK.answer\" ]; then : > \"$MARK.answer\"; fi\n\
  /bin/sleep 0.05\n\
  i=$((i + 1))\n\
done\n";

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

/// `defaulted` gives each of `signals` its default disposition in `command`'s child and unblocks it
/// there. The child inherits the test process's signal dispositions and signal mask at fork.
pub fn defaulted(command: &mut Command, signals: &'static [libc::c_int]) {
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `signal`,
    // `sigemptyset`, `sigaddset` and `sigprocmask`. The signal set lives on the child's stack.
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

pub fn recorded(stat: &[u8]) -> Option<(libc::pid_t, u8, u64)> {
    let text = String::from_utf8_lossy(stat);
    let pid = text.split(' ').next()?.parse().ok()?;
    let mut fields = text[text.rfind(')')? + 1..].split_whitespace();
    let state = *fields.next()?.as_bytes().first()?;
    Some((pid, state, fields.nth(18)?.parse().ok()?))
}

fn identified(pid: libc::pid_t, start: u64) -> Option<u8> {
    let path = format!("/proc/{pid}/stat");
    let stat = match fs::read(&path) {
        Ok(stat) => stat,
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                || error.raw_os_error() == Some(libc::ESRCH) =>
        {
            return None;
        }
        Err(error) => panic!("{path}: {error}"),
    };
    let (_, state, now) = recorded(&stat).unwrap_or_else(|| panic!("{path} holds no stat record"));
    (now == start).then_some(state)
}

pub fn adopting() {
    static SET: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    SET.get_or_init(|| {
        let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
        // SAFETY: `prctl` with `PR_SET_CHILD_SUBREAPER` reads its four variadic operands as
        // `unsigned long` values, which these are.
        let status =
            unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on, unused, unused, unused) };
        assert_eq!(status, 0, "{}", io::Error::last_os_error());
    });
}

pub struct Judge {
    pub pid: libc::pid_t,
    start: u64,
    held: OwnedFd,
    reaps: bool,
}

impl Judge {
    pub fn published(path: &Path) -> Self {
        Self::named(path, true)
    }

    pub fn waited_for_elsewhere(path: &Path) -> Self {
        Self::named(path, false)
    }

    fn named(path: &Path, reaps: bool) -> Self {
        assert!(waited(|| path.exists()), "{} is written", path.display());
        let record = fs::read(path).expect("the judge's record reads");
        let (pid, _, start) = recorded(&record).expect("the stand-in published a stat record");
        // SAFETY: `pidfd_open` takes both `pid` and its flags by value.
        let opened = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        assert!(opened >= 0, "judge {pid}: {}", io::Error::last_os_error());
        let opened = libc::c_int::try_from(opened).expect("a descriptor fits an int");
        // SAFETY: `opened` is a new descriptor that `pidfd_open` returned, and `held` alone owns it.
        let held = unsafe { OwnedFd::from_raw_fd(opened) };
        assert!(
            identified(pid, start).is_some(),
            "the process {pid} stands with the published start time"
        );
        Self {
            pid,
            start,
            held,
            reaps,
        }
    }

    pub fn state(&self) -> Option<u8> {
        identified(self.pid, self.start)
    }

    pub fn running(&self) -> bool {
        self.state()
            .is_some_and(|state| state != b'Z' && state != b'X')
    }

    pub fn reaped(&self) -> bool {
        waited(|| self.state().is_none())
    }

    pub fn ended(&self) -> bool {
        let mut polled = libc::pollfd {
            fd: self.held.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
        unsafe { libc::poll(&mut polled, 1, 0) == 1 }
    }

    pub fn kill(&self) -> bool {
        // SAFETY: `pidfd_send_signal` with a null `siginfo` and zero flags sends SIGKILL to the process
        // that the pidfd `self.held` names.
        unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.held.as_raw_fd(),
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            );
        }
        waited(|| self.ended())
    }

    pub fn collected(&self) -> bool {
        let id = libc::id_t::try_from(self.held.as_raw_fd()).expect("a descriptor is positive");
        // SAFETY: all-zero bytes are a valid `siginfo_t`, and `waitid` writes into `info`, which
        // outlives the call. `si_pid` reads the field that a return of 0 with `WEXITED` fills.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(libc::P_PIDFD, id, &mut info, libc::WEXITED | libc::WNOHANG) == 0
                && info.si_pid() == self.pid
        }
    }
}

impl Drop for Judge {
    fn drop(&mut self) {
        self.kill();
        if self.reaps {
            self.collected();
        }
    }
}
