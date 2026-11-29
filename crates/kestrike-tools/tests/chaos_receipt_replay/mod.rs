//! `Tree` keeps the tree under replay and the scratch parent in separate directories of one top, so a
//! case reads what the replay left under the scratch parent before the fixture's drop removes both.

#![cfg(target_os = "linux")]

mod runs;
mod signals;
mod streams;

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::temp_dir::make_temp_dir;

pub const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

pub const LIMIT: Duration = Duration::from_secs(60);

const PYTHON: &str = "#!/bin/sh\n\
if [ \"$1\" != -I ] || [ \"$2\" != -B ]; then exit 9; fi\n\
shift 2\n\
exec /bin/sh \"$@\"\n";

pub const COPY: &str = "here=$(/bin/pwd -P)\n\
[ \"${here%/*}\" = \"$UNDER\" ] || exit 9\n\
case \"${here##*/}\" in chaos-replay-*) ;; *) exit 9 ;; esac\n\
[ \"$(/bin/cat chaos/fixture 2>/dev/null)\" = \"$FIXTURE\" ] || exit 9\n\
pwd > \"$MARK.where\"\n/bin/cp chaos/stored.json \"$5\"\n";

pub const WAIT: &str = "printf '%s\\n' \"$$\" > \"$MARK.tmp\" && /bin/mv \"$MARK.tmp\" \"$MARK\" && exec /bin/sleep 600\n";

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
        executable(&bin.join("python3"), PYTHON);
        let tree = Self {
            mark: top.join("mark"),
            top,
            root,
            tmp,
            bin,
        };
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
        finished(self.command().args(args).spawn().expect("the tool starts"))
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

#[derive(Debug)]
pub struct Run {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// `finished` drains stdout and stderr on threads of their own, so a full pipe cannot block `child` while
/// `finished` polls for its exit.
pub fn finished(mut child: Child) -> Run {
    let reader = |stream: Option<Box<dyn Read + Send>>| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut stream) = stream {
                stream.read_to_end(&mut bytes).expect("the stream reads");
            }
            String::from_utf8(bytes).expect("the stream is UTF-8")
        })
    };
    let stdout = reader(
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    let stderr = reader(
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    );
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the tool is polled") {
            break status;
        }
        if start.elapsed() >= LIMIT {
            child.kill().expect("the tool is killed");
            child.wait().expect("the tool is reaped");
            panic!("the tool ran past {LIMIT:?}");
        }
        thread::sleep(Duration::from_millis(5));
    };
    Run {
        code: status.code(),
        stdout: stdout.join().expect("standard output is read"),
        stderr: stderr.join().expect("standard error is read"),
    }
}

pub fn executable(path: &Path, text: &str) {
    let mut writer = Command::new("/bin/sh")
        .args(["-c", r#"/bin/cat > "$1" && /bin/chmod 700 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the program's writer starts");
    writer
        .stdin
        .take()
        .expect("the writer's input is a pipe")
        .write_all(text.as_bytes())
        .expect("the program's text reaches the writer");
    let status = writer.wait().expect("the program's writer is reaped");
    assert!(status.success(), "the program is written: {status}");
}

/// A test process can hold a signal ignored, and a child inherits that. `defaulted` gives each of
/// `signals` its default disposition in `command`'s child.
pub fn defaulted(command: &mut Command, signals: &'static [libc::c_int]) {
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `signal` to give each
    // signal of `signals` its default disposition in the child.
    unsafe {
        command.pre_exec(move || {
            for &signal in signals {
                if libc::signal(signal, libc::SIG_DFL) == libc::SIG_ERR {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
}

pub fn waited(mut ready: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while !ready() {
        if start.elapsed() >= LIMIT {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
    true
}

pub fn process_id(path: &Path) -> libc::pid_t {
    assert!(waited(|| path.exists()), "{} is written", path.display());
    fs::read_to_string(path)
        .expect("the process id file reads")
        .trim()
        .parse()
        .expect("the file holds a process id")
}

pub fn start_time(pid: libc::pid_t) -> Option<u64> {
    let stat = match fs::read(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat,
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                || error.raw_os_error() == Some(libc::ESRCH) =>
        {
            return None;
        }
        Err(error) => panic!("/proc/{pid}/stat: {error}"),
    };
    let end = stat
        .iter()
        .rposition(|&byte| byte == b')')
        .expect("a stat record holds its command name in parentheses");
    let fields = String::from_utf8_lossy(&stat[end + 1..]).into_owned();
    let start = fields
        .split_whitespace()
        .nth(19)
        .expect("a stat record holds field 22");
    Some(start.parse().expect("the start time is a number"))
}

pub fn gone(pid: libc::pid_t, start: u64) -> bool {
    waited(|| start_time(pid) != Some(start))
}

pub fn stop(pid: libc::pid_t, start: u64) {
    // SAFETY: `pidfd_open` takes a process id and a flag word and touches no memory of the caller.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return;
    }
    let fd = i32::try_from(fd).expect("a descriptor fits an i32");
    if start_time(pid) == Some(start) {
        // SAFETY: `fd` is the pidfd opened above; a null `siginfo` and a zero flag word make the call
        // send `SIGKILL` as `kill` would, touching no memory of the caller.
        let sent = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                fd,
                libc::SIGKILL,
                std::ptr::null::<u8>(),
                0,
            )
        };
        assert!(sent == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH));
    }
    // SAFETY: `fd` is the descriptor `pidfd_open` returned, closed once here.
    unsafe { libc::close(fd) };
}
