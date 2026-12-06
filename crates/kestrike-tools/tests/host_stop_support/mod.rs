//! What the host stop controller's cases share: the tree's fixtures, a scratch directory per case on
//! a file system that serves `O_DIRECT`, JSON values changed at a path, the bounded wait for a
//! directory's lock in [`lock`], and the refusals of a run's first step as one table in [`step_one`].

#![cfg(target_os = "linux")]

mod lock;
pub(crate) mod step_one;

pub(crate) use lock::{free_lock, lock_within};

use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use kestrike_tools::gameday::{FILE_LIMIT, FleetBounds, decode};
use kestrike_tools::json::{Object, Text, Value, text};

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
    /// Every directory was passed. The message names them all and gives each with its cause: it
    /// takes no file, or its file system refuses the flag.
    Passed(String),
    /// The change of flags on an unnamed file of this directory failed with an error other than
    /// `EINVAL`. Such an error tells nothing of the flag, so the search ends at it.
    Flag(PathBuf, io::Error),
}

impl fmt::Display for NoScratch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Passed(message) => formatter.write_str(message),
            Self::Flag(directory, error) => write!(
                formatter,
                "the change of flags that sets O_DIRECT on a file of {} fails: {error}",
                directory.display()
            ),
        }
    }
}

/// `direct_scratch` returns the first of `tried` in which an unnamed file opens and `flag` passes
/// on it. Before opening the file, the search requests mode 0700 when creating missing
/// directories. `flag` gets the directory by the name given and the open file. The search passes
/// a directory for one of two causes: directory creation or the unnamed-file open fails, or
/// `flag` fails with `EINVAL`, the error by which a file system refuses `O_DIRECT`.
///
/// # Errors
///
/// [`NoScratch::Passed`] where the search passed every directory. [`NoScratch::Flag`] at the first
/// failure of `flag` with another error; the search stops before trying the next directory.
pub(crate) fn direct_scratch(
    tried: &[PathBuf],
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
    let mut passed = Vec::new();
    for directory in tried {
        let shown = directory.display();
        match unnamed(directory).map(|file| flag(directory, &file)) {
            Ok(Ok(())) => return Ok(directory.clone()),
            Err(error) => passed.push(format!("{shown} takes no file ({error})")),
            Ok(Err(error)) if error.raw_os_error() == Some(libc::EINVAL) => {
                passed.push(format!("{shown}'s file system refuses the flag ({error})"));
            }
            Ok(Err(error)) => return Err(NoScratch::Flag(directory.clone(), error)),
        }
    }
    let named: Vec<String> = tried
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    Err(NoScratch::Passed(format!(
        "none of {} takes a file with O_DIRECT set, which seal needs to read each file past the \
         page cache: {}. Run these cases with one of them writable and on a disk file system, or \
         on tmpfs from Linux 6.6 on",
        named.join(", "),
        passed.join("; ")
    )))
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

/// The flag-change stub returns OS error `code` for directories in `failing` and succeeds
/// elsewhere.
fn failing(code: i32, failing: Vec<PathBuf>) -> impl Fn(&Path, &File) -> io::Result<()> {
    move |directory: &Path, _: &File| {
        if failing.iter().any(|path| directory == path) {
            Err(io::Error::from_raw_os_error(code))
        } else {
            Ok(())
        }
    }
}

/// The message of [`NoScratch::Passed`] for the directories `named` and their causes `passed`.
fn ending(named: &str, passed: &str) -> String {
    format!(
        "none of {named} takes a file with O_DIRECT set, which seal needs to read each file past \
         the page cache: {passed}. Run these cases with one of them writable and on a disk file \
         system, or on tmpfs from Linux 6.6 on"
    )
}

fn shown(found: Result<PathBuf, NoScratch>) -> Result<PathBuf, String> {
    found.map_err(|ended| ended.to_string())
}

/// `direct_scratch` selects the first directory that accepts `O_DIRECT`, creates the build tree's
/// directory only when probing it, and reports each directory's cause if both refuse the flag.
/// The flag-change stub returns `EINVAL` outside the directories it serves, as tmpfs did before
/// Linux 6.6. Every directory stands under the case's scratch directory, which takes an unnamed
/// file. `direct_scratch` probes and returns the supplied symlink path: the stub serves a path
/// equal to one of its directories, and the unnamed file opens through the link.
#[test]
fn the_cases_stand_where_o_direct_is_served_or_the_self_test_ends_naming_the_directories() {
    let scratch = Scratch::new("scratch");
    let temporary = scratch.0.join("temporary");
    let own = scratch.0.join("target/own");
    let serving = |served: Vec<PathBuf>| {
        move |directory: &Path, _: &File| {
            if served.iter().any(|path| directory == path) {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(libc::EINVAL))
            }
        }
    };
    let refused = io::Error::from_raw_os_error(libc::EINVAL);
    let tried = [temporary.clone(), own.clone()];
    let first = direct_scratch(&tried, serving(vec![temporary.clone()]));
    assert_eq!(shown(first), Ok(temporary.clone()));
    assert!(
        !own.exists(),
        "the build tree's directory is made only when it is reached"
    );
    assert_eq!(
        shown(direct_scratch(&tried, serving(vec![own.clone()]))),
        Ok(own.clone())
    );
    assert!(own.is_dir());
    let ended = direct_scratch(&tried, serving(Vec::new()));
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
    let through = std::slice::from_ref(&link);
    assert_eq!(
        shown(direct_scratch(through, serving(vec![link.clone()]))),
        Ok(link.clone()),
        "the directory is probed and returned by the name given"
    );
    let ended = direct_scratch(through, serving(vec![real.clone()]));
    let one = link.display();
    let named = ending(
        &one.to_string(),
        &format!("{one}'s file system refuses the flag ({refused})"),
    );
    assert_eq!(shown(ended), Err(named));
    let real_flag = |_: &Path, file: &File| takes_o_direct(file);
    assert_eq!(shown(direct_scratch(through, real_flag)), Ok(link));
}

/// The regular file at `missing`'s parent prevents directory creation, and the stub returns
/// `EINVAL` for `refusing`.
#[test]
fn a_directory_that_takes_no_file_is_passed_for_a_later_one_that_serves() {
    let scratch = Scratch::new("no-file");
    let missing = scratch.write("file", b"").join("missing");
    let (refusing, last) = (scratch.0.join("refusing"), scratch.0.join("last"));
    let tried = [missing.clone(), refusing.clone(), last.clone()];
    let found = direct_scratch(&tried, failing(libc::EINVAL, vec![refusing.clone()]));
    assert_eq!(shown(found), Ok(last.clone()));
    assert!(!missing.exists() && refusing.is_dir() && last.is_dir());
}

/// The test uses the host's `O_TMPFILE` open error for `/proc` as the expected error text: `/proc`
/// exists, so the open supplies its error. The path `taken` points to a regular file, so directory
/// creation returns `EEXIST`, and a regular file in the parent position accounts for `ENOTDIR` on
/// `below`.
#[test]
fn the_ending_gives_each_passed_directory_with_its_cause_and_its_errors_text() {
    let scratch = Scratch::new("causes");
    let closed = PathBuf::from("/proc");
    let unopened = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_TMPFILE)
        .open(&closed)
        .expect_err("/proc takes no unnamed file");
    let taken = scratch.write("file", b"");
    let refusing = scratch.0.join("refusing");
    let below = taken.join("below");
    let tried = [
        closed.clone(),
        taken.clone(),
        refusing.clone(),
        below.clone(),
    ];
    let ended = direct_scratch(&tried, failing(libc::EINVAL, vec![refusing.clone()]));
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

/// On `EPERM`, `direct_scratch` returns `Err(NoScratch::Flag(first, error))` and stops at `first`
/// before creating `next`. On `EINVAL`, `direct_scratch` skips `first`, creates `next` when the
/// search reaches it, and returns its path.
#[test]
fn a_change_of_flags_that_fails_with_another_error_than_einval_ends_the_search_as_itself() {
    let scratch = Scratch::new("flag-error");
    let (first, next) = (scratch.0.join("first"), scratch.0.join("next"));
    let tried = [first.clone(), next.clone()];
    let ended = direct_scratch(&tried, failing(libc::EPERM, vec![first.clone()]));
    assert!(
        matches!(
            &ended,
            Err(NoScratch::Flag(at, error))
                if *at == first && error.raw_os_error() == Some(libc::EPERM)
        ),
        "{ended:?}"
    );
    assert_eq!(
        shown(ended),
        Err(format!(
            "the change of flags that sets O_DIRECT on a file of {} fails: {}",
            first.display(),
            io::Error::from_raw_os_error(libc::EPERM)
        ))
    );
    assert!(!next.exists(), "the search ends at the error");

    let passed = direct_scratch(&tried, failing(libc::EINVAL, vec![first.clone()]));
    assert_eq!(shown(passed), Ok(next.clone()));
    assert!(next.is_dir());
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

/// A directory the case process made with mode 0700, removed on drop.
pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    /// A fresh directory named for `label`, the process and a counter, under the directory chosen
    /// once for the process: the temporary directory, or else Cargo's directory for the tests'
    /// scratch files. On a name collision, `new` retries with a fresh counter value. The path is
    /// the chosen directory's resolved path with the fresh name behind it, so a symbolic link in
    /// `TMPDIR` or in the build tree's path is resolved away. The kernel's name of an entry
    /// equals the entry's path below the scratch directory where that path crosses no further
    /// link.
    pub(crate) fn new(label: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        static PARENT: OnceLock<Result<PathBuf, String>> = OnceLock::new();
        let parent = PARENT.get_or_init(|| {
            let temporary = std::env::temp_dir();
            let flag = |_: &Path, file: &File| takes_o_direct(file);
            let found = match direct_scratch(std::slice::from_ref(&temporary), flag) {
                Err(NoScratch::Passed(_)) => {
                    let own = crate::scratch_support::scratch_root().to_path_buf();
                    direct_scratch(&[temporary, own], flag)
                }
                found => found,
            };
            found.map_err(|ended| ended.to_string())
        });
        let parent = parent
            .as_deref()
            .unwrap_or_else(|message| panic!("{message}"));
        let parent = parent
            .canonicalize()
            .expect("the scratch directory resolves");
        loop {
            let at = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(
                "kestrike-tools-host-stop-checks-{label}-{}-{at}",
                std::process::id()
            ));
            match DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{}: {error}", path.display()),
            }
        }
    }

    /// A copy of the committed snapshot directory, named `snapshot`.
    pub(crate) fn snapshot(&self) -> PathBuf {
        let snapshot = self.0.join("snapshot");
        fs::create_dir(&snapshot).expect("the snapshot directory is made");
        for name in ["hosts.jsonl", "shards.jsonl"] {
            fs::copy(fixtures().join("snapshot").join(name), snapshot.join(name))
                .expect("the snapshot is copied");
        }
        snapshot
    }

    /// Writes `data` as the file `name` and returns its path.
    pub(crate) fn write(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, data).expect("the file is written");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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
