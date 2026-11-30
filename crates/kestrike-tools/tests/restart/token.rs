//! A single-use token file identifies the child test process.
//!
//! The parent creates the token in a directory of its own and names that directory in the child's
//! environment. The child removes the token. A process that finds no token runs the case's own rows.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

pub(crate) const TOKEN: &str = "started-again";

#[cfg(target_os = "linux")]
pub(crate) const DEEPEST: u32 = 8;

/// Creates the token file in `place`. The child started next claims the start by removing it.
///
/// # Panics
///
/// `expect_child` panics if `place` is relative: the child may resolve it from another directory.
/// On Linux, `expect_child` also panics when [`DEEPEST`] or more ancestors run the test executable.
/// `expect_child` panics if token creation fails, including when `place` already holds a token.
pub(crate) fn expect_child(place: &Path) {
    assert!(
        place.is_absolute(),
        "{} names a directory from the working directory",
        place.display()
    );
    #[cfg(target_os = "linux")]
    bound_the_chain();
    let token = place.join(TOKEN);
    File::create_new(&token).unwrap_or_else(|error| panic!("{}: {error}", token.display()));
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

fn absent(error: &io::Error) -> bool {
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

/// Returns the directory `variable` names when this process removed the parent's token from it.
/// Returns `None` when `variable` is unset or the directory holds no token.
/// The process caches its first result for each `variable`, including `None`.
///
/// # Panics
///
/// `started_again` panics where an entry at the token's name cannot be removed.
pub(crate) fn started_again(variable: &str) -> Option<PathBuf> {
    answered(false, variable, || claimed(std::env::var_os(variable)?))
}

/// A relative `place` yields `None` and leaves the token untouched.
/// An absolute `place` yields `Some` only when this call removes the token file from it.
///
/// # Panics
///
/// For an absolute `place`, `claimed` panics if `remove_file` returns an error other than one `absent`
/// recognizes.
pub(crate) fn claimed(place: OsString) -> Option<PathBuf> {
    let place = PathBuf::from(place);
    (place.is_absolute() && removed(&place.join(TOKEN))).then_some(place)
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
