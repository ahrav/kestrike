//! What the host stop controller's cases share: the tree's fixtures, a scratch directory per case on
//! a file system that serves `O_DIRECT`, JSON values changed at a path, the bounded wait for a
//! directory's lock in [`lock`], and the refusals of a run's first step as one table in [`step_one`].

#![cfg(target_os = "linux")]

mod lock;
pub(crate) mod step_one;

pub(crate) use lock::{free_lock, lock_within};

use std::cell::Cell;
use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::iter;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use kestrike_tools::gameday::{FILE_LIMIT, FleetBounds, decode};
use kestrike_tools::host_stop::{Disk, Files, in_memory};
use kestrike_tools::json::{Object, Text, Value, text};

use crate::paths::tests::Scratch;
use crate::restart::{Start, started_again};
use crate::scratch_support::prepared;

/// The run's start on the wall clock, the first reading of the cases' clock.
pub(crate) const START: f64 = 104.0;
/// The package's target instance.
pub(crate) const TARGET: &str = "i-h1";
/// The mark of a prerequisite the catalog leaves unmet.
pub(crate) const BLOCKS: &str = "TBD - BLOCKS EXECUTION";

/// The checkout's top level.
pub(crate) fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// The committed fixtures of the controller.
pub(crate) fn fixtures() -> PathBuf {
    tree().join("scripts/host-stop-fixtures")
}

/// The held fixture's package bytes, which the fixture operator file approves.
pub(crate) fn package() -> Vec<u8> {
    fs::read(tree().join("scripts/gameday-fixtures/held/package.json")).expect("the package reads")
}

pub(crate) fn bounds() -> FleetBounds {
    FleetBounds::new(&tree(), FILE_LIMIT).expect("the tree's path holds no NUL")
}

/// `value` decodes strict JSON text.
pub(crate) fn value(json: &str) -> Value {
    decode(json, &Text::from("a case's value")).unwrap_or_else(|error| panic!("{json}: {error}"))
}

pub(crate) fn object(value: Value) -> Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is an object"),
    }
}

/// The committed game-day catalog with each GD-2 prerequisite read as met.
pub(crate) fn met() -> Value {
    let path = tree().join("verification/readiness/gamedays.json");
    let mut catalog = value(&fs::read_to_string(path).expect("the catalog reads"));
    for prerequisite in gd2_mut(&mut catalog)
        .get_mut("prerequisites")
        .map(items_mut)
        .expect("GD-2 lists its prerequisites")
    {
        if let Value::String(text) = prerequisite {
            let met = text.to_string().replace(&format!(": {BLOCKS}"), "");
            *text = Text::from(met);
        }
    }
    catalog
}

/// GD-2's entry of `catalog`.
pub(crate) fn gd2_mut(catalog: &mut Value) -> &mut Object {
    let Value::Object(catalog) = catalog else {
        panic!("the catalog is an object")
    };
    items_mut(
        catalog
            .get_mut("entries")
            .expect("the catalog lists entries"),
    )
    .iter_mut()
    .find_map(|entry| match entry {
        Value::Object(entry) if entry.get("id") == Some(&Value::String(Text::from("GD-2"))) => {
            Some(entry)
        }
        _ => None,
    })
    .expect("the catalog holds GD-2")
}

pub(crate) fn items_mut(value: &mut Value) -> &mut Vec<Value> {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is a list"),
    }
}

/// One byte more than the committed catalog and the fixture operator file each hold, the file size
/// limit under which the package of the first step's table is read past its limit and those two are
/// read within it.
pub(crate) fn past_limit() -> u64 {
    let size = |path: PathBuf| fs::metadata(path).expect("the file stands").len();
    let catalog = size(tree().join("verification/readiness/gamedays.json"));
    let compact = u64::try_from(json(&operator()).len()).expect("a length fits");
    catalog
        .max(size(fixtures().join("operator.json")))
        .max(compact)
        + 1
}

/// The fixture operator file's value.
pub(crate) fn operator() -> Value {
    value(&fs::read_to_string(fixtures().join("operator.json")).expect("the operator file reads"))
}

/// The member of `value` at `path`, each step a key of an object.
pub(crate) fn at_mut<'a>(value: &'a mut Value, path: &[&str]) -> &'a mut Value {
    path.iter().fold(value, |value, key| match value {
        Value::Object(object) => object
            .get_mut(key)
            .unwrap_or_else(|| panic!("{key} exists")),
        other => panic!("{other:?} is an object"),
    })
}

/// Sets the member at `path` to `new`, adding it when its object lacks it.
pub(crate) fn set(value: &mut Value, path: &[&str], new: Value) {
    let (last, parents) = path.split_last().expect("a path has a key");
    match at_mut(value, parents) {
        Value::Object(object) => object.insert(*last, new),
        other => panic!("{other:?} is an object"),
    }
}

/// Removes the member at `path`.
pub(crate) fn remove(value: &mut Value, path: &[&str]) -> Value {
    let (last, parents) = path.split_last().expect("a path has a key");
    match at_mut(value, parents) {
        Value::Object(object) => object.remove(last).expect("the member exists"),
        other => panic!("{other:?} is an object"),
    }
}

/// The JSON text of `value`, members in their order.
pub(crate) fn json(value: &Value) -> String {
    text(value)
}

/// A string of the code points `codes`, which may hold a lone surrogate.
pub(crate) fn string(codes: &str, surrogate: Option<u32>) -> Value {
    let codes = codes.chars().map(u32::from).chain(surrogate);
    Value::String(Text::from_code_points(codes).expect("each code point is a text's"))
}

/// [`direct_scratch`] distinguishes an exhausted search from a flag error that stops the search
/// early.
#[derive(Debug)]
pub(crate) enum NoScratch {
    /// The search skipped every directory. The message names them all and gives each with its
    /// cause.
    Exhausted(String),
    /// The change of flags on an unnamed file of this directory failed with an error other than
    /// `EINVAL`. `EINVAL` alone is a file system's refusal of the flag, so the search ends at
    /// any other error.
    Flag(PathBuf, io::Error),
}

impl fmt::Display for NoScratch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exhausted(message) => formatter.write_str(message),
            Self::Flag(directory, error) => write!(
                formatter,
                "the change of flags that sets O_DIRECT on a file of {} fails: {error}",
                directory.display()
            ),
        }
    }
}

/// `direct_scratch` returns the first of `tried` in which an unnamed file opens and `flag` passes
/// on it. The search takes each candidate from `tried` when it reaches it. Before opening the
/// file, the search requests mode 0700 when creating missing directories. `flag` gets the
/// directory by the name given and the open file.
///
/// # Errors
///
/// [`NoScratch::Exhausted`] where the search skipped every directory. [`NoScratch::Flag`] at the
/// first failure of `flag` with another error; the search stops before taking the next candidate.
pub(crate) fn direct_scratch(
    tried: impl IntoIterator<Item = PathBuf>,
    flag: impl Fn(&Path, &File) -> io::Result<()>,
) -> Result<PathBuf, NoScratch> {
    let unnamed = |directory: &Path| {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)?;
        OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_TMPFILE)
            .open(directory)
    };
    let (mut named, mut skipped) = (Vec::new(), Vec::new());
    for directory in tried {
        let shown = directory.display().to_string();
        match unnamed(&directory).map(|file| flag(&directory, &file)) {
            Ok(Ok(())) => return Ok(directory),
            Err(error) => skipped.push(format!("{shown} takes no file ({error})")),
            Ok(Err(error)) if error.raw_os_error() == Some(libc::EINVAL) => {
                skipped.push(format!("{shown}'s file system refuses the flag ({error})"));
            }
            Ok(Err(error)) => match cause(&error) {
                Some(cause) => skipped.push(format!("{shown} {cause}")),
                None => return Err(NoScratch::Flag(directory, error)),
            },
        }
        named.push(shown);
    }
    Err(NoScratch::Exhausted(format!(
        "none of {} takes a file with O_DIRECT set, which seal needs to read each file past the \
         page cache: {}. Run these cases with one of them writable and on a disk file system",
        named.join(", "),
        skipped.join("; ")
    )))
}

#[derive(Debug)]
struct Unserved(String);

impl fmt::Display for Unserved {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Unserved {}

pub(crate) fn unserved(cause: String) -> io::Error {
    io::Error::other(Unserved(cause))
}

fn cause(error: &io::Error) -> Option<&str> {
    let payload = error.get_ref()?.downcast_ref::<Unserved>()?;
    Some(&payload.0)
}

pub(crate) fn holds_marks(file: &File) -> io::Result<()> {
    match Disk.file_system(file).map(in_memory) {
        Ok(None) => Ok(()),
        Ok(Some(name)) => Err(unserved(format!(
            "is on {name}, where run refuses an evidence directory"
        ))),
        Err(error) => Err(unserved(format!(
            "has a file system whose type cannot be read ({error}), where run refuses an evidence \
             directory"
        ))),
    }
}

/// `tmpfs_mount` is `/dev/shm` where the last line of the mount table for that mount point names
/// a tmpfs. Where it names another type or none, the function says so through
/// [`crate::rust_lane::unrun`] and returns `None`.
///
/// # Panics
///
/// `tmpfs_mount` panics where the mount table does not read and where `unrun` does.
pub(crate) fn tmpfs_mount() -> Option<PathBuf> {
    let table = fs::read("/proc/self/mountinfo").expect("the mount table reads");
    let table = String::from_utf8_lossy(&table);
    let kind = table
        .lines()
        .filter_map(|line| {
            let (mount, source) = line.split_once(" - ")?;
            (mount.split(' ').nth(4)? == "/dev/shm").then(|| source.split(' ').next())?
        })
        .next_back();
    match kind {
        Some("tmpfs") => Some(PathBuf::from("/dev/shm")),
        other => {
            crate::rust_lane::unrun(&format!("{NO_TMPFS}{other:?}"));
            None
        }
    }
}

const NO_TMPFS: &str = "the mount table holds no tmpfs at /dev/shm: ";

fn serves(_: &Path, file: &File) -> io::Result<()> {
    holds_marks(file).and_then(|()| takes_o_direct(file))
}

/// `takes_o_direct` calls `F_GETFL` on `file` and, on success, passes the returned flags plus
/// `O_DIRECT` to `F_SETFL`: the calls a synced read makes on the file it reads.
pub(crate) fn takes_o_direct(file: &File) -> io::Result<()> {
    let fd = file.as_raw_fd();
    // SAFETY: `fcntl` takes a descriptor `file` keeps open across both calls and integer
    // arguments, and touches no memory of the process.
    let set = unsafe {
        match libc::fcntl(fd, libc::F_GETFL) {
            -1 => -1,
            flags => libc::fcntl(fd, libc::F_SETFL, flags | libc::O_DIRECT),
        }
    };
    if set < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// The flag-change stub returns the listed fault for each listed directory and succeeds elsewhere.
/// A fault of `None` is an error with no OS code.
fn failing(faults: Vec<(PathBuf, Option<i32>)>) -> impl Fn(&Path, &File) -> io::Result<()> {
    move |directory: &Path, _: &File| match faults.iter().find(|(path, _)| directory == path) {
        Some((_, fault)) => Err(fault_error(*fault)),
        None => Ok(()),
    }
}

fn fault_error(fault: Option<i32>) -> io::Error {
    fault.map_or_else(
        || io::Error::other("a fault with no system code"),
        io::Error::from_raw_os_error,
    )
}

/// `ending` formats the expected exhausted-search message for directories `named` and causes
/// `skipped`.
fn ending(named: &str, skipped: &str) -> String {
    format!(
        "none of {named} takes a file with O_DIRECT set, which seal needs to read each file past \
         the page cache: {skipped}. Run these cases with one of them writable and on a disk file \
         system"
    )
}

fn shown(found: Result<PathBuf, NoScratch>) -> Result<PathBuf, String> {
    found.map_err(|ended| ended.to_string())
}

fn direct(file: &File) -> bool {
    // SAFETY: `fcntl` with `F_GETFL` takes a descriptor `file` keeps open and touches no memory
    // of the process.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0, "{}", io::Error::last_os_error());
    flags & libc::O_DIRECT != 0
}

fn group_and_other_bits(directory: &Path) -> u32 {
    let status = fs::metadata(directory).expect("the directory's status reads");
    status.permissions().mode() & 0o077
}

/// `direct_scratch` selects the first directory that accepts `O_DIRECT`, creates the build tree's
/// directory only when probing it, and reports each directory's cause if both refuse the flag.
/// The flag-change stub returns `EINVAL` for the directories it lists, as tmpfs did before Linux
/// 6.6. Every directory stands under the case's scratch directory, which takes an unnamed file.
/// `direct_scratch` probes and returns the supplied symlink path: the stub compares the path it
/// gets with the path listed, and the unnamed file opens through the link. Through the link the
/// real change of flags sets `O_DIRECT` on the file the search opened.
#[test]
fn the_cases_stand_where_o_direct_is_served_or_the_self_test_ends_naming_the_directories() {
    let scratch = scratch("scratch");
    let temporary = scratch.0.join("temporary");
    let own = scratch.0.join("target/own");
    let refusing = |refused: &[&PathBuf]| {
        failing(
            refused
                .iter()
                .map(|path| ((*path).clone(), Some(libc::EINVAL)))
                .collect(),
        )
    };
    let refused = io::Error::from_raw_os_error(libc::EINVAL);
    let tried = [temporary.clone(), own.clone()];
    let first = direct_scratch(tried.clone(), refusing(&[&own]));
    assert_eq!(shown(first), Ok(temporary.clone()));
    assert!(
        !own.exists(),
        "the build tree's directory is made only when it is reached"
    );
    assert_eq!(
        shown(direct_scratch(tried.clone(), refusing(&[&temporary]))),
        Ok(own.clone())
    );
    assert!(own.is_dir());
    assert_eq!(
        group_and_other_bits(&own),
        0,
        "the search asks for mode 0700"
    );
    let ended = direct_scratch(tried, refusing(&[&temporary, &own]));
    let (one, other) = (temporary.display(), own.display());
    let named = ending(
        &format!("{one}, {other}"),
        &format!(
            "{one}'s file system refuses the flag ({refused}); {other}'s file system refuses the \
             flag ({refused})"
        ),
    );
    assert_eq!(shown(ended), Err(named));

    let real = scratch.0.join("real");
    DirBuilder::new()
        .mode(0o700)
        .create(&real)
        .expect("the link's target is made");
    let link = scratch.0.join("link");
    if !linked(&real, &link) {
        return;
    }
    assert_eq!(
        shown(direct_scratch([link.clone()], refusing(&[&real]))),
        Ok(link.clone()),
        "the directory is probed and returned by the name given"
    );
    let ended = direct_scratch([link.clone()], refusing(&[&link]));
    let one = link.display();
    let named = ending(
        &one.to_string(),
        &format!("{one}'s file system refuses the flag ({refused})"),
    );
    assert_eq!(shown(ended), Err(named));
    let set = Cell::new(false);
    let real_flag = |_: &Path, file: &File| {
        assert!(!direct(file), "the unnamed file opens without O_DIRECT");
        takes_o_direct(file)?;
        set.set(direct(file));
        Ok(())
    };
    assert_eq!(shown(direct_scratch([link.clone()], real_flag)), Ok(link));
    assert!(set.get(), "the change of flags sets O_DIRECT on that file");
}

/// The regular file at `missing`'s parent prevents directory creation, and the stub returns
/// `EINVAL` for `refusing`.
#[test]
fn a_directory_that_takes_no_file_is_skipped_for_a_later_one_that_serves() {
    let scratch = scratch("no-file");
    let missing = write(&scratch, "file", b"").join("missing");
    let (refusing, last) = (scratch.0.join("refusing"), scratch.0.join("deep/last"));
    let tried = [missing.clone(), refusing.clone(), last.clone()];
    let found = direct_scratch(tried, failing(vec![(refusing.clone(), Some(libc::EINVAL))]));
    assert_eq!(shown(found), Ok(last.clone()));
    assert!(!missing.exists() && refusing.is_dir() && last.is_dir());
    for made in [&refusing, &last, &scratch.0.join("deep")] {
        assert_eq!(group_and_other_bits(made), 0, "{}", made.display());
    }
}

/// The test uses the host's `O_TMPFILE` open error for `/proc` as the expected error text: `/proc`
/// exists, so the open supplies its error. The path `taken` points to a regular file, so directory
/// creation returns `EEXIST`, and a regular file in the parent position accounts for `ENOTDIR` on
/// `below`.
#[test]
fn the_ending_gives_each_skipped_directory_with_its_cause_and_its_errors_text() {
    let scratch = scratch("causes");
    let closed = PathBuf::from("/proc");
    let unopened = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_TMPFILE)
        .open(&closed)
        .expect_err("/proc takes no unnamed file");
    let taken = write(&scratch, "file", b"");
    let refusing = scratch.0.join("refusing");
    let below = taken.join("below");
    let tried = [
        closed.clone(),
        taken.clone(),
        refusing.clone(),
        below.clone(),
    ];
    let ended = direct_scratch(tried, failing(vec![(refusing.clone(), Some(libc::EINVAL))]));
    let error = io::Error::from_raw_os_error;
    let (exists, refused, no_directory) = (
        error(libc::EEXIST),
        error(libc::EINVAL),
        error(libc::ENOTDIR),
    );
    let (taken, refusing, below) = (taken.display(), refusing.display(), below.display());
    let named = ending(
        &format!("/proc, {taken}, {refusing}, {below}"),
        &format!(
            "/proc takes no file ({unopened}); {taken} takes no file ({exists}); {refusing}'s \
             file system refuses the flag ({refused}); {below} takes no file ({no_directory})"
        ),
    );
    assert_eq!(shown(ended), Err(named));
}

/// The initial `EINVAL` tests whether the search preserves a later flag-change error after
/// skipping a directory. The `EOPNOTSUPP` case distinguishes an unsupported operation from the
/// skippable `EINVAL`; the final case checks that an error without an OS code also ends the
/// search. The `asked` flag distinguishes requesting the next candidate from creating its
/// directory. The `EINVAL` control confirms that the same search can reach `next`.
#[test]
fn a_change_of_flags_that_fails_with_another_error_than_einval_ends_the_search_as_itself() {
    let scratch = scratch("flag-error");
    for (row, fault) in [Some(libc::EPERM), Some(libc::EOPNOTSUPP), None]
        .into_iter()
        .enumerate()
    {
        let top = scratch.0.join(row.to_string());
        let (skipped, failed, next) = (top.join("skipped"), top.join("failed"), top.join("next"));
        let asked = Cell::new(false);
        let tried = || {
            let later = iter::once_with(|| {
                asked.set(true);
                next.clone()
            });
            [skipped.clone(), failed.clone()].into_iter().chain(later)
        };
        let refused = (skipped.clone(), Some(libc::EINVAL));
        let ended = direct_scratch(
            tried(),
            failing(vec![refused.clone(), (failed.clone(), fault)]),
        );
        assert!(
            matches!(
                &ended,
                Err(NoScratch::Flag(at, error)) if *at == failed && error.raw_os_error() == fault
            ),
            "{ended:?}"
        );
        assert_eq!(
            shown(ended),
            Err(format!(
                "the change of flags that sets O_DIRECT on a file of {} fails: {}",
                failed.display(),
                fault_error(fault)
            ))
        );
        assert!(skipped.is_dir(), "the search skipped the first directory");
        assert!(
            !asked.get(),
            "the search ends before it takes the next candidate"
        );
        assert!(!next.exists(), "the search ends at the error");

        let einval = (failed.clone(), Some(libc::EINVAL));
        let found = direct_scratch(tried(), failing(vec![refused, einval]));
        assert_eq!(shown(found), Ok(next.clone()));
        assert!(
            asked.get() && next.is_dir(),
            "with EINVAL the search goes on"
        );
    }
}

#[test]
fn a_directory_on_a_file_system_run_refuses_is_skipped_for_a_later_one_that_serves() {
    let scratch = scratch("unserved");
    let (first, last) = (scratch.0.join("first"), scratch.0.join("last"));
    let on_tmpfs = "is on tmpfs, where run refuses an evidence directory";
    let refusing = |refused: Vec<PathBuf>| {
        move |directory: &Path, _: &File| match refused.iter().any(|path| path == directory) {
            true => Err(unserved(on_tmpfs.to_owned())),
            false => Ok(()),
        }
    };
    let tried = [first.clone(), last.clone()];
    let found = direct_scratch(tried.clone(), refusing(vec![first.clone()]));
    assert_eq!(shown(found), Ok(last.clone()));
    let ended = direct_scratch(tried, refusing(vec![first.clone(), last.clone()]));
    let (one, other) = (first.display(), last.display());
    let named = ending(
        &format!("{one}, {other}"),
        &format!("{one} {on_tmpfs}; {other} {on_tmpfs}"),
    );
    assert_eq!(shown(ended), Err(named));
}

#[test]
fn the_real_read_of_a_files_file_system_passes_procfs_and_names_tmpfs() {
    let status = File::open("/proc/self/status").expect("the status file opens");
    holds_marks(&status).expect("procfs keeps no file of a run in memory");
    let Some(mount) = tmpfs_mount() else {
        return;
    };
    let directory = File::open(&mount).expect("the mount point opens");
    let refused = holds_marks(&directory).expect_err("tmpfs is refused");
    assert_eq!(
        cause(&refused),
        Some("is on tmpfs, where run refuses an evidence directory"),
        "{refused}"
    );
}

/// The test requires a readable `/proc/self/status` on procfs, where setting `O_DIRECT` returns
/// `EINVAL`.
#[test]
fn the_real_change_of_flags_reports_a_refusing_file_system_as_einval() {
    let status = File::open("/proc/self/status").expect("the status file opens");
    let refused = takes_o_direct(&status).expect_err("procfs refuses O_DIRECT");
    assert_eq!(refused.raw_os_error(), Some(libc::EINVAL), "{refused}");
    assert!(!direct(&status));
}

/// [`linked`] prints this prefix when `symlink` returns `EPERM`; other errors cause a panic.
pub(crate) const NO_LINK: &str = "no symbolic link is made: ";

/// Makes the symbolic link `link` to `target` and returns `true`. Where the creation fails with
/// `EPERM`, the error of a file system that holds no symbolic link, `linked` prints a line on
/// standard output that starts with [`NO_LINK`] and names the link and the error, and returns
/// `false`. Any other failure panics.
pub(crate) fn linked(target: &Path, link: &Path) -> bool {
    match std::os::unix::fs::symlink(target, link) {
        Ok(()) => true,
        Err(error) if error.raw_os_error() == Some(libc::EPERM) => {
            println!("{NO_LINK}{}: {error}", link.display());
            false
        }
        Err(error) => panic!("{}: {error}", link.display()),
    }
}

/// A fresh directory named for `label`, under the directory [`direct_scratch`] chooses once for
/// the process: the temporary directory, with `scratch_root()` as the fallback.
///
/// # Panics
///
/// If [`direct_scratch`] returns an error, `scratch` caches its message and panics with that
/// message on every call. It also panics as [`Scratch::within`] does for the chosen directory.
pub(crate) fn scratch(label: &str) -> Scratch {
    static PARENT: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    let parent = PARENT.get_or_init(|| {
        let own = || crate::scratch_support::scratch_root().to_path_buf();
        let tried = iter::once(std::env::temp_dir()).chain(iter::once_with(own));
        direct_scratch(tried, serves).map_err(|ended| ended.to_string())
    });
    let parent = parent
        .as_deref()
        .unwrap_or_else(|message| panic!("{message}"));
    Scratch::within(parent, &format!("host-stop-checks-{label}"))
}

/// `snapshot` copies the committed snapshot directory into `scratch` as `snapshot` and returns its
/// path.
pub(crate) fn snapshot(scratch: &Scratch) -> PathBuf {
    let snapshot = scratch.0.join("snapshot");
    fs::create_dir(&snapshot).expect("the snapshot directory is made");
    for name in ["hosts.jsonl", "shards.jsonl"] {
        fs::copy(fixtures().join("snapshot").join(name), snapshot.join(name))
            .expect("the snapshot is copied");
    }
    snapshot
}

/// `write` writes `data` as the file `name` in `scratch` and returns its path.
pub(crate) fn write(scratch: &Scratch, name: &str, data: &[u8]) -> PathBuf {
    let path = scratch.0.join(name);
    fs::write(&path, data).expect("the file is written");
    path
}

/// `CANDIDATE` names the environment variable that gives the child process its start directory.
const CANDIDATE: &str = "KESTRIKE_TOOLS_HOST_STOP_CANDIDATE";

const CANDIDATES: &str = "cargo_s_directory_is_prepared_only_behind_a_skipped_temporary_directory";

/// The parent part of the candidate case prints this line once both children have passed.
const BOTH: &str = "both candidate children passed";

/// Each child calls [`scratch`] with an uninitialized process-local cache, so the search uses
/// that child's `TMPDIR`. In the child `serving`, `TMPDIR` names a subdirectory of the parent's
/// scratch directory, on the file system that accepted `O_DIRECT`. In the child `skipped` it names
/// the test executable, a regular file: that child checks that the search reaches `scratch_root()`
/// even if `scratch` panics. The start directory's name tells each child its arm, which the
/// child compares with the `TMPDIR` it got.
#[test]
fn cargo_s_directory_is_prepared_only_behind_a_skipped_temporary_directory() {
    if let Some(place) = started_again(CANDIDATE) {
        let first = std::env::temp_dir();
        let serving = place.ends_with("serving");
        let on_tmpfs = place.ends_with(ON_TMPFS);
        assert_eq!(
            first.is_dir(),
            serving || on_tmpfs,
            "TMPDIR {first:?} in {place:?}"
        );
        let made = std::panic::catch_unwind(|| scratch("candidate").0.parent().map(PathBuf::from));
        if serving {
            let resolved = first.canonicalize().expect("the directory resolves");
            assert_eq!(made.ok().flatten(), Some(resolved));
            assert!(
                !prepared(),
                "Cargo's directory was prepared while {first:?} served"
            );
        } else {
            assert!(
                prepared(),
                "the search reached Cargo's directory behind {first:?}"
            );
            if on_tmpfs {
                let own = crate::scratch_support::scratch_root();
                let own = own.canonicalize().expect("the directory resolves");
                assert!(!own.starts_with(&first), "{own:?} under {first:?}");
                assert_eq!(made.ok().flatten(), Some(own));
            }
        }
        return;
    }
    let scratch = scratch("candidates");
    let serving = scratch.0.join("serving");
    crate::paths::tests::private_dir(&serving).expect("the directory is made");
    let executable = std::env::current_exe().expect("the test executable");
    for (arm, first) in [("serving", &serving), ("skipped", &executable)] {
        let mut command = Command::new(&executable);
        let id = crate::case_id(module_path!(), CANDIDATES);
        command
            .args(["--exact", &id, "--nocapture", "--test-threads", "1"])
            .env("TMPDIR", first);
        let start = Start::named(&mut command, CANDIDATE, arm);
        let output = crate::restart::bounded(command, Duration::from_secs(300));
        assert!(
            output.status.success() && start.taken(),
            "TMPDIR {first:?}: {output:?}"
        );
    }
    println!("{BOTH}");
}

const ON_TMPFS: &str = "tmpfs";

#[test]
fn a_temporary_directory_on_tmpfs_is_skipped_for_cargo_s_directory() {
    let Some(mount) = tmpfs_mount() else {
        return;
    };
    let alone = shown(direct_scratch([mount.clone()], serves));
    let skipped = format!(
        "{} is on tmpfs, where run refuses an evidence directory",
        mount.display()
    );
    assert_eq!(alone, Err(ending(&mount.display().to_string(), &skipped)));
    let executable = std::env::current_exe().expect("the test executable");
    let mut command = Command::new(&executable);
    let id = crate::case_id(module_path!(), CANDIDATES);
    command
        .args(["--exact", &id, "--nocapture", "--test-threads", "1"])
        .env("TMPDIR", &mount);
    let start = Start::named(&mut command, CANDIDATE, ON_TMPFS);
    let output = crate::restart::bounded(command, Duration::from_secs(300));
    assert!(
        output.status.success() && start.taken(),
        "TMPDIR {mount:?}: {output:?}"
    );
}

/// The directory [`CANDIDATE`] names holds no token here, so the started process runs the parent
/// part, which alone prints [`BOTH`], and leaves that directory empty.
#[test]
fn the_candidate_variable_over_a_directory_without_a_token_still_starts_both_children() {
    let case = crate::case_id(module_path!(), CANDIDATES);
    let ran = crate::restart::without_token(&case, &[CANDIDATE]);
    assert!(
        ran.passed().lines().any(|line| line.ends_with(BOTH)),
        "{}",
        ran.shown
    );
}

/// Rewrites the lines of the snapshot file `path` with `change` applied to their values.
pub(crate) fn rewrite(path: &Path, change: impl FnOnce(&mut Vec<Value>)) {
    let text = fs::read_to_string(path).expect("the snapshot file reads");
    let mut rows: Vec<Value> = text.lines().map(value).collect();
    change(&mut rows);
    let lines: String = rows.iter().map(|row| format!("{}\n", json(row))).collect();
    fs::write(path, lines).expect("the snapshot file is written");
}

/// The value of `work`, run on a thread of its own, or a panic naming `what` when it has not returned
/// within five seconds. A blocked thread stays blocked until the case process ends.
pub(crate) fn bounded<T: Send + 'static>(
    what: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(work());
    });
    match receive.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(value) => value,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("{what} returned within 5 s"),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("{what} panicked"),
    }
}
