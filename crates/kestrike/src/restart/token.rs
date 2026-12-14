//! A single-use token file identifies the child test process.
//!
//! The parent creates the token in a directory of its own, writes its own process id into it, and
//! names that directory in the child's environment. A process removes the token, and so claims the
//! start, only where the token holds the id of that process's parent. A process that finds no token
//! it can claim runs the case's own rows.
//!
//! The parent writes its own ID before starting the child. If two children of the same parent
//! share the directory, the start belongs to whichever child removes the token first.
//!
//! The token holds a process id as the starter's PID namespace numbers it, and the party that
//! hands a child another run's path holds the starter's own authority.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

pub(crate) const TOKEN: &str = "started-again";

#[cfg(target_os = "linux")]
pub(crate) const DEEPEST: u32 = 8;

/// Creates the token file in `place` and writes this process's id into it. A child of this process
/// claims the start by removing the token. The token's mode is 0600 under every umask, so the
/// child can read it. Mode 0600 restricts the token's initial permissions to its owner.
///
/// # Panics
///
/// `expect_child` panics if `place` is relative: the child may resolve it from another directory.
/// On Linux, `expect_child` also panics when [`DEEPEST`] or more ancestors run the test executable.
/// `expect_child` panics if token creation fails, including when `place` already holds a token.
pub(crate) fn expect_child(place: &Path) {
    expect_child_behind(place, &|| {});
}

/// `expect_child_behind` calls `between` after creating the token and before setting its mode.
pub(crate) fn expect_child_behind(place: &Path, between: &dyn Fn()) {
    assert!(
        place.is_absolute(),
        "{} names a directory from the working directory",
        place.display()
    );
    #[cfg(target_os = "linux")]
    bound_the_chain();
    let token = place.join(TOKEN);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&token)
        .and_then(|mut file| {
            between();
            file.set_permissions(Permissions::from_mode(0o600))?;
            write!(file, "{}", std::process::id())
        })
        .unwrap_or_else(|error| panic!("{}: {error}", token.display()));
}

/// An existing token in `place` marks an unclaimed start. Removing the token claims that start.
pub(crate) fn unclaimed(place: &Path) -> bool {
    let token = place.join(TOKEN);
    match fs::symlink_metadata(&token) {
        Ok(_) => true,
        Err(error) if absent(&error) => false,
        Err(error) => panic!("{}: {error}", token.display()),
    }
}

pub(crate) fn absent(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

static ANSWERS: Mutex<BTreeMap<(bool, String), Option<PathBuf>>> = Mutex::new(BTreeMap::new());

pub(crate) fn answered(
    by_shell: bool,
    variable: &str,
    claim: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    let mut answers = ANSWERS.lock().unwrap_or_else(PoisonError::into_inner);
    let key = (by_shell, variable.to_owned());
    if let Some(answer) = answers.get(&key) {
        return answer.clone();
    }
    let answer = claim();
    answers.insert(key, answer.clone());
    answer
}

/// Returns the directory `variable` names when this process removed its parent's token from it.
/// On the first call for `variable`, `started_again` returns `None` if `variable` is unset or the
/// directory lacks a token matching the parent's ID.
/// The process caches its first result for each `variable`, including `None`.
///
/// # Panics
///
/// `started_again` panics where [`claimed_by`] does.
pub(crate) fn started_again(variable: &str) -> Option<PathBuf> {
    answered(false, variable, || claimed(std::env::var_os(variable)?))
}

pub(crate) fn claimed(place: OsString) -> Option<PathBuf> {
    claimed_by(place, std::os::unix::process::parent_id())
}

/// A relative `place` yields `None` and leaves the token untouched, and so does a token that holds
/// another id than `parent`, and a `parent` of 0, which a process reads where its parent stands
/// in another PID namespace. An absolute `place` yields `Some` only when this call removes from
/// it a token file that holds `parent`.
///
/// # Panics
///
/// For an absolute `place`, `claimed_by` panics where [`made_by`] does, and if `remove_file`
/// returns an error other than one `absent` recognizes.
pub(crate) fn claimed_by(place: OsString, parent: u32) -> Option<PathBuf> {
    let place = PathBuf::from(place);
    let token = place.join(TOKEN);
    let claims = place.is_absolute() && made_by(&token, parent) && parent != 0;
    (claims && removed(&token)).then_some(place)
}

/// Returns `true` where `token` is a regular file whose bytes are the decimal digits of
/// `starter` and nothing else. `O_NOFOLLOW` makes the open fail for a symbolic link at the token's
/// name, and `O_NONBLOCK` makes it return at once for a FIFO. The read takes at most one byte more
/// than the digits.
///
/// # Panics
///
/// `made_by` panics on any read error, if the open fails with an error other than one `absent`
/// recognizes, and if the opened entry is not a regular file.
fn made_by(token: &Path, starter: u32) -> bool {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(token);
    let file = match opened {
        Ok(file) => file,
        Err(error) if absent(&error) => return false,
        Err(error) => panic!("{} stands and cannot be read: {error}", token.display()),
    };
    let regular = file.metadata().is_ok_and(|found| found.is_file());
    assert!(
        regular,
        "{} stands and cannot be read: it is not a regular file",
        token.display()
    );
    let digits = starter.to_string();
    let most = u64::try_from(digits.len() + 1).expect("a length fits");
    let mut written = Vec::new();
    if let Err(error) = file.take(most).read_to_end(&mut written) {
        panic!("{} stands and cannot be read: {error}", token.display());
    }
    written == digits.as_bytes()
}

/// Returns `true` if the call removes `token` and `false` if `token` is absent.
pub(crate) fn removed(token: &Path) -> bool {
    match fs::remove_file(token) {
        Ok(()) => true,
        Err(error) if absent(&error) => false,
        Err(error) => panic!("{} stands and cannot be removed: {error}", token.display()),
    }
}

/// Ends a chain of starts in which each process misses its token and starts its case again.
///
/// # Panics
///
/// `bound_the_chain` panics where [`DEEPEST`] or more ancestors of this process run the test executable.
/// It also panics where [`starts_above`] does.
#[cfg(target_os = "linux")]
pub(crate) fn bound_the_chain() {
    let above = starts_above();
    assert!(
        above < DEEPEST,
        "{above} starts of the test executable stand above this one"
    );
}

/// Counts the ancestors of this process whose `/proc/<pid>/exe` names this process's executable.
/// Where an ancestor's `stat` record cannot be read or parsed, the count ends at that ancestor.
///
/// # Panics
///
/// `starts_above` panics where `/proc/self/exe` cannot be read as a link.
/// It also panics where `/proc/self/stat` cannot be read or gives no parent id.
#[cfg(target_os = "linux")]
pub(crate) fn starts_above() -> u32 {
    let own = fs::read_link("/proc/self/exe")
        .unwrap_or_else(|error| panic!("/proc/self/exe names no executable: {error}"));
    let mut parent = parent_of("self").expect("/proc/self/stat names this process's parent");
    let mut above = 0;
    while parent != 0 {
        if fs::read_link(format!("/proc/{parent}/exe")).is_ok_and(|exe| exe == own) {
            above += 1;
        }
        match parent_of(&parent.to_string()) {
            Some(next) => parent = next,
            None => break,
        }
    }
    above
}

#[cfg(target_os = "linux")]
pub(crate) fn parent_of(process: &str) -> Option<u32> {
    parent_in(&fs::read(format!("/proc/{process}/stat")).ok()?)
}

/// Returns the parent's id from a `/proc/<pid>/stat` line: the second field after the last `)`,
/// since the command name before it may hold spaces and parentheses.
#[cfg(target_os = "linux")]
pub(crate) fn parent_in(stat: &[u8]) -> Option<u32> {
    let close = stat.iter().rposition(|&byte| byte == b')')?;
    let fields = std::str::from_utf8(&stat[close + 1..]).ok()?;
    fields.split_ascii_whitespace().nth(1)?.parse().ok()
}
