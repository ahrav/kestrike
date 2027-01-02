//! The check, step for step. [`checked`] makes the refusals that stand ahead of every row: of the
//! caller's environment and of a Git older than the children's settings need, as the tool
//! `baseline-executor` makes them, of a top that is no checkout's root, and of a scratch directory
//! that is no absolute path, that holds a brace, that another user could exchange, or below which
//! another user could configure the build. It then judges each row in turn. A row whose start commit the
//! checkout lacks, or with a change under a path the row reads that is not committed or that an
//! index mark hides, gets no
//! verdict ahead of any write. Every other row gets a directory of its own under the scratch
//! directory, with the start tree inside it, laid by `overlay::laid` from `HEAD`'s blobs; then the
//! refusal of a configured build target of another platform than the host's; then the
//! install's digest in the scratch tree's record, the lock where the start commit tracks none, and
//! two passes of `cargo check` over the package's library test target under the supervisor, the
//! first with the test profile's debug assertions on and the second, behind a first that compiled,
//! with them off, as the measured release build compiles. A pass compiles where its build ends
//! well, names no error and shows that it compiled the overlay ([`shown`]), and where its
//! control build ([`controlled`]) then fails by the marker's error of the mode that the pass
//! asked for. What the build shows: Cargo's one closing
//! line, the artifact line of the row's own unit, whose profile states the debug assertions
//! the pass asked for, and the unit's record, which holds a rule for the `.rmeta` file that
//! line names and names the exchanged file and each other laid source file but those
//! the row states as read by no build of its start form, and none of those. The laid source
//! files are one set for both passes, listed once behind the lay ([`listed`]). A build that ends
//! well and lacks one of them
//! gives the row no verdict. The JSON messages of the first pass
//! that does not compile give the row's lines.
//!
//! The directory goes on every way out of a row but one: the worktree by `git worktree remove`, then the
//! directory with the build's files and its target directory. Where the supervisor's end does not
//! confirm the build's stop, by its exit 125, by a signal that ended it or by a wait that failed
//! behind its start, the removal is made all the same and the tree is then named on standard
//! error, since a process of the build can still run and write there. A recorded SIGINT, SIGTERM
//! or SIGHUP ends the build through the supervisor, which takes SIGTERM and stops its process
//! group, and
//! then takes the same way out. The tool looks for the supervisor's end for [`STOP`] behind that
//! SIGTERM. A supervisor that has not ended by then, and one the signal could not be sent to, is
//! the one way out on which the directory stays: the tool sends the supervisor no SIGKILL, since
//! the build runs in a session of its own and would go on with nothing to stop it, removes
//! nothing, and names the tree on standard error. The supervisor starts with SIGTERM at its
//! default action, so a tool that was started with that signal ignored still stops its build.
//! The kernel sends the supervisor SIGTERM when the tool's process
//! ends, so a SIGKILL of the tool while the build runs reaches the supervisor as that signal, and
//! the directory then stays. The delivery confirms no stop: a supervisor that did not end the
//! build at the tool's own SIGTERM is sent the same signal again. The tool reads the record of
//! signals behind the lay and behind each step ahead of the build, the listing of the laid
//! source files, the reads of the Cargo
//! configuration and of the host, the install's reads and the lock, and starts nothing further
//! behind a signal. A child of such a step, the listing's Git, a read of Cargo's, a digest script, a query of the
//! install or `cargo
//! metadata`, is waited for under the record: a signal ends it by SIGKILL, and the tool reaps it
//! ahead of the removal; a process that child started is not waited for. The lay's Git calls,
//! and the Git read of `HEAD`'s lock, run to their end. Ahead of the build a SIGKILL of the tool
//! leaves the directory and the worktree, a Git of the lay, which runs to its end, and the child
//! of the step in hand, which nothing stops: `cargo metadata` can wait on a registry for minutes
//! and write `Cargo.lock` in the tree that stays.
//!
//! The check takes no refusal of a Cargo configuration file outside the start tree: it publishes
//! no executable, so it holds no flag of one, and it reads the operator's own configuration as it
//! stands, but for one value: a `build.target` that names another platform than the host's own
//! gives the row no verdict. Three settings it makes itself, as the
//! cell's recipe does for its builds: the target directory, the intermediate build directory and
//! the lock's path of each Cargo start of a row
//! name places inside the row's start tree, so no configuration moves the build's files out of the
//! directory that is removed or hands Cargo another lock than the one the tool compared. What
//! another user could configure is refused ahead of every row: Cargo and rustup read their
//! configuration from each directory above the start tree, so the scratch directory is held to
//! `ownership::foreign_toolchain_paths`, the rule the crate's other worktree runners hold their
//! roots to. The rule says what stood when it read; it holds out no later change of a mode, and
//! it admits a directory of root's that no group and no other user can write.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::Duration;

use super::NAME;
use super::install;
use super::lock;
use super::messages::{Fault, Named, Place, Written, failed, faults, sources, unit};
use super::table::{Lock, Row};
use crate::environ::{Environ, get, set};
use crate::json::Value;
use crate::orderings::built::BOUND;
use crate::ownership::{Opened, foreign_toolchain_paths, open_regular};
use crate::process::{
    Interrupt, Interrupted, Overlong, captured_within, exit_code, exited_within, spawned_hooked,
};
use crate::temp_dir::make_temp_dir;
use crate::text::escaped;
use crate::tools::baseline_executor::compiled::ended_with_parent;
use crate::tools::baseline_executor::environment::{children, refused, supported};
use crate::tools::baseline_executor::overlay::laid;
use crate::tools::cargo_config;
use crate::tools::lane_supervise;
use crate::tools::pre_push_checks::scratch_refusal;

/// What one run of the tool is given.
pub(super) struct Run<'a> {
    pub(super) rows: &'a [Row<'a>],
    /// The top level of the checkout whose `HEAD` is laid.
    pub(super) top: &'a Path,
    /// The environment the tool was started in.
    pub(super) caller: &'a Environ,
    /// The executable image that the build's supervisor and the install's queries are started
    /// from.
    pub(super) image: &'a OsStr,
    /// The limit of one pass of a row's build, in the supervisor's form.
    pub(super) limit: &'a str,
    /// The record of the signals the tool handles.
    pub(super) interrupt: &'a Interrupt,
    /// How long the tool looks for a supervisor's end behind the SIGTERM it sends it.
    pub(super) stop: Duration,
}

/// The limit of one pass of a row's build, several times what a cold build of a row takes on a
/// host of few processors: a pass that passes it is stopped and gets no verdict. A row makes two
/// passes, each under this limit.
pub(super) const LIMIT: &str = "30m";

/// How long the tool looks for a supervisor's end behind its SIGTERM: the supervisor's grace for
/// the build's process group, its reap behind the SIGKILL that follows, and 5 seconds.
pub(super) const STOP: Duration =
    Duration::from_secs(lane_supervise::GRACE.as_secs() + lane_supervise::REAP.as_secs() + 5);

/// The exit for a row with an error in a laid file.
pub(super) const BROKEN: u8 = 1;
/// The exit for a run in which a row got no verdict and none is broken.
pub(super) const NO_VERDICT: u8 = 3;
/// The exit for a run whose standard output took no line.
pub(super) const UNWRITTEN: u8 = 120;

/// The opening of a row's directory name; eight drawn letters follow it.
const PREFIX: &str = "kestrike-start-form-";
/// How many of the last lines of Cargo's standard error a build that fails with no compiler error
/// shows on the tool's.
const SHOWN: usize = 40;

/// What a row's judgment gives: a pass, with what its last build showed of the row's laid source
/// files, or the row's lines without its name, with whether one of them names an error in a laid
/// file.
enum Outcome {
    Compiles(Laid),
    Lines { broken: bool, lines: Vec<String> },
}

/// What a pass that compiled shows of the row's laid source files, the `.rs` files below its
/// laid paths in the start tree.
#[derive(Default)]
struct Laid {
    /// How many of them the record of the row's unit names: the build read each.
    read: usize,
    /// How many of them the row states as read by no build of its start form.
    unread: usize,
    /// The `.rmeta` file that the pass's artifact line names.
    metadata: PathBuf,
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

/// `whole` is [`git`] for a read that counts only where Git said nothing beside its answer, by
/// [`answered`].
fn whole(children: &Environ, at: &Path, args: &[&str]) -> Result<String, String> {
    let mut words = vec![OsStr::new("-C"), at.as_os_str()];
    words.extend(args.iter().map(OsStr::new));
    let ran = crate::git::output(children, &words).map_err(|error| error.to_string())?;
    answered(&words, args, ran)
}

/// `answered` returns the standard output of the Git that was started with `words`, whose words
/// behind its directory are `args`, where Git said nothing beside its answer: a Git that
/// succeeds and writes on its standard error has warned, as of a directory it could not open,
/// and what it printed is then not the whole of what it was asked for.
///
/// # Errors
///
/// Git's words for a status other than 0 and for any text on its standard error, and `git ARGS
/// printed no UTF-8`.
fn answered(words: &[&OsStr], args: &[&str], ran: Output) -> Result<String, String> {
    if !ran.status.success() || !ran.stderr.is_empty() {
        return Err(crate::git::failed(words, &ran.stderr).to_string());
    }
    String::from_utf8(ran.stdout)
        .map_err(|_| format!("{} printed no UTF-8", crate::git::label(args)))
}

/// A row's directory under the scratch directory and the start tree inside it.
struct RowTree {
    directory: PathBuf,
    tree: PathBuf,
}

impl RowTree {
    /// `made` makes a directory of mode 0700 under `parent` at a drawn name.
    fn made(parent: &Path) -> Result<Self, String> {
        let directory = make_temp_dir(PREFIX, parent).map_err(|error| error.to_string())?;
        let tree = directory.join("tree");
        Ok(Self { directory, tree })
    }

    /// `removed` removes the worktree, where one stands, through Git, and then the directory.
    ///
    /// # Errors
    ///
    /// `TREE stays: DIRECTORY: KIND` for a directory that could not be removed, with the error's
    /// kind; and, for a directory that is removed behind a removal of the worktree that Git did
    /// not confirm, by a refusal or by a Git that did not start, `TREE is removed, but Git did not
    /// confirm the removal of its worktree, so Git's record of the worktree may remain: WORDS`,
    /// with Git's words escaped onto one line. The function reads no record of Git's, so the
    /// second text says of that record only that it may remain.
    fn removed(&self, top: &Path, children: &Environ) -> Result<(), String> {
        let tree = self.tree.display();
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
        match (fs::remove_dir_all(&self.directory), refusal) {
            (Err(error), _) => Err(format!("{tree} stays: {}", unread(&self.directory, &error))),
            (Ok(()), None) => Ok(()),
            (Ok(()), Some(words)) => Err(format!(
                "{tree} is removed, but Git did not confirm the removal of its worktree, so \
                 Git's record of the worktree may remain: {}",
                escaped(&words)
            )),
        }
    }
}

/// `ahead` makes the refusals that stand ahead of every row and returns `HEAD`'s commit and the
/// scratch directory, by its resolved path, which is the one the rows are made under. The
/// scratch directory is the one the children's `TMPDIR` names: the caller's, and `/tmp` where
/// the caller's is unset or empty.
///
/// # Errors
///
/// The refusals of `environment::refused` and `environment::supported`; `TOP is no checkout's
/// root`; Git's refusal of a `HEAD` that names no commit; `TMPDIR, PATH, is no absolute path`,
/// since Git would make the worktree against the checkout's top and the tool its files against
/// its working directory; for a scratch directory that resolves, and for the first entry that
/// `foreign_toolchain_paths` names, `another user owns or can write ENTRY, and so can configure
/// Cargo or rustup for the build; set TMPDIR to a directory that only you can write, below
/// directories that only you can write`, which holds for a plain `/tmp`; the sentence of
/// `scratch_refusal` for a scratch directory that it refuses; the path and the error's kind for
/// one that does not resolve; and `the scratch directory PATH holds a brace, which Cargo reads as
/// a template`. The fence's refusal stands ahead of the scratch rule's, whose advice for a
/// directory that others can write names the sticky bit, which the fence does not admit: a
/// directory the fence admits gives the scratch rule no such directory to advise on.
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
    let named = get(children, "TMPDIR").cloned().unwrap_or_default();
    if !Path::new(&named).is_absolute() {
        return Err(format!(
            "TMPDIR, {}, is no absolute path",
            Path::new(&named).display()
        ));
    }
    let resolved = fs::canonicalize(&named);
    if let Ok(scratch) = &resolved {
        let foreign = foreign_toolchain_paths(scratch).map_err(|error| error.to_string())?;
        if let Some(entry) = foreign.first() {
            return Err(format!(
                "another user owns or can write {}, and so can configure Cargo or rustup for \
                 the build; set TMPDIR to a directory that only you can write, below \
                 directories that only you can write",
                entry.display()
            ));
        }
    }
    if let Some(sentence) = scratch_refusal(Some(named.clone()), "run") {
        return Err(sentence);
    }
    let scratch = resolved.map_err(|error| unread(Path::new(&named), &error))?;
    if scratch.to_string_lossy().contains(['{', '}']) {
        return Err(format!(
            "the scratch directory {} holds a brace, which Cargo reads as a template",
            scratch.display()
        ));
    }
    Ok((head.trim_end().to_owned(), scratch))
}

/// `uncommitted` returns the cause for which the row is not judged on `HEAD`'s blobs, read over
/// the paths the row takes from `HEAD`: a laid path, the lock for a row that takes `HEAD`'s, and
/// the directory of the install's digest script. The first path that Git's status names there
/// gives `PATH is changed and not committed`, a file Git does not track and no ignore rule covers
/// among them. The first entry of the index there that carries a mark, assume-unchanged or
/// skip-worktree, gives `PATH carries an index mark, so its working file is not compared`: the
/// status passes over a change of such a file. Both reads refuse a Git that warned beside its
/// answer, by [`whole`].
fn uncommitted(run: &Run<'_>, row: &Row<'_>, children: &Environ) -> Result<Option<String>, String> {
    let mut paths: Vec<&str> = row.overlay.laid.to_vec();
    if row.lock == Lock::Head {
        paths.push("Cargo.lock");
    }
    let script = row
        .install
        .as_ref()
        .map(|install| Path::new(install.script));
    let beside = script.and_then(Path::parent).and_then(Path::to_str);
    paths.extend(beside);
    let read = ["status", "--porcelain", "--untracked-files=all", "-z", "--"];
    let status = whole(children, run.top, &[&read[..], &paths[..]].concat())?;
    if let Some(entry) = status.split_terminator('\0').next() {
        let path = entry.get(3..).unwrap_or(entry);
        return Ok(Some(format!("{path} is changed and not committed")));
    }
    let read = ["ls-files", "-v", "-z", "--"];
    let listed = whole(children, run.top, &[&read[..], &paths[..]].concat())?;
    let marked = listed
        .split_terminator('\0')
        .find(|entry| !entry.starts_with("H "));
    Ok(marked.map(|entry| {
        let path = entry.get(2..).unwrap_or(entry);
        format!("{path} carries an index mark, so its working file is not compared")
    }))
}

/// What the tool's wait for a supervisor gave.
enum Waited {
    /// The supervisor's end, or the error of the wait for it.
    Ended(io::Result<ExitStatus>),
    /// The supervisor still runs behind the tool's SIGTERM, or took none: the cause, by
    /// [`unanswered`].
    Running(String),
}

/// `unanswered` words why the supervisor `process` still runs behind a recorded signal: it did
/// not end within `bound` of the SIGTERM that was sent, or the send failed, each by words of its
/// own, so a failed send never reads as a bound that ran out.
pub(super) fn unanswered(process: u32, sent: &io::Result<()>, bound: Duration) -> String {
    match sent {
        Ok(()) => format!(
            "its supervisor, process {process}, did not end within {} s of SIGTERM",
            bound.as_secs_f64()
        ),
        Err(error) => format!(
            "its supervisor, process {process}, was sent no SIGTERM: {:?}",
            error.kind()
        ),
    }
}

/// `waited` waits for the build's supervisor. At a recorded signal it sends the supervisor SIGTERM
/// once, which stops the build's process group, and looks for the supervisor's end for `bound`;
/// the record does not cut that second wait short. A supervisor that has not ended by then, and
/// one the signal could not be sent to, is left as it stands and returned as
/// [`Waited::Running`]: the tool sends it no SIGKILL, since the build runs in a session of its
/// own and would go on with nothing to stop it. The send goes
/// by the supervisor's process id, which names the supervisor for as long as nothing has reaped
/// it: the caller is the supervisor's one waiter from its start to this function's return, with
/// no other thread and no handler of SIGCHLD that waits for a child.
fn waited(supervisor: &mut Child, interrupt: &Interrupt, bound: Duration) -> Waited {
    let unbounded = Duration::from_secs(u64::from(u32::MAX));
    match exited_within(supervisor, unbounded, Some(interrupt)) {
        Ok(None) => {}
        Ok(Some(ended)) => return Waited::Ended(Ok(ended)),
        Err(error) => return Waited::Ended(Err(error)),
    }
    let process = supervisor.id();
    let sent = match libc::pid_t::try_from(process) {
        // SAFETY: `kill` takes a process id and a signal number and touches no memory. The last
        // poll found the child running and this function's caller is its one waiter, so the id
        // names the supervisor.
        Ok(id) => match unsafe { libc::kill(id, libc::SIGTERM) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        },
        Err(_) => Err(io::Error::from(io::ErrorKind::InvalidInput)),
    };
    if sent.is_ok() {
        match exited_within(supervisor, bound, None) {
            Ok(None) => {}
            Ok(Some(ended)) => return Waited::Ended(Ok(ended)),
            Err(error) => return Waited::Ended(Err(error)),
        }
    }
    Waited::Running(unanswered(process, &sent, bound))
}

/// `stopped_by_sigterm` starts the process of `command` with SIGTERM at its default action. A
/// tool that was started with SIGTERM ignored hands that on to each child, and a supervisor that
/// inherits it installs no handler for the signal: it would take neither the tool's stop nor the
/// SIGTERM the kernel sends it at the tool's end.
fn stopped_by_sigterm(command: &mut Command) {
    // SAFETY: the hook runs in the forked child before `exec` and calls `signal`, which is
    // async-signal-safe and touches no memory of this process.
    unsafe {
        command.pre_exec(|| {
            if libc::signal(libc::SIGTERM, libc::SIG_DFL) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// What a row's build leaves open of its stop, for [`judged`].
struct Unstopped {
    /// Why the stop is not confirmed: the words of [`unconfirmed`] or of [`unanswered`].
    words: String,
    /// Whether the row's directory stays: the supervisor still runs, so the build it supervises
    /// can still write there, and the tool removes nothing.
    stays: bool,
}

/// `unconfirmed` reads the supervisor's end for whether the build's processes have stopped. The
/// outer result is the supervisor's start and the inner one the wait for it. A supervisor that did
/// not start ran no build, and one that exits with another code than [`lane_supervise::UNREAD`]
/// has cleared the build's process group ahead of its exit. Behind each other end a process of
/// the build can still run, and the function returns the words for that end: `the supervisor's
/// exit 125`, `signal N ended the supervisor`, and `the supervisor's wait failed: KIND` for a wait
/// that failed behind a start.
pub(super) fn unconfirmed(ended: &io::Result<io::Result<ExitStatus>>) -> Option<String> {
    match ended {
        Err(_) => None,
        Ok(Err(error)) => Some(format!("the supervisor's wait failed: {:?}", error.kind())),
        Ok(Ok(ended)) => match (ended.code(), ended.signal()) {
            (Some(code), _) if code == i32::from(lane_supervise::UNREAD) => {
                Some(format!("the supervisor's exit {code}"))
            }
            (None, Some(signal)) => Some(format!("signal {signal} ended the supervisor")),
            _ => None,
        },
    }
}

/// One pass of a row's build: whether the test profile's debug assertions are on, the names of
/// the two files in the row's directory that take Cargo's messages and its standard error, and
/// the names of the two that take them for the pass's control build.
struct Pass {
    assertions: bool,
    messages: &'static str,
    log: &'static str,
    control: [&'static str; 2],
}

/// The two passes of a row's build, in their order. The first states the debug assertions as on,
/// so that a profile of the caller's Cargo configuration cannot turn them off; the second turns
/// them off, as the measured release build compiles. A setting for the package itself stands
/// above the profile's, and then the row gets no verdict: by the unit's artifact line, which
/// states the other mode, ahead of the control build ([`controlled`]), which shows the mode the
/// compiler ran in.
const PASSES: [Pass; 2] = [
    Pass {
        assertions: true,
        messages: "messages.json",
        log: "cargo.log",
        control: ["messages.control.json", "cargo.control.log"],
    },
    Pass {
        assertions: false,
        messages: "messages.unasserted.json",
        log: "cargo.unasserted.log",
        control: [
            "messages.unasserted.control.json",
            "cargo.unasserted.control.log",
        ],
    },
];

/// What the lay left of a row, read once behind it and ahead of every build, so a build that
/// takes a laid file away, makes a `.rs` file there or writes the exchanged file does not change
/// what both passes are held to.
struct Lay {
    /// The row's laid source files, as [`listed`] gave them.
    files: Vec<String>,
    /// The exchanged form: the one laid file that stands in the start tree under the name of
    /// `HEAD`'s form and holds the start form's bytes.
    form: PathBuf,
    /// The bytes the lay wrote there.
    bytes: Vec<u8>,
}

/// `compiled` makes the two passes of [`PASSES`] over the row's start tree and returns the
/// row's outcome: the row compiles where both passes do, each by what its build shows
/// ([`shown`]) and by its control build ([`controlled`]), and the first pass that does not gives
/// the row its lines. The second pass starts only behind a first one that compiled, and behind a
/// read of the record of signals: a signal recorded by then ends the row. A line that names an
/// item compiled under debug assertions alone passes the first and fails the second, as it fails
/// the release build. Both passes are held to `lay`, what [`built`] read behind the lay, and the
/// second to another `.rmeta` file than the first one's artifact line named. `stop` is the one
/// [`pass`] takes.
fn compiled(
    run: &Run<'_>,
    row: &Row<'_>,
    place: &RowTree,
    (cargo, lay): (&Environ, &Lay),
    said: &mut dyn Write,
    stop: &mut Option<Unstopped>,
) -> Outcome {
    let [first, second] = &PASSES;
    let outcome = pass((first, None), run, row, place, (cargo, lay), said, stop);
    let Outcome::Compiles(laid) = &outcome else {
        return outcome;
    };
    if run.interrupt.recorded().is_some() {
        return no_verdict("a signal ended the row");
    }
    let earlier = Some(laid.metadata.as_path());
    pass((second, earlier), run, row, place, (cargo, lay), said, stop)
}

/// `listed` returns the row's laid source files, the `.rs` files below its laid paths in the
/// start tree at `tree`, in Git's order: the files there that the tree's Git does not track,
/// read in the environment `children`. The lay held each to `HEAD`'s blob. [`built`] asks once,
/// behind the lay and ahead of every build, so a build that takes a laid file away or makes a
/// `.rs` file there does not change the set that both passes are held to. The Git is waited for
/// under the tool's record of signals, by [`ended`]: a signal recorded in `interrupt` ends it.
///
/// # Errors
///
/// A Git that did not start or whose wait failed, by the error's words, and Git's refusal of
/// the listing, by [`answered`].
fn listed(
    row: &Row<'_>,
    tree: &Path,
    children: &Environ,
    interrupt: &Interrupt,
) -> Result<Vec<String>, String> {
    let untracked = ["ls-files", "--others", "-z", "--"];
    let args = [&untracked[..], row.overlay.laid].concat();
    let mut words = vec![OsStr::new("-C"), tree.as_os_str()];
    words.extend(args.iter().map(OsStr::new));
    let started = crate::git::git_spawned(children, |git| {
        git.args(&words).stdin(Stdio::null());
        git.stdout(Stdio::piped()).stderr(Stdio::piped());
        Ok(())
    });
    let ran = started.and_then(|git| ended(git, interrupt));
    let ran = ran.map_err(|error| crate::git::GitError::Start(error).to_string())?;
    let listing = answered(&words, &args, ran)?;
    let sources = listing
        .split_terminator('\0')
        .filter(|file| file.ends_with(".rs"));
    Ok(sources.map(str::to_owned).collect())
}

/// `recorded` returns the text of the unit's record at `record`. It opens the record as
/// `ownership::open_regular` opens a regular file, so it waits at no pipe, and reads it up to
/// [`BOUND`] bytes, the bound the orderings check has for such a file.
///
/// # Errors
///
/// `RECORD: KIND`, with the error's kind, for a record that is absent, that does not open or
/// read, or that is no UTF-8; `RECORD is no regular file`; and `RECORD holds more than N bytes`.
fn recorded(record: &Path) -> Result<String, String> {
    let kind = |kind: io::ErrorKind| unread(record, &io::Error::from(kind));
    let file = match open_regular(record) {
        Ok(Opened::File(file)) => file,
        Ok(Opened::Absent) => return Err(kind(io::ErrorKind::NotFound)),
        Ok(Opened::Other) => return Err(format!("{} is no regular file", record.display())),
        Err(error) => return Err(unread(record, error.error())),
    };
    let mut bytes = Vec::new();
    let read = file.take(BOUND + 1).read_to_end(&mut bytes);
    read.map_err(|error| unread(record, &error))?;
    if bytes.len() as u64 > BOUND {
        return Err(format!(
            "{} holds more than {BOUND} bytes",
            record.display()
        ));
    }
    String::from_utf8(bytes).map_err(|_| kind(io::ErrorKind::InvalidData))
}

/// `shown` holds a pass whose build ended well with no error to what shows that it compiled the
/// row's overlay, under a profile that states the debug assertions `which` asked for. A build can
/// end well and show less: one whose target compiles none of the
/// overlay's module, and one whose profile a Cargo configuration gave other debug assertions than
/// the pass stated, as a profile setting for the package itself does, which stands above the one
/// the pass gives. The pass goes on to its control build where Cargo's `messages` hold the one
/// closing line of the build, as their last message and with its success, and the one artifact
/// line of the row's own unit, the library test target of its package (`messages::unit`), where
/// that line's profile states the debug assertions of `which`, and where the unit's record shows
/// the overlay. The mode the compiler ran in, and that it compiled the exchanged file, are the
/// control build's to show ([`controlled`]).
///
/// The record is the dependency file the compiler wrote beside the unit's `.rmeta` file, and it
/// is read as the record of that file where three things hold. The `.rmeta` file that the line
/// names stands below the row's target directory ([`target_directory`]), by the name's members:
/// the name opens with that directory's, and each member behind them is a plain name, so a name
/// that leaves the directory by `..` is outside it. It is another file than `earlier`, the one
/// that the first pass's artifact line named: Cargo names the two passes' files apart, and a
/// second pass under the first one's name would be read by the first one's record. And the
/// record holds a rule whose output is that file, member for member. None of the three reads
/// the disk. The record is read by [`recorded`], which follows a link below the target
/// directory. That the record at a pass's name is of that pass, and of no older build, rests on
/// the two names: the tool compares no date.
///
/// The record then has to name the exchanged file at its path inside the start tree at `tree`,
/// and to agree with the row's list of unread files over `files`, the row's laid source files as
/// [`listed`] gave them behind the lay, one set for both passes. A name of the record counts for
/// a laid file where the file system reaches that file by it (`messages::sources`). Each entry
/// of the list
/// (`Row::unread`) has to be one of them, once. The record has to name each of them that the
/// list does not state, and none that it does, so a list that no longer fits the sources ends
/// the row in either direction. The function returns how many the build read and how many the
/// row states as unread, with the `.rmeta` file's name. Of a laid source file other than the
/// exchanged one the record says that the compiler read it, by a `mod` line or as text.
///
/// # Errors
///
/// The first of these that holds, as the cause of a row with no verdict: the errors of
/// `messages::unit`; `the pass asked for debug assertions ASKED, and the build compiled the
/// library test target at ROOT with them HAD`, with `on` or `off` for each and `unstated` for a
/// line that states none; `the artifact of the library test target at ROOT names no one .rmeta
/// file, so its record is not found`; `the artifact of the library test target at ROOT names
/// FILE, whose name does not open with lib, so its record is not found`; `the artifact of the
/// library test target at ROOT names
/// FILE, which is no absolute path below the row's target directory DIRECTORY, so its record is
/// not read`; `both passes' artifacts of the library test target at ROOT name FILE, so the
/// record there is not known as the second pass's own`; the errors of [`recorded`]; the
/// record's path and the words of `messages::sources` for one that is no dependency file of one
/// build; `the record RECORD holds no rule for the output FILE, so it does not show what the
/// build of the library test target at ROOT read`; `the record RECORD does not name FILE, so the
/// build of the library test target at ROOT did not read that laid file`, for the exchanged
/// file; for the first entry of the row's list that meets one, `the row states ENTRY as read by
/// no build of its start form, and the row lays no source file at that path` or `the row states
/// ENTRY more than once as read by no build of its start form`; and then, for the first laid
/// source file in the listing's order that meets one, the sentence that the record does not
/// name it, for a file off the row's list, or `the record RECORD names FILE, which the row
/// states as read by no build of its start form`, for one on it.
fn shown(
    (which, earlier): (&Pass, Option<&Path>),
    row: &Row<'_>,
    tree: &Path,
    files: &[String],
    messages: &str,
) -> Result<Laid, String> {
    let unit = unit(row, tree, messages)?;
    let target = format!("the library test target at {}", row.root);
    let worded = |assertions: Option<bool>| match assertions {
        Some(true) => "on",
        Some(false) => "off",
        None => "unstated",
    };
    if unit.assertions != Some(which.assertions) {
        return Err(format!(
            "the pass asked for debug assertions {}, and the build compiled {target} with them {}",
            worded(Some(which.assertions)),
            worded(unit.assertions)
        ));
    }
    let Written { metadata, record } = match unit.named {
        Named::One(written) => written,
        Named::Unprefixed(file) => {
            return Err(format!(
                "the artifact of {target} names {}, whose name does not open with lib, so its \
                 record is not found",
                file.display()
            ));
        }
        Named::Other => {
            return Err(format!(
                "the artifact of {target} names no one .rmeta file, so its record is not found"
            ));
        }
    };
    let directory = target_directory(tree);
    let below = metadata.strip_prefix(&directory).is_ok_and(|rest| {
        rest.components()
            .all(|member| matches!(member, Component::Normal(_)))
    });
    if !below {
        return Err(format!(
            "the artifact of {target} names {}, which is no absolute path below the row's \
             target directory {}, so its record is not read",
            metadata.display(),
            directory.display()
        ));
    }
    if earlier == Some(metadata.as_path()) {
        return Err(format!(
            "both passes' artifacts of {target} name {}, so the record there is not known as \
             the second pass's own",
            metadata.display()
        ));
    }
    let text = recorded(&record)?;
    let (outputs, read) =
        sources(tree, &text).map_err(|words| format!("{} {words}", record.display()))?;
    if !outputs.iter().any(|output| Path::new(output) == metadata) {
        return Err(format!(
            "the record {} holds no rule for the output {}, so it does not show what the build \
             of {target} read",
            record.display(),
            metadata.display()
        ));
    }
    let unnamed = |file: &str| {
        format!(
            "the record {} does not name {file}, so the build of {target} did not read that \
             laid file",
            record.display()
        )
    };
    let form = format!("{}/{}", row.overlay.module(), row.overlay.form[0]);
    if !read.contains(&form) {
        return Err(unnamed(&form));
    }
    for (at, entry) in row.unread.iter().enumerate() {
        if !files.iter().any(|file| file == entry) {
            return Err(format!(
                "the row states {entry} as read by no build of its start form, and the row lays \
                 no source file at that path"
            ));
        }
        if row.unread[..at].contains(entry) {
            return Err(format!(
                "the row states {entry} more than once as read by no build of its start form"
            ));
        }
    }
    let mut laid = Laid::default();
    for file in files {
        match (read.contains(file), row.unread.contains(&file.as_str())) {
            (true, false) => laid.read += 1,
            (false, true) => laid.unread += 1,
            (false, false) => return Err(unnamed(file)),
            (true, true) => {
                return Err(format!(
                    "the record {} names {file}, which the row states as read by no build of \
                     its start form",
                    record.display()
                ));
            }
        }
    }
    laid.metadata = metadata;
    Ok(laid)
}

/// What one build of a pass gave, where the tool has the supervisor's end and Cargo's messages.
struct Ran {
    /// The supervisor's exit, or the error of its start or of the wait for it.
    ended: io::Result<ExitStatus>,
    /// Whether the supervisor stopped the build at the run's limit.
    timed_out: bool,
    /// Cargo's messages, and the empty text behind a supervisor that gave no exit.
    read: String,
}

/// The line of a build that the supervisor stopped at the run's limit.
fn limit(run: &Run<'_>) -> String {
    format!("no verdict: the build passed its limit of {}", run.limit)
}

/// `worded` words one error of a build for a row's line, with whether it stands in a laid file:
/// `FILE:LINE: ERROR` for one that does, `an error outside the laid files: FILE:LINE: ERROR` and
/// `an error with no place: ERROR`.
fn worded(fault: &Fault) -> (bool, String) {
    let text = &fault.text;
    match &fault.place {
        Place::Laid(file, line) => (true, format!("{file}:{line}: {text}")),
        Place::Outside(file, line) => (
            false,
            format!("an error outside the laid files: {file}:{line}: {text}"),
        ),
        Place::Nowhere => (false, format!("an error with no place: {text}")),
    }
}

/// `unnamed` shows the last [`SHOWN`] lines of Cargo's standard error in `log` on `said` and
/// returns the words for a build that failed and named no compiler error, by Cargo's exit.
fn unnamed(ended: ExitStatus, log: &Path, said: &mut dyn Write) -> String {
    let shown = fs::read(log).unwrap_or_default();
    let shown = String::from_utf8_lossy(&shown);
    let lines: Vec<&str> = shown.lines().collect();
    let last = lines[lines.len().saturating_sub(SHOWN)..].join("\n");
    // The row's line follows whether or not standard error took Cargo's lines.
    let _ = writeln!(said, "{last}");
    format!(
        "failed with no compiler error, Cargo's exit {}",
        exit_code(ended)
    )
}

/// `ran` builds the library's test target of the row's package in the start tree, at the
/// check depth, under the supervisor and the run's limit, stating the test profile's debug
/// assertions as `which` has them, and reads Cargo's messages. Cargo's
/// standard output and its standard error go to the two files `names`, both in the
/// row's directory. `cargo` is the environment of [`pinned`]. A pass and its control build both
/// start here, so the control build's command, environment, directory, supervisor and limit are
/// the pass's own. Where the supervisor's end does not confirm the build's stop,
/// `stop` takes the words of [`unconfirmed`] for it.
///
/// # Errors
///
/// The outcome of a row that ends here, with no verdict: the row's directory and the error's
/// kind where a file of `names` is not made; `a signal ended the row` where the supervisor
/// still runs behind the tool's SIGTERM ([`Waited::Running`]), with that cause in `stop` and the
/// mark that the tree stays, and with no read of the build's files, which the build can still
/// write; and, for messages that do not read behind a supervisor that gave an exit, the
/// messages' path and the error's kind, whatever the supervisor's exit, and the limit's line
/// behind it at the limit: no row is judged on messages that were not read.
fn ran(
    (which, names): (&Pass, [&str; 2]),
    run: &Run<'_>,
    row: &Row<'_>,
    place: &RowTree,
    cargo: &Environ,
    stop: &mut Option<Unstopped>,
) -> Result<Ran, Outcome> {
    let [messages, log] = names.map(|name| place.directory.join(name));
    let assertions = format!("profile.test.debug-assertions={}", which.assertions);
    let opened = File::create(&messages).and_then(|taken| Ok((taken, File::create(&log)?)));
    let (taken, kept) = match opened {
        Ok(files) => files,
        Err(error) => return Err(no_verdict(unread(&place.directory, &error))),
    };
    let started = spawned_hooked(run.image, cargo, Overlong::Refused, &mut |supervisor| {
        supervisor.arg(run.top);
        supervisor.args([lane_supervise::NAME, "--drain", run.limit]);
        supervisor.args(["cargo", "check", "--locked", "-p", row.package]);
        supervisor.args(["--lib", "--profile", "test", "--message-format=json"]);
        supervisor.args(["--config", &assertions]);
        supervisor.current_dir(&place.tree).stdin(Stdio::null());
        supervisor
            .stdout(taken.try_clone()?)
            .stderr(kept.try_clone()?);
        ended_with_parent(supervisor);
        stopped_by_sigterm(supervisor);
        Ok(())
    });
    drop((taken, kept));
    let waited = started.map(|mut supervisor| waited(&mut supervisor, run.interrupt, run.stop));
    let ended = match waited {
        Ok(Waited::Running(words)) => {
            *stop = Some(Unstopped { words, stays: true });
            return Err(no_verdict("a signal ended the row"));
        }
        Ok(Waited::Ended(ended)) => Ok(ended),
        Err(error) => Err(error),
    };
    *stop = unconfirmed(&ended).map(|words| Unstopped {
        words,
        stays: false,
    });
    let ended = ended.and_then(|ended| ended);
    let timed_out =
        matches!(&ended, Ok(ended) if ended.code() == Some(i32::from(lane_supervise::TIMED_OUT)));
    let read = match (fs::read(&messages), &ended) {
        (Ok(read), _) => read,
        // A supervisor that gave no exit keeps its own line, and no message is judged for it.
        (Err(_), Err(_)) => Vec::new(),
        (Err(error), Ok(_)) => {
            let mut lines = vec![format!("no verdict: {}", unread(&messages, &error))];
            if timed_out {
                lines.push(limit(run));
            }
            return Err(Outcome::Lines {
                broken: false,
                lines,
            });
        }
    };
    Ok(Ran {
        ended,
        timed_out,
        read: String::from_utf8_lossy(&read).into_owned(),
    })
}

/// `pass` makes one pass of a row: a build by [`ran`], whose messages and standard error go to
/// the two files of `which`, and, behind a build that shows its compile, the pass's control
/// build. `lay` is what [`built`] read behind the lay, and `earlier` the `.rmeta` file that the
/// first pass's artifact line named, for the second. A build that ended well and named
/// no error is a pass that compiled only where [`shown`] finds what shows it and the control
/// build ([`controlled`]) then counts, and gets no verdict with those functions' words
/// otherwise. A build that the supervisor stopped
/// at its limit always gets the limit's line, behind each error the compiler had reported by then.
/// `stop` is the one [`ran`] takes.
fn pass(
    (which, earlier): (&Pass, Option<&Path>),
    run: &Run<'_>,
    row: &Row<'_>,
    place: &RowTree,
    (cargo, lay): (&Environ, &Lay),
    said: &mut dyn Write,
    stop: &mut Option<Unstopped>,
) -> Outcome {
    let names = [which.messages, which.log];
    let ran = match ran((which, names), run, row, place, cargo, stop) {
        Ok(ran) => ran,
        Err(outcome) => return outcome,
    };
    let found = faults(row, &place.tree, &ran.read);
    if found.is_empty() {
        return match ran.ended {
            Ok(ended) if ended.success() => {
                let shown = shown((which, earlier), row, &place.tree, &lay.files, &ran.read);
                let counted = shown.map_err(no_verdict).and_then(|laid| {
                    controlled(which, run, row, place, (cargo, lay), said, stop).map(|()| laid)
                });
                counted.map_or_else(|outcome| outcome, Outcome::Compiles)
            }
            Ok(_) if ran.timed_out => Outcome::Lines {
                broken: false,
                lines: vec![limit(run)],
            },
            Ok(ended) => {
                let log = place.directory.join(which.log);
                no_verdict(format!("the build {}", unnamed(ended, &log, said)))
            }
            Err(error) => no_verdict(format!("the build's supervisor: {:?}", error.kind())),
        };
    }
    let mut broken = false;
    let lines = found.iter().map(|fault| match worded(fault) {
        (true, line) => {
            broken = true;
            line
        }
        (false, line) => format!("no verdict: {line}"),
    });
    let mut lines: Vec<String> = lines.collect();
    if ran.timed_out {
        lines.push(limit(run));
    }
    Outcome::Lines { broken, lines }
}

/// The texts of the two errors of a control build's marker: the one a compiler gives that runs
/// with debug assertions, and the one of a compiler that runs without them.
const MARKED: [&str; 2] = [
    "start-form-overlays control: debug assertions on",
    "start-form-overlays control: debug assertions off",
];

/// `marker` returns what a control build appends to the exchanged form, and the lines at which
/// its two errors stand in a file that held `bytes` ahead of it: a `compile_error!` with the
/// first text of [`MARKED`] under `cfg(debug_assertions)`, and one with the second under
/// `cfg(not(debug_assertions))`. The marker opens with a line feed, so its first item starts a
/// line of its own whatever the last byte of the file is.
fn marker(bytes: &[u8]) -> (String, [u64; 2]) {
    let [on, off] = MARKED;
    let text = format!(
        "\n#[cfg(debug_assertions)]\ncompile_error!(\"{on}\");\n\
         #[cfg(not(debug_assertions))]\ncompile_error!(\"{off}\");\n"
    );
    let above = bytes.iter().filter(|byte| **byte == b'\n').count() as u64;
    (text, [above + 3, above + 5])
}

/// `controlled` makes the control build of the pass `which`, behind a build of that pass that
/// ended well and showed its compile ([`shown`]), and ahead of any word that the pass counts.
/// Such a build leaves two things open. Its record says that the compiler read the exchanged
/// form, and a source can take that file in as text. And its artifact line states the debug
/// assertions of the unit's profile, and a flag of the operator's Cargo configuration can set
/// the compiler's own behind the profile's. So the tool first holds the exchanged form to the
/// bytes that the lay wrote, since a build that wrote the file compiled other bytes than the
/// laid ones; it appends the marker of [`marker`] to
/// the exchanged form, in the start tree alone, and runs the pass's own command again by
/// [`ran`], with two message files of its own. The pass counts only where that build fails and
/// its messages (`messages::faults`) hold the marker's text of the mode that the pass asked
/// for, as an error of the row's own unit whose place is the exchanged form at that item's
/// line, do not hold the
/// other text, and end as the messages of one build that failed end (`messages::failed`), so
/// messages that are cut behind the marker's error count for nothing. Behind the build, on
/// each way out, the tool writes the bytes that the lay wrote
/// back to the exchanged form, reads the file and compares, ahead of any further build. It
/// writes no other file of the start tree and none of the checkout.
///
/// A signal recorded ahead of the control build ends the row with no build. A signal, the limit
/// and a stop that is not confirmed end the row in a control build as they do in a pass.
///
/// # Errors
///
/// The outcome of a row that ends here, each with no verdict and in this order: `a signal ended
/// the row`; the exchanged form's path and the error's kind for a file that does not read, and
/// `the exchanged form FORM does not hold the bytes that the lay wrote, behind the build of the
/// pass with debug assertions ASKED`; the exchanged form's path and the error's kind for a
/// marker that was not written;
/// the outcomes of [`ran`]; the exchanged form's path and the error's kind where its bytes are
/// not written back or not read, and `the exchanged form FORM does not hold the bytes that the
/// lay wrote, behind CONTROL`, with `CONTROL` as `the control build of the pass with debug
/// assertions ASKED`; `the stop of CONTROL is not confirmed: WORDS`, with the words that `stop`
/// took; the limit's line; `the build's supervisor: KIND`; `CONTROL ended well, so
/// the build read the exchanged form FORM and did not compile it`; `the pass asked for debug
/// assertions ASKED, and the compiler of its control build ran with them OTHER`; `CONTROL: WORDS`,
/// with the words of `messages::failed`, for messages that hold the marker's error and do not
/// end as one build that failed; `CONTROL failed by the marker's error of another unit than
/// the library test target at ROOT`, for the marker's error at its place under another target
/// than the row's library root; and, for a
/// build that failed without either text, `CONTROL failed without the marker's error: LINE`,
/// with the first error as [`worded`] words it, or `CONTROL failed with no compiler error,
/// Cargo's exit N` behind the last lines of Cargo's standard error.
fn controlled(
    which: &Pass,
    run: &Run<'_>,
    row: &Row<'_>,
    place: &RowTree,
    (cargo, lay): (&Environ, &Lay),
    said: &mut dyn Write,
    stop: &mut Option<Unstopped>,
) -> Result<(), Outcome> {
    if run.interrupt.recorded().is_some() {
        return Err(no_verdict("a signal ended the row"));
    }
    let asked = usize::from(!which.assertions);
    let mode = ["on", "off"];
    let control = format!(
        "the control build of the pass with debug assertions {}",
        mode[asked]
    );
    let module = row.overlay.module();
    let [form, start_form] = row.overlay.form.map(|name| format!("{module}/{name}"));
    let stood = fs::read(&lay.form).map_err(|error| no_verdict(unread(&lay.form, &error)))?;
    if stood != lay.bytes {
        return Err(no_verdict(format!(
            "the exchanged form {form} does not hold the bytes that the lay wrote, behind the \
             build of the pass with debug assertions {}",
            mode[asked]
        )));
    }
    let (marker, lines) = marker(&lay.bytes);
    let marked = fs::OpenOptions::new().append(true).open(&lay.form);
    let marked = marked.and_then(|mut form| form.write_all(marker.as_bytes()));
    let ran = marked
        .map_err(|error| no_verdict(unread(&lay.form, &error)))
        .and_then(|()| ran((which, which.control), run, row, place, cargo, stop));
    let restored = fs::write(&lay.form, &lay.bytes).and_then(|()| fs::read(&lay.form));
    let Ran {
        ended,
        timed_out,
        read,
    } = ran?;
    match restored {
        Err(error) => return Err(no_verdict(unread(&lay.form, &error))),
        Ok(stands) if stands != lay.bytes => {
            return Err(no_verdict(format!(
                "the exchanged form {form} does not hold the bytes that the lay wrote, behind \
                 {control}"
            )));
        }
        Ok(_) => {}
    }
    if let Some(unstopped) = stop {
        return Err(no_verdict(format!(
            "the stop of {control} is not confirmed: {}",
            unstopped.words
        )));
    }
    if timed_out {
        return Err(Outcome::Lines {
            broken: false,
            lines: vec![limit(run)],
        });
    }
    let ended =
        ended.map_err(|error| no_verdict(format!("the build's supervisor: {:?}", error.kind())))?;
    if ended.success() {
        return Err(no_verdict(format!(
            "{control} ended well, so the build read the exchanged form {form} and did not \
             compile it"
        )));
    }
    let found = faults(row, &place.tree, &read);
    let says = |mode: usize| format!("error: {}", MARKED[mode]);
    if found.iter().any(|fault| fault.text == says(1 - asked)) {
        return Err(no_verdict(format!(
            "the pass asked for debug assertions {}, and the compiler of its control build ran \
             with them {}",
            mode[asked],
            mode[1 - asked]
        )));
    }
    let marked = Fault {
        text: says(asked),
        place: Place::Laid(start_form, lines[asked]),
        own: true,
    };
    if found.contains(&marked) {
        return failed(&read).map_err(|words| no_verdict(format!("{control}: {words}")));
    }
    let foreign = Fault {
        own: false,
        ..marked
    };
    if found.contains(&foreign) {
        return Err(no_verdict(format!(
            "{control} failed by the marker's error of another unit than the library test \
             target at {}",
            row.root
        )));
    }
    Err(no_verdict(match found.first() {
        Some(fault) => format!(
            "{control} failed without the marker's error: {}",
            worded(fault).1
        ),
        None => {
            let log = place.directory.join(which.control[1]);
            format!("{control} {}", unnamed(ended, &log, said))
        }
    }))
}

/// The row's target directory, `target` inside its start tree at `tree`. [`pinned`] names it to
/// each Cargo start of the row, and [`shown`] holds the `.rmeta` file of an artifact line to a
/// name below it.
fn target_directory(tree: &Path) -> PathBuf {
    tree.join("target")
}

/// `pinned` is the environment of each Cargo start of a row, the reads of the configuration and
/// of the host among them: `children` with the target directory,
/// the intermediate build directory and the lock's path at places inside the row's start tree, as
/// the cell's recipe exports the three for its builds. A configuration of the host's that names
/// another place for one of them is so passed over, and the lock the tool compares is the lock
/// Cargo reads. Cargo reads the last two values as templates, which is why [`ahead`] refuses a
/// scratch directory that holds a brace.
fn pinned(children: &Environ, tree: &Path) -> Environ {
    let mut cargo = children.clone();
    let target = target_directory(tree);
    set(&mut cargo, "CARGO_TARGET_DIR", target.clone().into());
    set(&mut cargo, "CARGO_BUILD_BUILD_DIR", target.into());
    let lock = tree.join("Cargo.lock");
    set(&mut cargo, "CARGO_RESOLVER_LOCKFILE_PATH", lock.into());
    cargo
}

/// The text that names the host's own platform in a Cargo configuration, beside the host's triple.
const HOST_TUPLE: &str = "host-tuple";

/// `ended` waits for `child`, a child of a step ahead of the build whose output goes by pipes,
/// with the tool's record of signals and no limit of time. At a signal recorded in `interrupt`
/// the wait ends the child by SIGKILL and reaps it ahead of its return, so the tool removes the
/// row's directory behind the child's end; a process that the child started is not waited for.
///
/// # Errors
///
/// A read or a wait that failed, and an error of the kind `Interrupted` behind a recorded signal.
pub(super) fn ended(child: Child, interrupt: &Interrupt) -> io::Result<Output> {
    match captured_within(child, Duration::MAX, interrupt) {
        Ok(Ok(Some(output))) => Ok(output),
        // A capture with no limit gives up on no child.
        Ok(Ok(None)) => Err(io::Error::from(io::ErrorKind::TimedOut)),
        Ok(Err(error)) => Err(error),
        Err(Interrupted(_)) => Err(io::Error::from(io::ErrorKind::Interrupted)),
    }
}

/// `host` returns the host's own platform as the Cargo of the environment `cargo` names it in the
/// start tree at `tree`: the text behind `host: ` on the one line of `cargo -vV` that opens so,
/// read within [`cargo_config::LIMIT`] and under the tool's record of signals. A line that is no
/// UTF-8 is none.
///
/// # Errors
///
/// `the host's platform is not read: cargo -vV CAUSE`, with `CAUSE` one of `did not start: ERROR`,
/// `was not captured: ERROR`, `did not end within 60 seconds`, `was interrupted by signal N`,
/// `exited N`, `died with signal N`,
/// and `printed N lines that open with "host: "` for none or several.
fn host(cargo: &Environ, tree: &Path, interrupt: &Interrupt) -> Result<String, String> {
    let unread = |cause: String| format!("the host's platform is not read: cargo -vV {cause}");
    let started = crate::git::spawned(cargo, "cargo", |command| {
        command.arg("-vV").current_dir(tree).stdin(Stdio::null());
        command.stdout(Stdio::piped()).stderr(Stdio::null());
        Ok(())
    });
    let child = started.map_err(|error| unread(format!("did not start: {error}")))?;
    let limit = cargo_config::LIMIT;
    let output = match captured_within(child, limit, interrupt) {
        Ok(Ok(Some(output))) => output,
        Ok(Ok(None)) => {
            let late = format!("did not end within {} seconds", limit.as_secs());
            return Err(unread(late));
        }
        Ok(Err(error)) => return Err(unread(format!("was not captured: {error}"))),
        Err(stop) => return Err(unread(format!("was interrupted by signal {}", stop.0))),
    };
    match exit_code(output.status) {
        0 => {}
        code if code < 0 => {
            return Err(unread(format!("died with signal {}", code.unsigned_abs())));
        }
        code => return Err(unread(format!("exited {code}"))),
    }
    let hosts: Vec<&str> = output
        .stdout
        .split(|byte| *byte == b'\n')
        .filter_map(|line| std::str::from_utf8(line).ok()?.strip_prefix("host: "))
        .collect();
    match hosts.as_slice() {
        [host] => Ok((*host).to_owned()),
        _ => Err(unread(format!(
            "printed {} lines that open with \"host: \"",
            hosts.len()
        ))),
    }
}

/// `hosted` reads the Cargo configuration in effect in the start tree at `tree`, in the
/// environment `cargo` of the row's Cargo starts, and passes where it sets no `build.target` or
/// one that names the host's own platform alone: a text that is the host's triple, as [`host`]
/// returns it, or `host-tuple`, or a list that holds a member and whose members are each such a
/// text. The build names no target itself. The JSON form of the configuration leaves
/// out the environment; the tool refuses a `CARGO_BUILD_TARGET` of its caller ahead of every row
/// and sets none. The host is asked for only where a target is configured, and the tool reads no
/// target file: a path is another text than the host's triple. Both reads stand under the tool's
/// record of signals, `interrupt`: a signal recorded while one runs ends it.
///
/// # Errors
///
/// The sentence of `cargo_config::merged_under` for a configuration that does not read; the refusal of
/// [`host`]; `the Cargo configuration in effect for the start tree sets build.target to an empty
/// list, which names no platform, so Cargo compiles no unit`; and, for each other value that is
/// not the host's own, `the Cargo configuration in effect for the start tree sets build.target to
/// another platform than this host's, HOST`.
fn hosted(cargo: &Environ, tree: &Path, interrupt: &Interrupt) -> Result<(), String> {
    const SETS: &str = "the Cargo configuration in effect for the start tree sets build.target to";
    let limit = cargo_config::LIMIT;
    let config = cargo_config::merged_under(cargo, tree.as_os_str(), None, limit, interrupt)?;
    let target = match config.get("build") {
        Some(Value::Object(build)) => build.get("target"),
        _ => None,
    };
    let text = |value: &Value| match value {
        Value::String(text) => text.to_str().map(str::to_owned),
        _ => None,
    };
    let named: Vec<Option<String>> = match target {
        None => return Ok(()),
        Some(Value::Array(members)) => members.iter().map(text).collect(),
        Some(single) => vec![text(single)],
    };
    if named.is_empty() {
        return Err(format!(
            "{SETS} an empty list, which names no platform, so Cargo compiles no unit"
        ));
    }
    let host = host(cargo, tree, interrupt)?;
    let own = |name: &Option<String>| {
        name.as_deref()
            .is_some_and(|name| name == host || name == HOST_TUPLE)
    };
    match named.iter().all(own) {
        true => Ok(()),
        false => Err(format!("{SETS} another platform than this host's, {host}")),
    }
}

/// `built` lays the row's overlay of `head` into the row's directory, lists the laid source files
/// ([`listed`]) and reads the exchanged form's bytes as the lay wrote them, refuses a
/// configured build
/// target that is not the host's own ([`hosted`]), readies the install's record and the lock, and
/// compiles. It reads the record of signals behind the lay and behind each of those steps, and
/// starts nothing further behind a recorded signal: the row ends with no build. The lay's Git
/// calls run to their end; the listing's Git and each child of a later step are waited for under
/// the record, by [`ended`] and by [`hosted`]. `stop` is the one [`compiled`] takes.
fn built(
    run: &Run<'_>,
    row: &Row<'_>,
    head: &str,
    place: &RowTree,
    children: &Environ,
    said: &mut dyn Write,
    stop: &mut Option<Unstopped>,
) -> Outcome {
    let signalled = || run.interrupt.recorded().is_some();
    let ends = || no_verdict("a signal ended the row");
    if let Err(words) = laid(row.overlay, run.top, head, &place.tree, children) {
        return no_verdict(format!("the lay failed: {words}"));
    }
    if signalled() {
        return ends();
    }
    let files = match listed(row, &place.tree, children, run.interrupt) {
        Ok(files) => files,
        Err(words) => return no_verdict(words),
    };
    if signalled() {
        return ends();
    }
    let form = place.tree.join(row.overlay.module());
    let form = form.join(row.overlay.form[0]);
    let lay = match fs::read(&form) {
        Ok(bytes) => Lay { files, form, bytes },
        Err(error) => return no_verdict(unread(&form, &error)),
    };
    let cargo = pinned(children, &place.tree);
    if let Err(cause) = hosted(&cargo, &place.tree, run.interrupt) {
        return no_verdict(cause);
    }
    if signalled() {
        return ends();
    }
    if let Some(install) = &row.install {
        match install::taken(run, install, &place.tree, children) {
            Err(cause) => return no_verdict(cause),
            Ok(notices) => {
                for notice in notices {
                    // A notice that standard error refuses changes no verdict.
                    let _ = writeln!(said, "{}: {notice}", row.name);
                }
            }
        }
    }
    if signalled() {
        return ends();
    }
    if row.lock == Lock::Head
        && let Err(cause) = lock::adapted(run.top, head, &place.tree, &cargo, run.interrupt)
    {
        return no_verdict(cause);
    }
    if signalled() {
        return ends();
    }
    compiled(run, row, place, (&cargo, &lay), said, stop)
}

/// `judged` judges one row and returns its outcome with the one text for standard error on the
/// row's tree. The row's directory is removed on every way out but one: where the supervisor
/// still runs behind the tool's SIGTERM, so the build can still write there, the tool removes
/// nothing. The text
/// is the refusal of `RowTree::removed` for a removal that failed, `TREE stays: WORDS` for a
/// directory that stays and `TREE is removed, but Git did not confirm the removal of its
/// worktree, so Git's record of the worktree may remain: WORDS` for one that is gone behind a
/// removal of the worktree that Git did not confirm; `TREE: the build's stop is not confirmed
/// (WORDS), so a process of it can still run and write there` behind an end of the supervisor
/// that [`unconfirmed`] names; the removal's refusal with `; ` and the second's words behind
/// `TREE: ` where both hold; and `TREE stays: the build's stop is not confirmed (WORDS), so a
/// process of it can still run and write there` for the tree that the tool left, with the words
/// of [`unanswered`].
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
        Ok(Some(cause)) => return (no_verdict(cause), None),
        Err(words) => return (no_verdict(words), None),
    }
    let place = match RowTree::made(scratch) {
        Ok(place) => place,
        Err(words) => return (no_verdict(words), None),
    };
    let mut stop = None;
    let outcome = built(run, row, head, &place, children, said, &mut stop);
    let unstopped = |words: &str| {
        format!(
            "the build's stop is not confirmed ({words}), so a process of it can still run and \
             write there"
        )
    };
    let tree = place.tree.display();
    let named = match stop {
        Some(Unstopped { words, stays: true }) => {
            Some(format!("{tree} stays: {}", unstopped(&words)))
        }
        Some(Unstopped {
            words,
            stays: false,
        }) => Some(match place.removed(run.top, children) {
            Err(removal) => format!("{removal}; {}", unstopped(&words)),
            Ok(()) => format!("{tree}: {}", unstopped(&words)),
        }),
        None => place.removed(run.top, children).err(),
    };
    (outcome, named)
}

/// `checked` judges each row of `run` and returns the tool's exit. It writes one line a row on
/// `out`, or one line for each error of a row, each with its characters that are no printing ones
/// escaped, so a refusal of several lines stays one line; and each notice on `said`, with one line
/// for a row whose directory stays, whose directory is removed behind a removal of the worktree
/// that Git did not confirm, or whose build's stop is not confirmed.
///
/// The exit is 0 where every row compiles; [`BROKEN`] where a row has an error in a laid file;
/// else [`NO_VERDICT`] where a row got no verdict, where a refusal stands ahead of every row,
/// where a row's directory stays or where Git did not confirm the removal of a row's worktree;
/// 128 plus the signal's number behind a recorded signal, with the
/// directory of a row whose supervisor still runs left and named, each other of the
/// rows' directories removed and the row it ended unprinted; and [`UNWRITTEN`] where a write of a
/// line on `out` failed, behind one line on `said` that names it. The record of the signals is
/// read behind the reads ahead of every row, behind each row and once more ahead of the return,
/// and a signal recorded by one of those reads goes ahead of every other exit; one that arrives
/// behind the last read does not change the exit.
pub(super) fn checked(run: &Run<'_>, out: &mut dyn Write, said: &mut dyn Write) -> u8 {
    let children = children(run.caller);
    let mut unwritten = false;
    let mut line = |text: String| unwritten |= writeln!(out, "{}", escaped(&text)).is_err();
    let signalled = |said: &mut dyn Write| {
        let signal = run.interrupt.recorded()?;
        // The exit states the signal where standard error takes no line.
        let _ = writeln!(said, "{NAME}: signal {signal}");
        Some(lane_supervise::by_signal(signal))
    };
    let mut exit = 0;
    let ahead = ahead(run, &children);
    if let Some(code) = signalled(said) {
        return code;
    }
    match ahead {
        Err(words) => {
            line(format!("{NAME}: no verdict: {words}"));
            exit = NO_VERDICT;
        }
        Ok((head, scratch)) => {
            for row in run.rows {
                let (outcome, stays) = match run.interrupt.recorded() {
                    Some(_) => (Outcome::Compiles(Laid::default()), None),
                    None => judged(run, row, (&head, &scratch), &children, said),
                };
                if let Some(words) = stays {
                    // The exit says that a removal failed where standard error takes no line.
                    let _ = writeln!(said, "{NAME}: {words}");
                    if exit == 0 {
                        exit = NO_VERDICT;
                    }
                }
                if let Some(code) = signalled(said) {
                    return code;
                }
                match outcome {
                    Outcome::Compiles(laid) => {
                        line(format!(
                            "{}: compiles over {}: the build read {} laid source files, and the \
                             row states {} as unread",
                            row.name, row.overlay.start, laid.read, laid.unread
                        ));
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
    if let Some(code) = signalled(said) {
        return code;
    }
    if unwritten {
        let _ = writeln!(said, "{NAME}: standard output takes no line");
        return UNWRITTEN;
    }
    exit
}
