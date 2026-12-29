//! The check, step for step. [`checked`] makes the refusals that stand ahead of every row: of the
//! caller's environment and of a Git older than the children's settings need, as the tool
//! `baseline-executor` makes them, of a top that is no checkout's root, and of a scratch directory
//! that another user could change. It then judges each row in turn. A row whose start commit the
//! checkout lacks, or with a change under a path the row reads that is not committed, gets no
//! verdict ahead of any write. Every other row gets a directory of its own under the scratch
//! directory, with the start tree inside it, laid by `overlay::laid` from `HEAD`'s blobs; then the
//! install's digest in the scratch tree's record, the lock where the start commit tracks none, and
//! one `cargo check` of the package's library test target under the supervisor, whose JSON
//! messages give the row's lines.
//!
//! The directory goes on every way out of a row: the worktree by `git worktree remove`, then the
//! directory with the build's files and its target directory. A recorded SIGINT, SIGTERM or SIGHUP
//! ends the build through the supervisor, which takes SIGTERM and stops its process group, and
//! then takes the same way out. The kernel sends the supervisor SIGTERM when the tool's process
//! ends, so a SIGKILL of the tool ends the build as well; the directory then stays.
//!
//! The check takes no refusal of a Cargo configuration file outside the start tree: it publishes
//! no executable, so it holds no flag of one, and it reads the host's configuration as it stands.
//! It names the build's target directory inside the start tree itself, so no configuration moves
//! the build's files out of the directory that is removed.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};
use std::time::Duration;

use super::NAME;
use super::install;
use super::lock;
use super::messages::{Place, faults};
use super::table::{Lock, Row};
use crate::environ::{Environ, get, set};
use crate::process::{Interrupt, Overlong, exit_code, exited_within, spawned_hooked};
use crate::tools::baseline_executor::compiled::ended_with_parent;
use crate::tools::baseline_executor::environment::{children, refused, supported};
use crate::tools::baseline_executor::overlay::laid;
use crate::tools::lane_supervise;
use crate::tools::pre_push_checks::scratch_refusal;

/// What one run of the tool is given.
pub(super) struct Run<'a> {
    pub(super) rows: &'a [Row<'a>],
    /// The top level of the checkout whose `HEAD` is laid.
    pub(super) top: &'a Path,
    /// The environment the tool was started in.
    pub(super) caller: &'a Environ,
    /// The executable image the build's supervisor is started from.
    pub(super) image: &'a OsStr,
    /// The limit of one row's build, in the supervisor's form.
    pub(super) limit: &'a str,
    /// The record of the signals the tool handles.
    pub(super) interrupt: &'a Interrupt,
}

/// The limit of one row's build, several times what a cold build of a row takes on a host of few
/// processors: a build that passes it is stopped and gets no verdict.
pub(super) const LIMIT: &str = "30m";

/// The exit for a row with an error in a laid file.
pub(super) const BROKEN: u8 = 1;
/// The exit for a run in which a row got no verdict and none is broken.
pub(super) const NO_VERDICT: u8 = 3;
/// The exit for a run whose standard output took no line.
pub(super) const UNWRITTEN: u8 = 120;

/// The opening of a row's directory name; eight drawn letters follow it.
const PREFIX: &str = "kestrike-start-form-";
const LETTERS: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";
/// How many names are drawn for a row's directory while each is taken.
const DRAWS: usize = 64;
/// How many of the last lines of Cargo's standard error a build that fails with no compiler error
/// shows on the tool's.
const SHOWN: usize = 40;

/// What a row's judgment gives: a pass, or the row's lines without its name, with whether one of
/// them names an error in a laid file.
enum Outcome {
    Compiles,
    Lines { broken: bool, lines: Vec<String> },
}

fn no_verdict(cause: impl std::fmt::Display) -> Outcome {
    Outcome::Lines {
        broken: false,
        lines: vec![format!("no verdict: {cause}")],
    }
}

fn unread(path: &Path, error: &io::Error) -> String {
    format!("{}: {:?}", path.display(), error.kind())
}

/// `git` returns the standard output of `git -C at args` in `children`.
fn git<S: AsRef<OsStr>>(children: &Environ, at: &Path, args: &[S]) -> Result<String, String> {
    let mut words = vec![OsStr::new("-C"), at.as_os_str()];
    words.extend(args.iter().map(AsRef::as_ref));
    crate::git::git(children, &words).map_err(|error| error.to_string())
}

/// A row's directory under the scratch directory and the start tree inside it.
struct Scratch {
    directory: PathBuf,
    tree: PathBuf,
}

impl Scratch {
    /// `made` makes a directory of mode 0700 under `parent` at a drawn name.
    fn made(parent: &Path) -> Result<Self, String> {
        let source = Path::new("/dev/urandom");
        let mut random = File::open(source).map_err(|error| unread(source, &error))?;
        for _ in 0..DRAWS {
            let mut drawn = [0u8; 8];
            random
                .read_exact(&mut drawn)
                .map_err(|error| unread(source, &error))?;
            let letters = drawn.map(|byte| LETTERS[usize::from(byte) % LETTERS.len()]);
            let name = format!("{PREFIX}{}", String::from_utf8_lossy(&letters));
            let directory = parent.join(name);
            match DirBuilder::new().mode(0o700).create(&directory) {
                Ok(()) => {
                    let tree = directory.join("tree");
                    return Ok(Self { directory, tree });
                }
                Err(taken) if taken.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(unread(&directory, &error)),
            }
        }
        Err(format!("{} holds each drawn name", parent.display()))
    }

    /// `removed` removes the worktree, where one stands, through Git, and then the directory.
    ///
    /// # Errors
    ///
    /// `TREE stays: WORDS`, with Git's refusal of the removal or the directory with the error's
    /// kind.
    fn removed(&self, top: &Path, children: &Environ) -> Result<(), String> {
        let stays = |words: String| format!("{} stays: {words}", self.tree.display());
        let mut refusal = None;
        if fs::symlink_metadata(&self.tree).is_ok() {
            let remove = [
                OsStr::new("worktree"),
                OsStr::new("remove"),
                OsStr::new("--force"),
                OsStr::new("--force"),
                self.tree.as_os_str(),
            ];
            refusal = git(children, top, &remove).err();
        }
        match fs::remove_dir_all(&self.directory) {
            Err(error) => Err(stays(unread(&self.directory, &error))),
            Ok(()) => refusal.map_or(Ok(()), |words| Err(stays(words))),
        }
    }
}

/// `ahead` makes the refusals that stand ahead of every row and returns `HEAD`'s commit and the
/// scratch directory.
///
/// # Errors
///
/// The refusals of `environment::refused` and `environment::supported`; `TOP is no checkout's
/// root`; Git's refusal of a `HEAD` that names no commit; and the sentence of `scratch_refusal`
/// for a scratch directory that it refuses.
fn ahead(run: &Run<'_>, children: &Environ) -> Result<(String, PathBuf), String> {
    refused(run.caller, children)?;
    supported(children)?;
    let root = git(children, run.top, &["rev-parse", "--show-toplevel"]);
    let rooted = root.is_ok_and(|root| {
        let named = Path::new(root.strip_suffix('\n').unwrap_or(&root));
        fs::canonicalize(run.top).is_ok_and(|top| top == named)
    });
    if !rooted {
        return Err(format!("{} is no checkout's root", run.top.display()));
    }
    let head = git(
        children,
        run.top,
        &["rev-parse", "--verify", "HEAD^{commit}"],
    )?;
    let scratch = get(children, "TMPDIR").cloned();
    if let Some(sentence) = scratch_refusal(scratch.clone(), "run") {
        return Err(sentence);
    }
    let scratch = scratch.filter(|named| !named.is_empty());
    Ok((
        head.trim_end().to_owned(),
        PathBuf::from(scratch.unwrap_or_else(|| "/tmp".into())),
    ))
}

/// `uncommitted` returns the first path that Git's status of the checkout names under a path the
/// row reads from `HEAD`: a laid path, the lock for a row that takes `HEAD`'s, and the directory
/// of the install's digest script. A file Git does not track counts, so the row is judged on
/// `HEAD`'s blobs alone or not at all.
fn uncommitted(run: &Run<'_>, row: &Row<'_>, children: &Environ) -> Result<Option<String>, String> {
    let mut read = vec!["status", "--porcelain", "--untracked-files=all", "-z", "--"];
    read.extend(row.overlay.laid);
    if row.lock == Lock::Head {
        read.push("Cargo.lock");
    }
    let script = row
        .install
        .as_ref()
        .map(|install| Path::new(install.script));
    let beside = script.and_then(Path::parent).and_then(Path::to_str);
    read.extend(beside);
    let status = git(children, run.top, &read)?;
    let first = status.split_terminator('\0').next();
    Ok(first.map(|entry| entry.get(3..).unwrap_or(entry).to_owned()))
}

/// `waited` waits for the build's supervisor. At a recorded signal it sends the supervisor SIGTERM
/// once, which stops the build's process group, and waits for the supervisor's end.
fn waited(supervisor: &mut Child, interrupt: &Interrupt) -> io::Result<ExitStatus> {
    let unbounded = Duration::from_secs(u64::from(u32::MAX));
    if let Some(ended) = exited_within(supervisor, unbounded, Some(interrupt))? {
        return Ok(ended);
    }
    if let Ok(process) = libc::pid_t::try_from(supervisor.id()) {
        // SAFETY: `kill` takes a process id and a signal number and touches no memory. The child
        // is not reaped, so the id names the supervisor.
        unsafe { libc::kill(process, libc::SIGTERM) };
    }
    supervisor.wait()
}

/// `compiled` builds the library's test target of the row's package in the start tree, at the
/// check depth, under the supervisor and the run's limit, and reads Cargo's messages. Cargo's
/// standard output goes to `messages.json` and its standard error to `cargo.log`, both in the
/// row's directory.
fn compiled(
    run: &Run<'_>,
    row: &Row<'_>,
    place: &Scratch,
    children: &Environ,
    said: &mut dyn Write,
) -> Outcome {
    let [messages, log] = ["messages.json", "cargo.log"].map(|name| place.directory.join(name));
    let opened = File::create(&messages).and_then(|taken| Ok((taken, File::create(&log)?)));
    let (taken, kept) = match opened {
        Ok(files) => files,
        Err(error) => return no_verdict(unread(&place.directory, &error)),
    };
    let mut build = children.clone();
    set(
        &mut build,
        "CARGO_TARGET_DIR",
        place.tree.join("target").into(),
    );
    let started = spawned_hooked(run.image, &build, Overlong::Refused, &mut |supervisor| {
        supervisor.arg(run.top);
        supervisor.args([lane_supervise::NAME, "--drain", run.limit]);
        supervisor.args(["cargo", "check", "--locked", "-p", row.package]);
        supervisor.args(["--lib", "--profile", "test", "--message-format=json"]);
        supervisor.current_dir(&place.tree).stdin(Stdio::null());
        supervisor
            .stdout(taken.try_clone()?)
            .stderr(kept.try_clone()?);
        ended_with_parent(supervisor);
        Ok(())
    });
    drop((taken, kept));
    let ended = started.and_then(|mut supervisor| waited(&mut supervisor, run.interrupt));
    let read = fs::read(&messages).unwrap_or_default();
    let found = faults(row, &String::from_utf8_lossy(&read));
    if found.is_empty() {
        return match ended {
            Ok(ended) if ended.success() => Outcome::Compiles,
            Ok(ended) if ended.code() == Some(i32::from(lane_supervise::TIMED_OUT)) => {
                no_verdict(format!("the build passed its limit of {}", run.limit))
            }
            Ok(ended) => {
                let shown = fs::read(&log).unwrap_or_default();
                let shown = String::from_utf8_lossy(&shown);
                let lines: Vec<&str> = shown.lines().collect();
                let last = lines[lines.len().saturating_sub(SHOWN)..].join("\n");
                // The row's line follows whether or not standard error took Cargo's lines.
                let _ = writeln!(said, "{last}");
                no_verdict(format!(
                    "the build failed with no compiler error, Cargo's exit {}",
                    exit_code(ended)
                ))
            }
            Err(error) => no_verdict(format!("the build's supervisor: {:?}", error.kind())),
        };
    }
    let mut broken = false;
    let lines = found.iter().map(|fault| match &fault.place {
        Place::Laid(file, line) => {
            broken = true;
            format!("{file}:{line}: {}", fault.text)
        }
        Place::Outside(file, line) => format!(
            "no verdict: an error outside the laid files: {file}:{line}: {}",
            fault.text
        ),
        Place::Nowhere => format!("no verdict: an error with no place: {}", fault.text),
    });
    let lines = lines.collect();
    Outcome::Lines { broken, lines }
}

/// `built` lays the row's overlay of `head` into the row's directory, readies the install's
/// record and the lock, and compiles. A recorded signal ends it ahead of its next step.
fn built(
    run: &Run<'_>,
    row: &Row<'_>,
    head: &str,
    place: &Scratch,
    children: &Environ,
    said: &mut dyn Write,
) -> Outcome {
    if let Err(words) = laid(row.overlay, run.top, head, &place.tree, children) {
        return no_verdict(format!("the lay failed: {words}"));
    }
    if let Some(install) = &row.install {
        match install::taken(install, [run.top, &place.tree], children) {
            Err(cause) => return no_verdict(cause),
            Ok(notices) => {
                for notice in notices {
                    // A notice that standard error refuses changes no verdict.
                    let _ = writeln!(said, "{}: {notice}", row.name);
                }
            }
        }
    }
    if row.lock == Lock::Head
        && let Err(cause) = lock::adapted(run.top, head, &place.tree, children)
    {
        return no_verdict(cause);
    }
    if run.interrupt.recorded().is_some() {
        return no_verdict("a signal ended the row");
    }
    compiled(run, row, place, children, said)
}

/// `judged` judges one row and returns its outcome with the refusal of a directory that stays.
fn judged(
    run: &Run<'_>,
    row: &Row<'_>,
    at: (&str, &Path),
    children: &Environ,
    said: &mut dyn Write,
) -> (Outcome, Option<String>) {
    let (head, scratch) = at;
    let start = row.overlay.start;
    let held = git(
        children,
        run.top,
        &["cat-file", "-e", &format!("{start}^{{commit}}")],
    );
    if held.is_err() {
        let absent = format!("the start commit {start} is not in this checkout");
        return (no_verdict(absent), None);
    }
    match uncommitted(run, row, children) {
        Ok(None) => {}
        Ok(Some(path)) => {
            return (
                no_verdict(format!("{path} is changed and not committed")),
                None,
            );
        }
        Err(words) => return (no_verdict(words), None),
    }
    let place = match Scratch::made(scratch) {
        Ok(place) => place,
        Err(words) => return (no_verdict(words), None),
    };
    let outcome = built(run, row, head, &place, children, said);
    (outcome, place.removed(run.top, children).err())
}

/// `checked` judges each row of `run` and returns the tool's exit. It writes one line a row on
/// `out`, or one line for each error of a row, and each notice on `said`.
///
/// The exit is 0 where every row compiles; [`BROKEN`] where a row has an error in a laid file;
/// else [`NO_VERDICT`] where a row got no verdict, where a refusal stands ahead of every row or
/// where a row's directory stays; 128 plus the signal's number behind a recorded signal, with the
/// rows' directories removed and the row it ended unprinted; and [`UNWRITTEN`] where `out` took no
/// line, behind one line on `said` that names it.
pub(super) fn checked(run: &Run<'_>, out: &mut dyn Write, said: &mut dyn Write) -> u8 {
    let children = children(run.caller);
    let mut unwritten = false;
    let mut line = |text: String| unwritten |= writeln!(out, "{text}").is_err();
    let mut exit = 0;
    match ahead(run, &children) {
        Err(words) => {
            line(format!("{NAME}: no verdict: {words}"));
            exit = NO_VERDICT;
        }
        Ok((head, scratch)) => {
            for row in run.rows {
                let (outcome, stays) = match run.interrupt.recorded() {
                    Some(_) => (Outcome::Compiles, None),
                    None => judged(run, row, (&head, &scratch), &children, said),
                };
                if let Some(words) = stays {
                    // The exit says that a directory stays where standard error takes no line.
                    let _ = writeln!(said, "{NAME}: {words}");
                    if exit == 0 {
                        exit = NO_VERDICT;
                    }
                }
                if let Some(signal) = run.interrupt.recorded() {
                    let _ = writeln!(said, "{NAME}: signal {signal}");
                    return lane_supervise::by_signal(signal);
                }
                match outcome {
                    Outcome::Compiles => {
                        line(format!("{}: compiles over {}", row.name, row.overlay.start));
                    }
                    Outcome::Lines { broken, lines } => {
                        lines
                            .into_iter()
                            .for_each(|text| line(format!("{}: {text}", row.name)));
                        exit = match (broken, exit) {
                            (true, _) | (false, BROKEN) => BROKEN,
                            (false, _) => NO_VERDICT,
                        };
                    }
                }
            }
        }
    }
    if unwritten {
        let _ = writeln!(said, "{NAME}: standard output takes no line");
        return UNWRITTEN;
    }
    exit
}
