//! What the host stop controller's cases share: the tree's fixtures, a scratch directory per case on
//! a file system that serves `O_DIRECT`, JSON values changed at a path, the bounded wait for a
//! directory's lock in [`lock`], and the refusals of a run's first step as one table in [`step_one`].

#![cfg(target_os = "linux")]

mod lock;
pub(crate) mod step_one;

pub(crate) use lock::{free_lock, lock_within};

use std::fs::{self, DirBuilder, OpenOptions};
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

/// The first of `tried`, each made with mode 0700 when it is reached, where `probe` passes, or the
/// message that names them all. A directory that cannot be made does not serve.
pub(crate) fn direct_scratch(
    tried: &[PathBuf],
    probe: impl Fn(&Path) -> io::Result<()>,
) -> Result<PathBuf, String> {
    let made = |directory: &PathBuf| {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
    };
    let serves = |directory: &&PathBuf| made(directory).and_then(|()| probe(directory)).is_ok();
    tried.iter().find(serves).cloned().ok_or_else(|| {
        let shown: Vec<String> = tried
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        let shown = shown.join(", ");
        format!(
            "no file system under {shown} serves O_DIRECT, which seal needs to read each file past \
             the page cache: run these cases with one of them on a disk file system, or on tmpfs \
             from Linux 6.6 on"
        )
    })
}

/// `F_GETFL`, then `F_SETFL` with `O_DIRECT`, on an unnamed file of `directory`: the calls a synced
/// read makes on the file it reads.
pub(crate) fn takes_o_direct(directory: &Path) -> io::Result<()> {
    let probe = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_TMPFILE)
        .open(directory)?;
    let fd = probe.as_raw_fd();
    // SAFETY: `fcntl` takes a descriptor `probe` keeps open across both calls and integer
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

/// The selection takes the temporary directory where it serves, makes the build tree's directory
/// only when it is reached, and fails naming both where neither serves. The stand-in probe refuses
/// the flag with `EINVAL` outside the directories it serves, as tmpfs did before Linux 6.6.
/// `direct_scratch` probes and returns the supplied symlink path. The stand-in serves a path
/// equal to one of its directories; the file system probe follows the link.
#[test]
fn the_cases_stand_where_o_direct_is_served_or_the_self_test_ends_naming_the_directories() {
    let scratch = Scratch::new("scratch");
    let temporary = std::env::temp_dir();
    let own = scratch.0.join("target/own");
    let serving = |served: Vec<PathBuf>| {
        move |directory: &Path| {
            if served.iter().any(|path| directory == path) {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(libc::EINVAL))
            }
        }
    };
    let tried = [temporary.clone(), own.clone()];
    let first = direct_scratch(&tried, serving(vec![temporary.clone()]));
    assert_eq!(first, Ok(temporary.clone()));
    assert!(
        !own.exists(),
        "the build tree's directory is made only when it is reached"
    );
    assert_eq!(
        direct_scratch(&tried, serving(vec![own.clone()])),
        Ok(own.clone())
    );
    assert!(own.is_dir());
    let ended = direct_scratch(&tried, serving(Vec::new()));
    let named = format!(
        "no file system under {}, {} serves O_DIRECT",
        temporary.display(),
        own.display()
    );
    assert!(
        ended
            .as_ref()
            .is_err_and(|message| message.contains(&named)),
        "{ended:?}"
    );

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
        direct_scratch(through, serving(vec![link.clone()])),
        Ok(link.clone()),
        "the directory is probed and returned by the name given"
    );
    let ended = direct_scratch(through, serving(vec![real.clone()]));
    let named = format!("no file system under {} serves O_DIRECT", link.display());
    assert!(
        ended
            .as_ref()
            .is_err_and(|message| message.contains(&named)),
        "{ended:?}"
    );
    assert_eq!(direct_scratch(through, takes_o_direct), Ok(link));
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
            direct_scratch(std::slice::from_ref(&temporary), takes_o_direct).or_else(|_| {
                let own = crate::scratch_support::scratch_root().to_path_buf();
                direct_scratch(&[temporary, own], takes_o_direct)
            })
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
