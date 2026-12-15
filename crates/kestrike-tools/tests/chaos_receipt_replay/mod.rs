//! `Tree` keeps the tree under replay and the scratch parent in separate directories of one top, so a
//! case reads what the replay left under the scratch parent before the fixture's drop removes both.

#![cfg(target_os = "linux")]

mod runs;
mod signals;
pub(crate) mod streams;
mod watch;

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use kestrike_tools::temp_dir::make_temp_dir;

pub use crate::pre_push_checks::push::subreaper as adopting;
pub use crate::pre_push_checks::push::{BINARY, Run, Tool, executable, finished, waited};
use crate::process_support::{Pinned, records};
pub use watch::Watch;

const STARTER: &str = "#!/bin/sh\n\
if [ \"$1\" != . ]; then exit 9; fi\n\
shift\n\
exec /bin/sh \"$@\"\n";

pub const COPY: &str = "here=$(/bin/pwd -P)\n\
[ \"${here%/*}\" = \"$UNDER\" ] || exit 9\n\
case \"${here##*/}\" in chaos-replay-*) ;; *) exit 9 ;; esac\n\
[ \"$(/bin/cat chaos/fixture 2>/dev/null)\" = \"$FIXTURE\" ] || exit 9\n\
pwd > \"$MARK.where\"\n/bin/cp chaos/stored.json \"$5\"\n";

pub const WAIT: &str = "read -r stat < /proc/$$/stat\n\
printf '%s\\n' \"$stat\" > \"$MARK.tmp\" && /bin/mv \"$MARK.tmp\" \"$MARK\" && exec /bin/sleep 600\n";

/// The stand-in publishes its process record at `$MARK` and reads one line from the FIFO `$MARK.gate`,
/// which the case's [`Gate`] holds. On the line `go` it creates or truncates `$MARK.answer` and
/// replaces itself with `/bin/sleep 600`. A failed `read` or a value other than `go` after `read`
/// trims `IFS` whitespace makes the stand-in exit 9. The read is a shell builtin, so the wait stays
/// in the stand-in's own process.
pub const ANSWER: &str = "read -r stat < /proc/$$/stat\n\
printf '%s\\n' \"$stat\" > \"$MARK.tmp\" && /bin/mv \"$MARK.tmp\" \"$MARK\"\n\
read -r line < \"$MARK.gate\" && [ \"$line\" = go ] || exit 9\n\
: > \"$MARK.answer\"\n\
exec /bin/sleep 600\n";

/// A [`Gate`] holds the case's FIFO open for reading and writing. A stand-in's read of a line from it
/// returns once [`Gate::release`] writes the line `go`. When the FIFO is empty and its last writer
/// closes, that read returns the end of the stream. The drop removes the FIFO's name and then closes
/// it, so a stand-in whose open looks the name up after the drop fails its open. An open that found
/// the name ahead of the drop and reaches the FIFO after the close waits for a writer with no bound.
pub struct Gate(fs::File, PathBuf);

impl Gate {
    pub fn at(path: &Path) -> Self {
        use std::os::unix::ffi::OsStrExt;
        let named = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("a path");
        // SAFETY: `mkfifo` reads the NUL-terminated `named`, which outlives the call.
        let made = unsafe { libc::mkfifo(named.as_ptr(), 0o600) };
        assert_eq!(
            made,
            0,
            "{}: {}",
            path.display(),
            io::Error::last_os_error()
        );
        let held = fs::OpenOptions::new().read(true).write(true).open(path);
        Self(held.expect("the gate opens"), path.to_owned())
    }

    pub fn release(&self) {
        use std::io::Write;
        (&self.0)
            .write_all(b"go\n")
            .expect("the gate takes its line");
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.1);
    }
}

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
        let parent = crate::scratch_support::scratch_root();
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
        tree.starter(STARTER);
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
        tree.sourced();
        tree
    }

    fn sourced(&self) {
        use kestrike_tools::judges;
        let package = Path::new(env!("CARGO_MANIFEST_DIR"));
        for file in judges::files("chaos_judges").expect("the build hashes the judges") {
            let target = self.root.join(judges::PACKAGE).join(file);
            fs::create_dir_all(target.parent().expect("a parent")).expect("the parent is made");
            fs::copy(package.join(file), &target).expect("the source is copied");
        }
    }

    fn fixture(&self) -> String {
        self.top
            .file_name()
            .expect("the scratch has a name")
            .to_string_lossy()
            .into_owned()
    }

    pub fn starter(&self, text: &str) {
        executable(&self.bin.join("starter"), text);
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
            .arg0(self.bin.join("starter"))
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

/// `collected` reaps the pinned process if it has exited and is this process's child, and returns
/// whether it did. An orphan that this process adopted as a subreaper is such a child.
pub fn collected(pinned: &Pinned) -> bool {
    let id = libc::id_t::try_from(pinned.as_fd().as_raw_fd()).expect("a descriptor is positive");
    // SAFETY: all-zero bytes are a valid `siginfo_t`, and `waitid` writes into `info`, which
    // outlives the call. `si_pid` reads the field that a return of 0 with `WEXITED` fills.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(libc::P_PIDFD, id, &mut info, libc::WEXITED | libc::WNOHANG) == 0
            && info.si_pid() == pinned.pid
    }
}

/// A pinned process that the drop signals: it sends SIGKILL through the pin. Behind that send it
/// polls, as `collects` says, for up to the 10 s of [`waited`] until this process has collected the
/// process or the pin reads it as reaped. A poll that reaches its bound leaves the process
/// uncollected.
pub struct Killed {
    pub pin: Pinned,
    collects: Collects,
}

/// When the drop of a [`Killed`] polls behind its signal.
enum Collects {
    /// Whatever the send returned: this process is the one that collects the process.
    Always,
    /// Behind a send that returned no error.
    Sent,
    /// Never: another process waits for the pinned one, and the drop makes no wait call on it.
    Never,
}

impl Killed {
    pub fn collecting(pin: Pinned) -> Self {
        Self {
            pin,
            collects: Collects::Always,
        }
    }
}

impl Drop for Killed {
    fn drop(&mut self) {
        let sent = self.pin.signal(libc::SIGKILL).is_ok();
        let polls = match self.collects {
            Collects::Always => true,
            Collects::Sent => sent,
            Collects::Never => false,
        };
        if polls {
            waited(|| collected(&self.pin) || self.pin.signal(0).is_ok_and(|stands| !stands));
        }
    }
}

/// A judge the stand-in published at a marker, pinned by the token `MARK`, which the fixture gives the
/// tool and the tool's judges inherit. On drop, `Judge` attempts to send `SIGKILL` to the pinned
/// process. A judge made with [`Judge::published`] polls for reaping if the `SIGKILL` call returns
/// `Ok`. The check succeeds when this process collects the judge or the pinned process disappears.
/// A case declares its `Judge` ahead of the tool it starts, so the tool's guard drops first and reaps
/// the tool. A judge whose parent was that tool is then an orphan its new parent can collect; a
/// different parent reaps its own judge, as in the hook's replay row.
pub struct Judge {
    pub pid: libc::pid_t,
    record: crate::process_support::Stat,
    held: Killed,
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
        let named = records(path).expect("the judge's record reads");
        let [stat] = named.as_slice() else {
            panic!("the stand-in published one stat record: {named:?}");
        };
        let held = Pinned::carrying(stat.pid, "MARK", path.as_os_str())
            .unwrap_or_else(|error| panic!("the judge {} is pinned: {error}", stat.pid));
        Self {
            pid: stat.pid,
            record: *stat,
            held: Killed {
                pin: held,
                collects: if reaps {
                    Collects::Sent
                } else {
                    Collects::Never
                },
            },
        }
    }

    /// Whether the published record names `parent` as its parent and is the record of the pinned
    /// process, read from `/proc` while that process has not exited.
    pub fn child_of(&self, parent: u32) -> bool {
        i64::from(self.record.parent) == i64::from(parent)
            && self.held.pin.wrote(&self.record).unwrap_or(false)
    }

    pub fn running(&self) -> bool {
        !self.held.pin.ended()
    }

    pub fn reaped(&self) -> bool {
        waited(|| self.held.pin.reaped())
    }

    pub fn kill(&self) -> bool {
        let sent = self.held.pin.signal(libc::SIGKILL);
        sent.unwrap_or_else(|error| panic!("the judge {} is signalled: {error}", self.pid));
        waited(|| self.held.pin.ended())
    }

    pub fn collected(&self) -> bool {
        collected(&self.held.pin)
    }
}
