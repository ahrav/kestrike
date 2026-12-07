#![cfg(target_os = "linux")]

mod evidence;
mod launch;
mod marks;
mod record;
mod signals;

use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::gameday::{FileId, Standing};
use kestrike_tools::host_stop::{Disk, Files, Links};
use kestrike_tools::temp_dir::make_temp_dir;

use crate::restart::{expect_child, own_proc, started_again, without_token};

/// The variable that names the window a re-started test executable runs.
const ROLE: &str = "HOST_STOP_WINDOW";
/// The environment variable named by `PLACE` identifies the directory where `started_again` checks
/// for the parent's token.
const PLACE: &str = "HOST_STOP_PLACE";
/// The longest wait for a file another process writes.
const MARKER_LIMIT: Duration = Duration::from_secs(30);
const CLAIMED: &str = "the window claimed its start: ";
const PASSED: &str = "the window passed: ";

/// A directory the test process created with mode 0700, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let parent = std::env::temp_dir()
            .canonicalize()
            .expect("the temporary directory resolves");
        let prefix = format!("kestrike-tools-host-stop-{label}-");
        Self(make_temp_dir(&prefix, &parent).expect("the scratch directory is made"))
    }

    fn dir(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir(&path).expect("the directory is made");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The sorted names of the entries of `directory`.
fn listing(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| {
            entry
                .expect("the directory lists")
                .file_name()
                .into_string()
                .expect("a UTF-8 name")
        })
        .collect();
    names.sort_unstable();
    names
}

/// `gone` holds once no process `pid` is left, a zombie included, since a zombie keeps `/proc/<pid>`.
/// It panics unless `/proc/self` reads as this process's id, as a `/proc` of this process's own
/// namespace does.
fn gone(pid: u32) -> bool {
    own_proc();
    match fs::symlink_metadata(Path::new("/proc").join(pid.to_string())) {
        Ok(_) => false,
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Err(error) => panic!("/proc/{pid}: {error}"),
    }
}

/// A newline marks a complete process ID record in `path`.
fn starts(path: &Path) -> Vec<u32> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => panic!("{}: {error}", path.display()),
    };
    let mut pids = Vec::new();
    for line in text.split_inclusive('\n') {
        let Some(digits) = line.strip_suffix('\n') else {
            break;
        };
        let canonical = !digits.is_empty()
            && !digits.starts_with('0')
            && digits.bytes().all(|byte| byte.is_ascii_digit());
        assert!(canonical, "{}: {digits:?} is a process id", path.display());
        pids.push(digits.parse().expect("a start line holds a process id"));
    }
    pids
}

fn no_marker(path: &Path) {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        other => panic!("{}: no start leaves no marker: {other:?}", path.display()),
    }
}

fn first_start(path: &Path) -> u32 {
    let start = Instant::now();
    loop {
        if let Some(&pid) = starts(path).first() {
            return pid;
        }
        assert!(
            start.elapsed() < MARKER_LIMIT,
            "{} records a start within {MARKER_LIMIT:?}",
            path.display()
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// One file step [`Observed`] saw: the step's name and the descriptor or descriptors it acted on.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Seen {
    step: &'static str,
    fds: Vec<RawFd>,
    path: Option<PathBuf>,
}

/// A failure [`Observed`] plants: the `nth` call of `step`, counted from 1, fails with `errno`.
#[derive(Clone, Copy, Debug)]
struct Fault {
    step: &'static str,
    nth: usize,
    errno: i32,
}

/// What a link with a planted fault leaves at the name before it returns its error.
#[derive(Clone, Copy, Debug)]
enum Left {
    /// The entry of the unnamed file, as a link that returns success leaves it.
    Made,
    /// A file of another writer, holding [`OTHER`].
    Other,
}

const OTHER: &[u8] = b"another writer's mark\n";

/// The system's file steps, each logged before it runs, with the planted faults, a cap on the bytes
/// one write takes, a write that takes nothing, and a pause: at the `nth` call of a step the writer
/// creates the file `ready` and sleeps until it is killed. A link with a planted fault first leaves
/// at the name what `link_leaves` says. The read of the unnamed file's identity and the look at the
/// name use separate records: `looked` holds the identity supplied to each look, `created` the
/// identity of the unnamed file, and `id_fault` and `look_fault` the error each of the two returns.
/// `look_answer` is the answer a look returns in place of the system's, `count` the link count or
/// the error a read of it returns in place of the system's, and `id_reads` and `count_reads` count
/// the reads of the identity and of the link count.
#[derive(Default)]
struct Observed {
    seen: RefCell<Vec<Seen>>,
    faults: Vec<Fault>,
    write_cap: Option<usize>,
    stall: Option<usize>,
    overreport: bool,
    pause: Option<(&'static str, usize, PathBuf)>,
    unnamed: RefCell<Option<(u64, u64)>>,
    link_leaves: Option<Left>,
    id_fault: Option<i32>,
    look_fault: Option<i32>,
    look_answer: Option<Standing>,
    count: Option<Result<u64, i32>>,
    id_reads: Cell<usize>,
    count_reads: Cell<usize>,
    created: RefCell<Option<FileId>>,
    looked: RefCell<Vec<FileId>>,
}

impl Observed {
    fn failing(faults: &[Fault]) -> Self {
        Self {
            faults: faults.to_vec(),
            ..Self::default()
        }
    }

    fn steps(&self) -> Vec<&'static str> {
        self.seen.borrow().iter().map(|seen| seen.step).collect()
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.borrow().clone()
    }

    /// `enter` logs the step and returns its planted failure, or pauses the writer at it.
    fn enter(&self, step: &'static str, fds: Vec<RawFd>, path: Option<&Path>) -> io::Result<usize> {
        let mut seen = self.seen.borrow_mut();
        seen.push(Seen {
            step,
            fds,
            path: path.map(Path::to_path_buf),
        });
        let nth = seen.iter().filter(|seen| seen.step == step).count();
        drop(seen);
        if let Some((at, when, ready)) = &self.pause
            && *at == step
            && *when == nth
        {
            File::create(ready).expect("the ready file is made");
            loop {
                thread::sleep(Duration::from_secs(1));
            }
        }
        match self
            .faults
            .iter()
            .find(|fault| fault.step == step && fault.nth == nth)
        {
            Some(fault) => Err(io::Error::from_raw_os_error(fault.errno)),
            None => Ok(nth),
        }
    }
}

impl Files for Observed {
    fn open_directory(&self, path: &Path, links: Links) -> io::Result<File> {
        self.enter("open_directory", vec![], Some(path))?;
        Disk.open_directory(path, links)
    }

    fn open_unnamed(&self, directory: &Path) -> io::Result<File> {
        self.enter("open_unnamed", vec![], Some(directory))?;
        let file = Disk.open_unnamed(directory)?;
        if let Some(seen) = self.seen.borrow_mut().last_mut() {
            seen.fds = vec![file.as_raw_fd()];
        }
        let metadata = file.metadata()?;
        *self.unnamed.borrow_mut() = Some((metadata.dev(), metadata.ino()));
        *self.created.borrow_mut() = Some(FileId::of(&file)?);
        Ok(file)
    }

    fn write(&self, file: &File, bytes: &[u8]) -> io::Result<usize> {
        let nth = self.enter("write", vec![file.as_raw_fd()], None)?;
        if self.stall == Some(nth) {
            return Ok(0);
        }
        let taken = self
            .write_cap
            .map_or(bytes.len(), |cap| cap.min(bytes.len()));
        let written = Disk.write(file, &bytes[..taken])?;
        Ok(if self.overreport {
            bytes.len() + 1
        } else {
            written
        })
    }

    fn fsync(&self, file: &File) -> io::Result<()> {
        self.enter("fsync", vec![file.as_raw_fd()], None)?;
        Disk.fsync(file)
    }

    fn fsync_directory(&self, directory: &File) -> io::Result<()> {
        self.enter("fsync_directory", vec![directory.as_raw_fd()], None)?;
        Disk.fsync_directory(directory)
    }

    fn link(&self, file: &File, directory: &File, name: &std::ffi::OsStr) -> io::Result<()> {
        let planted = self.enter("link", vec![file.as_raw_fd(), directory.as_raw_fd()], None);
        match (&planted, self.link_leaves) {
            (Err(_), Some(Left::Made)) => {
                Disk.link(file, directory, name).expect("the link is made");
            }
            (Err(_), Some(Left::Other)) => {
                let held = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
                fs::write(held.join(name), OTHER).expect("the other file is made");
            }
            _ => {}
        }
        planted?;
        Disk.link(file, directory, name)
    }

    fn file_id(&self, file: &File) -> io::Result<FileId> {
        self.id_reads.set(self.id_reads.get() + 1);
        match self.id_fault {
            Some(errno) => Err(io::Error::from_raw_os_error(errno)),
            None => Disk.file_id(file),
        }
    }

    fn link_count(&self, file: &File) -> io::Result<u64> {
        self.count_reads.set(self.count_reads.get() + 1);
        match self.count {
            Some(Ok(count)) => Ok(count),
            Some(Err(errno)) => Err(io::Error::from_raw_os_error(errno)),
            None => Disk.link_count(file),
        }
    }

    fn standing(
        &self,
        directory: &File,
        created: FileId,
        name: &std::ffi::OsStr,
    ) -> io::Result<Standing> {
        self.looked.borrow_mut().push(created);
        match (self.look_fault, self.look_answer) {
            (Some(errno), _) => Err(io::Error::from_raw_os_error(errno)),
            (None, Some(answer)) => Ok(answer),
            (None, None) => Disk.standing(directory, created, name),
        }
    }

    fn unlink(&self, directory: &File, name: &std::ffi::OsStr) -> io::Result<()> {
        self.enter("unlink", vec![directory.as_raw_fd()], None)?;
        Disk.unlink(directory, name)
    }

    fn try_lock(&self, directory: &File) -> io::Result<()> {
        self.enter("try_lock", vec![directory.as_raw_fd()], None)?;
        Disk.try_lock(directory)
    }

    fn lstat(&self, path: &Path) -> io::Result<fs::Metadata> {
        self.enter("lstat", vec![], Some(path))?;
        Disk.lstat(path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.enter("exists", vec![], Some(path)).is_ok() && Disk.exists(path)
    }

    fn mkdir(&self, path: &Path) -> io::Result<()> {
        self.enter("mkdir", vec![], Some(path))?;
        Disk.mkdir(path)
    }

    fn rmdir(&self, path: &Path) -> io::Result<()> {
        self.enter("rmdir", vec![], Some(path))?;
        Disk.rmdir(path)
    }
}

/// `start_window` starts this test executable again for the test `name` alone, with `window` in
/// [`ROLE`] and `place` in [`PLACE`]. A `prefix` runs under `/bin/sh`, which then replaces itself with
/// the executable; with an empty `prefix`, `env` starts the executable itself. The environment is the
/// variables the window reads and nothing else.
fn start_window(name: &str, window: &str, place: &Path, prefix: &str) -> Command {
    start_window_with(name, window, place, prefix, &[])
}

/// `start_window_with` also gives `env` the options `signals`. A disposition `env` sets reaches the
/// window when `prefix` is empty: a shell between the two can replace it, as dash catches SIGCHLD
/// whatever it inherits, and a caught signal has its default action after the `exec`.
fn start_window_with(
    name: &str,
    window: &str,
    place: &Path,
    prefix: &str,
    signals: &[&str],
) -> Command {
    expect_child(place);
    let mut command = Command::new("/usr/bin/env");
    command.arg("--default-signal=INT,TERM,HUP").args(signals);
    if !prefix.is_empty() {
        command
            .args(["/bin/sh", "-c"])
            .arg(format!("{prefix} exec \"$0\" \"$@\""));
    }
    command
        .arg(std::env::current_exe().expect("the test executable is known"))
        .args(["--exact", name, "--nocapture", "--test-threads", "1"])
        .env_clear()
        .env(ROLE, window)
        .env(PLACE, place)
        .env("TMPDIR", std::env::temp_dir());
    command
}

/// `passed` fails the case unless the window's run passed its one test.
fn passed(window: &str, output: &Output) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let shown = format!(
        "{window}: {}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{shown}");
    assert!(stdout.contains("1 passed"), "{shown}");
    assert!(stdout.contains(&format!("{CLAIMED}{window}\n")), "{shown}");
    println!("{PASSED}{window}");
}

fn window() -> Option<(String, PathBuf)> {
    let place = started_again(PLACE)?;
    let window = std::env::var(ROLE).expect("a window is given its name");
    println!("{CLAIMED}{window}");
    Some((window, place))
}

const PARENTS: [(&str, usize); 14] = [
    (
        "host_stop::evidence::a_second_holder_is_refused_and_the_lock_frees_on_drop",
        1,
    ),
    (
        "host_stop::launch::an_empty_path_entry_names_the_working_directory",
        1,
    ),
    (
        "host_stop::launch::output_refuses_an_ignored_sigchld_before_it_starts_the_command",
        1,
    ),
    (
        "host_stop::launch::a_sigchld_action_with_sa_nocldwait_refuses_a_call_and_a_command_before_either_starts",
        2,
    ),
    (
        "host_stop::launch::a_call_cut_or_interrupted_while_a_descendant_holds_its_streams_leaves_no_reader_and_no_pipe_end",
        3,
    ),
    (
        "host_stop::launch::a_cut_behind_two_closed_streams_returns_where_sigpipe_has_its_default_action",
        1,
    ),
    (
        "host_stop::launch::a_command_starts_at_the_lowest_descriptor_limit_its_spawn_alone_needs",
        1,
    ),
    (
        "host_stop::marks::a_kill_before_the_link_leaves_no_entry_and_after_it_the_mark_stands",
        marks::KILLS,
    ),
    (
        "host_stop::marks::a_mark_has_mode_0644_under_an_umask_of_0",
        2,
    ),
    (
        "host_stop::signals::a_real_sigterm_reaches_the_record_and_an_ignored_hangup_stays_ignored",
        1,
    ),
    (
        "host_stop::signals::each_handled_signal_reaches_the_record_and_a_blocked_one_waits_for_it",
        1,
    ),
    (
        "host_stop::signals::an_ignored_sigchld_refuses_the_call_before_any_child_starts",
        1,
    ),
    (
        "host_stop::signals::install_each_catches_an_ignored_sigterm_and_sigint_and_leaves_an_unnamed_signal_ignored",
        1,
    ),
    (
        "host_stop::signals::install_each_unblocks_a_named_signal_so_one_pending_under_an_inherited_block_reaches_the_record",
        1,
    ),
];

#[test]
fn both_variables_over_an_empty_directory_still_start_each_window() {
    for (case, windows) in PARENTS {
        let ran = without_token(case, &[ROLE, PLACE]);
        let stdout = ran.passed();
        assert_eq!(stdout.matches(PASSED).count(), windows, "{}", ran.shown);
        assert!(!stdout.contains(CLAIMED), "{}", ran.shown);
    }
}
