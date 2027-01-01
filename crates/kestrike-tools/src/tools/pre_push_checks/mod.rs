//! `pre-push-checks` runs the checks a push needs against the commits being pushed.
//!
//! The pre-push hook starts it as `pre-push-checks REMOTE` with Git's ref lines on standard input. It
//! takes its first argument as the name of the remote the push goes to and ignores later ones. Before it
//! reads standard input it refuses a scratch directory, `TMPDIR` or `/tmp`, that a user other than its
//! real user and root owns, or where the group or other users can write it or a directory its path is
//! reached through while that directory has no sticky bit, or whose path passes through a link that such a
//! user owns in a directory its group or other users can write. It then reads
//! standard input whole, decodes it as UTF-8 with each other byte kept as a surrogate, and splits it into
//! lines, and refuses the input before any Git read where a line's local or remote field is no full
//! object id. [`Plan`] decides each line's checks, scans, guarded records and sent commits; the tool then
//! runs the weakened-test scan of each range through [`scan_range`], with standard error as its report
//! stream, the comparison of the range's workload rows with their files through [`workload_rows::stale`],
//! the research-artifact scan of each sent commit through [`research_artifacts::scan`], with
//! standard error as both of its streams, the chaos record guard, and each tip's checks in a worktree of
//! the tip that the run adds and removes. The tool prints every failure as `pre-push: failed: <failure>`
//! at the end.
//! Where the plan names a base for a tip's admission, `--base` and that commit follow the admission's words.
//! Pre-push timing lines use `pre-push: <tip>: <command>: <n> s`.
//!
//! A ref line that pushes a commit sends each commit its tip reaches that no bound reaches. The line's
//! remote commit is a bound in every clone where it is the comparison base. In a clone where
//! `git remote get-url origin` prints a URL of this repository's host and path, the one other bound is
//! the object of `refs/remotes/origin/main`, which the tool takes from the line of that full name in
//! the listing of `git for-each-ref`. In every other clone the other bounds are the destination's
//! remote-tracking refs, which record the clone's last fetch or push of each branch and can be stale.
//! The tool compares the URL
//! with the `repository` value of the crate's manifest, the scheme, a user part, one trailing slash and
//! a trailing `.git` set aside. A URL names a place under the schemes `https`, `http`, `ssh`, `git`,
//! `git+ssh` and `ssh+git`, where its host ends at the first `/` with no `?` or `#` ahead of it, or
//! with no scheme as `user@host:path`, where no `/` stands ahead of the first `:`; the host holds ASCII
//! letters, digits, `.`, `-`, `:`, `[` and `]` alone. The tool compares the host case-insensitively and
//! the path byte for byte.
//! A clone of this repository whose URL names the host with a port or a trailing dot, or the path in
//! another case, uses the bounds for a clone
//! of another repository until `git remote set-url origin` gives it the manifest's spelling. That test
//! reads the clone's configuration and no network, so it shows
//! where the clone records `origin` to point. Where no bound names a commit, none given or none that
//! `git rev-list --max-count=1` answers with a commit, a tip with a parent is refused with exit 2 and
//! `pre-push: <tip>: its history was not scanned: this clone knows no commit that the destination holds;
//! <remedy>`, and a tip without one is scanned alone, by the id the line gives. The remedy is to fetch
//! `main` from `origin` in a clone of this repository; in another clone to fetch the destination with
//! pruning where the clone lists it as a remote whose name selects refs, and otherwise to push by such
//! a remote's name. A push that sends more than [`crate::hook::SENT_LIMIT`] commits over its
//! ref lines, each commit counted once, is refused at the line that passes the count, with exit 2 and
//! `pre-push: <tip>: the push sends <count> commits that the destination is not known to hold, above
//! the bound of 200 commits; push the range in parts, or <fetch>`, where the fetch is of `main` from
//! `origin` in a clone of this repository and of the destination with pruning in another. Either refusal ends the push before any scan or check, and
//! the later ref lines are not planned. Each id gets one scan, in first-seen order across ref lines.
//! Before each scan, the tool prints `pre-push: <id, 12>: tool.sh scan-research-artifacts`, and any
//! nonzero scan exit code is the failure `scripts/tool.sh scan-research-artifacts --head <id>`.
//!
//! Exit 0 passes; 1 is a failed check or a failed step of the tool's own, a scratch directory whose
//! status cannot be read, a Git start error with a raw OS error code and a
//! failed read or write of the batch read's Git child among them, named by a `pre-push-checks: ` line, or
//! for Git that cannot start for the worktree's removal by the line `pre-push: could not remove worktree
//! <tree>: git: <error>`; a guarded chaos record that is missing or not JSON is a failure listed at the
//! end with the failed checks. 2 is every other refusal before the checks, named by a `pre-push: ` line:
//! a scratch directory that another user can reach by ownership, a write bit or a link, a malformed ref
//! line, a ref line whose sent commits no bound limits or that takes the push past that count, a
//! Git read that exits nonzero (subject to the presence-test, `git cat-file blob` and `git merge-base`
//! rules below, and to the rule above for `git remote get-url origin`), Git output
//! that is not UTF-8, a tree entry or a raw diff record of a form Git's manual does not give,
//! and a `git worktree add` that exits nonzero, which exits 1
//! where Git cannot start for the removal; 2 is also signal handlers that cannot be installed and a
//! checkout's top that cannot be made absolute, each named by a `pre-push-checks: ` line.
//! The presence test of a line's remote commit, `git cat-file -e`, reads a nonzero exit as a commit
//! this clone lacks. The tool then compares the
//! line against the tip's merge base with `origin/main`. The tool reads the Verus inventory and the
//! links registry with `git cat-file blob` and changed Rust files with a batch read. If
//! `git cat-file blob` exits nonzero or the batch returns no bytes for a file,
//! the tool lists the file's entry in that commit's tree with `git ls-tree`: a path with no entry and a
//! submodule's entry read as an absent file, and so does a tree at the path of a Rust file. With a
//! tree at the inventory's or the registry's path the tool selects that file's check on a nonempty
//! diff. Both reads print by an entry's object id, so a submodule's entry whose id names a blob of
//! this clone reads as that blob. A listed blob that `git cat-file blob` fails to
//! print is the refusal with that
//! command, and a listing that exits nonzero is the refusal with its own command, as it is where the
//! tool asks whether a tip holds a row's file. The tool warns if `git worktree remove` exits nonzero.
//! It removes nothing of a worktree that holds a directory of another file system, at whose name
//! another entry stands than the directory it made, or that it cannot read to tell, and warns that the
//! worktree stays. Neither warning changes the exit.
//! The tool
//! asks for the merge base of `refs/remotes/origin/main` and a tip where `git for-each-ref` lists a ref
//! under that name, which matches by prefix, and names the remote-tracking ref in full, so a local
//! branch or tag named `origin/main` decides nothing. Where the listing holds a line equal to the full
//! name, a `git merge-base` that exits 1 with no output names no base; where it holds none, each answer
//! of `git merge-base`, a commit or that exit 1, is a refusal with exit 2. 120 is a
//! failed write to standard error; 101 a panic in either scan; and
//! `128 + n` the first signal `n` that [`cancel`] records, regardless of its inherited disposition. The
//! tool checks the signal record after reading the scratch directory's status, after reading standard
//! input, after each Git read of a ref line's plan and
//! of the guard, through the plan's probe, after each scan, after each line it prints, and while a check or
//! `git worktree add` runs. After a Git read or scan returns, the tool honors the recorded signal
//! regardless of the result and starts no further read, scan or check, and it then prints only a failed
//! worktree removal, a check or `git worktree add` whose stop the tool reports as failed, with the line
//! naming its retained worktree, a row's leader whose reap failed, and a row lock the tool failed to
//! release. The tool reports a failed stop when SIGKILL or the subsequent wait fails, or when the tool
//! fails to observe a row's `cargo` exit within ten seconds of sending it SIGKILL.
//! The tool also checks the signal record after validating each ref line's form and before reporting a
//! refusal for that line.
//!
//! The tool makes a worktree's directory only under a scratch path that resolves to a directory, and
//! exits 1 if the scratch path's metadata lookup fails or reports a type other than directory.
//!
//! The tool catches SIGXFSZ through [`catch_file_size_signal`] before it starts a thread or a child.
//! When the soft file size limit keeps a write from transferring any byte, the write returns `EFBIG`.
//! Each Git child and each check starts with SIGXFSZ at its default action, which `execve` restores.
//! Where that handler cannot be installed, the tool tries to block SIGXFSZ in its one thread through
//! [`block_file_size_signal`] and writes its diagnostic. With the signal blocked it exits 2, or 120
//! where the write fails; where the block fails as well, the write runs under the action and the mask
//! SIGXFSZ had at the tool's start.
//!
//! The research-artifact scan asks its caller for three dispositions, and the tool sets each before its
//! first child starts: SIGXFSZ caught, by [`catch_file_size_signal`] in [`entered`]; SIGPIPE ignored,
//! as Rust's start-up sets it before `main`; and SIGCHLD at its default, which keeps each ended child's
//! status until its wait and which [`cancel`]'s installation sets. The tool waits only on the children
//! it starts itself, so the scan alone reaps the scan's Git children. A write of the scan's lines that
//! fails, past the file size limit or to a pipe with no reader, is the scan's code 120 and one failed
//! check.

mod cancel;
mod clock;
mod devices;
mod lock;
mod piped;
mod place;
mod selected;
mod workload_rows;
mod worktree;

#[cfg(all(test, target_os = "linux"))]
pub(crate) use cancel::tests::serial as unsignalled;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use devices::tests::unread;
#[cfg(target_os = "linux")]
pub(crate) use devices::{Made, Stray, Worktree, strayed};
#[cfg(target_os = "linux")]
pub(crate) use worktree::{filesystem as held_on_procfs, scratch_refusal, statx};

use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::thread;
use std::time::Duration;

use crate::git::GitError;
use crate::hook::{Failure, Plan, argument, short};
use crate::research_artifacts;
use crate::stream::{SLICE, Unbuffered, block_file_size_signal, catch_file_size_signal, writable};
use crate::text::Text;
use crate::tools::scan_weakened_tests::scan_range;

pub const NAME: &str = "pre-push-checks";

/// A failed write to standard error.
const STREAM_FAILED: u8 = 120;

const REFUSED_PAUSE: Duration = Duration::from_millis(20);

/// The exit code of a push that ends, with everything it prints already written.
type Exit = u8;

/// `run` installs the signal record, then runs the push's checks and returns the exit code.
/// `run` installs the signal record only after [`catch_file_size_signal`] succeeds.
///
/// `run` is meant to run once, in a process of its own, whether a caller names it or reaches it through
/// the tool table: it replaces the handlers of SIGXFSZ, SIGINT, SIGTERM, SIGHUP and SIGQUIT and
/// SIGCHLD's disposition and changes the calling thread's signal mask. These changes persist after
/// `run` returns, and the first signal it records stays recorded for the life of the process. Where
/// the installation fails, some changes can persist: the calling thread can retain a mask that blocks
/// SIGINT, SIGTERM, SIGHUP and SIGQUIT.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    entered(top, args, catch_file_size_signal)
}

/// `entered` is [`run`] with `catch` as the step that installs the SIGXFSZ handler. Where `catch`
/// fails, `entered` returns the exit code of [`uncaught`] ahead of the signal record's installation,
/// the read of standard input and every Git start.
pub(crate) fn entered(top: &Path, args: &[OsString], catch: fn() -> io::Result<()>) -> u8 {
    if let Err(error) = catch() {
        return uncaught(&error);
    }
    if let Err(error) = cancel::install() {
        return fail(&unhandled(&error), 2);
    }
    let destination = args.first().map_or(OsStr::new(""), OsString::as_os_str);
    let top = match std::path::absolute(top) {
        Ok(top) => top,
        Err(error) => {
            return fail(
                &format!("{NAME}: the checkout's top {}: {error}", shown(top)),
                2,
            );
        }
    };
    push(&top, destination).unwrap_or_else(|code| code)
}

fn unhandled(error: &io::Error) -> String {
    format!("{NAME}: the signal handlers: {error}")
}

/// When [`catch_file_size_signal`] fails with `error`, `uncaught` blocks SIGXFSZ in the calling thread
/// through [`block_file_size_signal`], then writes the diagnostic of [`unhandled`] to standard error
/// through [`fail`]. If the signal record holds signal `n` when the write returns, `uncaught` returns
/// `128 + n`; otherwise it returns 2 on success or 120 on write failure. If the block fails as well,
/// the write runs under the action SIGXFSZ had at the tool's start.
fn uncaught(error: &io::Error) -> u8 {
    let _ = block_file_size_signal();
    fail(&unhandled(error), 2)
}

/// `say` writes `line` and a line feed to standard error; a failed write is exit 120. It writes the line
/// in slices of at most [`SLICE`] bytes, each cut at a character's edge, and before each slice it waits
/// until standard error can take a write, reading the signal record while it waits, so a recorded signal
/// ends the wait with its exit code and the rest of the line is not written. A stream that another writer
/// fills between the poll and the write can still hold a slice's write until its reader drains it.
fn say(line: &str) -> Result<(), Exit> {
    said(io::stderr().as_fd(), &format!("{line}\n"))
}

/// `said` is [`say`] on `stream`, writing `text` as it stands.
fn said(stream: BorrowedFd<'_>, text: &str) -> Result<(), Exit> {
    let mut rest = text;
    while !rest.is_empty() {
        let mut end = rest.len().min(SLICE);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        let (slice, after) = rest.split_at(end);
        let mut unwritten = slice.as_bytes();
        while !unwritten.is_empty() {
            writable(stream, cancel::check)?;
            match Unbuffered(stream).write(unwritten) {
                Ok(wrote) if wrote > 0 => unwritten = &unwritten[wrote..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    cancel::check()?;
                    thread::sleep(REFUSED_PAUSE);
                }
                Ok(_) | Err(_) => return Err(STREAM_FAILED),
            }
        }
        rest = after;
    }
    Ok(())
}

fn shown(path: &Path) -> Text {
    Text::from_os(path.as_os_str())
}

/// `fail` writes `line` to standard error and returns `code`, or 120 where the write fails. A signal
/// recorded by the time the write returns outranks both: `fail` then returns its `128 + n`, the write
/// done or not.
fn fail(line: &str, code: Exit) -> Exit {
    failed(say(line), code)
}

/// `failed` is the exit code behind a failure line whose write gave `written`: `code`, or the
/// write's own code where it failed, and the `128 + n` of a signal recorded by now ahead of both.
fn failed(written: Result<(), Exit>, code: Exit) -> Exit {
    match cancel::check() {
        Err(signal) => signal,
        Ok(()) => written.map_or_else(|failed| failed, |()| code),
    }
}

/// `refused` ends the push on `failure`.
/// For a recorded signal, `refused` returns the signal's exit code and prints nothing.
/// For a Git start error with a raw OS error code or a batch-child I/O error, `refused` passes `pre-push-checks: <failure>` and status 1 to `fail`.
/// For every other failure, `refused` passes `pre-push: <failure>` and status 2 to `fail`.
fn refused(failure: &Failure) -> Exit {
    match failure {
        Failure::Cancelled(code) => *code,
        Failure::Git(GitError::Start(error)) if error.raw_os_error().is_some() => {
            fail(&format!("{NAME}: {failure}"), 1)
        }
        Failure::Git(GitError::Io(_)) => fail(&format!("{NAME}: {failure}"), 1),
        _ => fail(&format!("pre-push: {failure}"), 2),
    }
}

/// `formed` checks the form of each line of `lines` in order and calls `probe` behind each line's
/// check, ahead of that line's refusal. It returns [`Failure::Cancelled`] with the exit code of the
/// first `probe` that reports a recorded signal, or the [`Failure::Malformed`] of the first
/// malformed line whose `probe` reports none.
fn formed(lines: &[Text], mut probe: impl FnMut() -> Result<(), Exit>) -> Result<(), Failure> {
    for line in lines {
        let checked = Plan::object_ids(&argument(line));
        probe().map_err(Failure::Cancelled)?;
        checked?;
    }
    Ok(())
}

/// `push` checks the scratch directory, reads the ref lines from standard input, checks the form of every
/// line, plans them, and runs the scans, the guard and the checks
/// in that order. It returns the exit code, through `Err` where the push ends early.
/// A recorded signal takes precedence over the refusal of a malformed ref line.
fn push(top: &Path, destination: &OsStr) -> Result<Exit, Exit> {
    let mut input = Vec::new();
    worktree::scratch()?;
    let read = io::stdin().lock().read_to_end(&mut input);
    cancel::check()?;
    if let Err(error) = read {
        return Err(fail(&format!("{NAME}: standard input: {error}"), 1));
    }
    let lines = Text::from_os(OsStr::from_bytes(&input)).splitlines();
    drop(input);
    formed(&lines, cancel::check).map_err(|failure| refused(&failure))?;
    let started = Plan::new(destination, cancel::check);
    cancel::check()?;
    let mut plan = started.map_err(|failure| refused(&failure))?;
    for line in &lines {
        let mut noted = Ok(());
        let planned = plan.line(&argument(line), |skipped| {
            noted = say(&format!("pre-push: {skipped}"));
        });
        cancel::check()?;
        noted?;
        planned.map_err(|failure| refused(&failure))?;
    }
    let environ = plan.environ();
    let mut failures = Vec::new();
    let mut recording = false;
    for (base, tip) in plan.scans() {
        let said = say(&format!(
            "pre-push: {}: tool.sh scan-weakened-tests --base {}",
            short(tip),
            short(base)
        ));
        cancel::check()?;
        said?;
        let code = scan_range(
            environ,
            &argument(base),
            &argument(tip),
            io::stderr().as_fd(),
        );
        cancel::check()?;
        if code != 0 {
            failures.push(format!(
                "scripts/tool.sh scan-weakened-tests --base {base} --head {tip}"
            ));
        }
        let rows = workload_rows::stale(environ, &base.to_string(), &tip.to_string());
        cancel::check()?;
        match rows {
            Ok(rows) => {
                let listed = rows.held.iter().map(|row| ("stale at a base too", row));
                let unknown = rows.unknown.iter();
                let unknown =
                    unknown.map(|refusal| ("a commit of main lists unknown rows", refusal));
                for (what, line) in unknown.chain(listed) {
                    let said = say(&format!("pre-push: {}: {what}: {line}", short(tip)));
                    cancel::check()?;
                    said?;
                }
                recording |= !rows.fresh.is_empty();
                failures.extend(rows.fresh);
            }
            Err(reason) => failures.push(reason),
        }
    }
    let stderr = io::stderr();
    for commit in plan.sent() {
        let said = say(&format!(
            "pre-push: {}: tool.sh scan-research-artifacts",
            short(commit)
        ));
        cancel::check()?;
        said?;
        let code =
            research_artifacts::scan(environ, &argument(commit), stderr.as_fd(), stderr.as_fd());
        cancel::check()?;
        if code != 0 {
            failures.push(format!(
                "scripts/tool.sh scan-research-artifacts --head {commit}"
            ));
        }
    }
    let guarded = plan.guard();
    cancel::check()?;
    failures.extend(guarded.map_err(|failure| refused(&failure))?);
    for (tip, checks) in plan.checks() {
        failures.extend(worktree::run_checks(&plan, top, tip, &checks)?);
    }
    for failure in &failures {
        let said = say(&format!("pre-push: failed: {failure}"));
        cancel::check()?;
        said?;
    }
    if recording {
        let said = say(&format!("pre-push: {}", workload_rows::RECORDING));
        cancel::check()?;
        said?;
    }
    Ok(u8::from(!failures.is_empty()))
}
