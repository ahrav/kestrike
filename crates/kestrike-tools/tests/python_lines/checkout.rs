//! The test compares line counts for tracked Python files with the tracked row files.
//!
//! One Git child lists the index of the checkout the test executable was built from. The test
//! opens each tracked `.py` path of UTF-8 bytes once, rejects a symbolic link in the final path
//! component, checks that the opened file is regular and counts the line feed bytes it reads
//! through that descriptor. It opens each tracked path under the rows directory the same way and
//! reads at most [`ROW_BYTES`] bytes of it.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::rule::{Row, faults};

/// `tracked` strips this prefix from row paths.
const ROWS: &str = "crates/kestrike-tools/tests/python_lines/rows/";

/// `tracked` requires Git's listing to contain this path.
const ANCHOR: &str = "crates/kestrike-tools/tests/python_lines/mod.rs";

/// The most bytes a row file holds. A ceiling of 64 bits takes 20 digits and one line feed.
const ROW_BYTES: u64 = 64;

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The paths of one listing, each once and in Git's listing order.
struct Tracked {
    /// The bytes of each path whose name ends in `.py`.
    python: Vec<Vec<u8>>,
    /// The bytes behind [`ROWS`] of each path that starts with it.
    rows: Vec<Vec<u8>>,
}

/// `tracked` gives the paths Git tracks at `top` that the comparison reads. `tracked` starts Git
/// in `top`, strips inherited `GIT_` variables and runs Git under `crate::restart::bounded` with a
/// limit of two minutes, which that function compares with the clock once `spawn` has returned.
///
/// # Panics
///
/// `tracked` panics where Git exits with a failure, where a record of the listing is empty or its
/// last record has no NUL behind it, and where the listing lacks [`ANCHOR`]. It also panics where
/// `crate::restart::bounded` does, past the limit included.
fn tracked(top: &Path) -> Tracked {
    let mut git = Command::new("git");
    git.args(["ls-files", "-z"]).current_dir(top);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            git.env_remove(name);
        }
    }
    let listed = crate::restart::bounded(git, Duration::from_secs(120));
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let records = listed
        .stdout
        .strip_suffix(b"\0")
        .expect("git ls-files ends its last record with a NUL");
    let mut held = false;
    let mut paths = Tracked {
        python: Vec::new(),
        rows: Vec::new(),
    };
    let mut before: &[u8] = b"";
    for record in records.split(|&byte| byte == 0) {
        assert!(!record.is_empty(), "git ls-files lists an empty record");
        if record == before {
            continue;
        }
        before = record;
        held |= record == ANCHOR.as_bytes();
        if record.ends_with(b".py") {
            paths.python.push(record.to_vec());
        }
        if let Some(name) = record.strip_prefix(ROWS.as_bytes()) {
            paths.rows.push(name.to_vec());
        }
    }
    assert!(held, "the listing of {} holds {ANCHOR}", top.display());
    paths
}

/// `opened` opens `path` for reading, once and in nonblocking mode, and returns the file where it
/// is regular.
///
/// # Errors
///
/// `opened` reports a symbolic link if `open` returns `ELOOP`. For other open errors and for
/// metadata errors, `opened` includes the system error. It returns `Err("is no regular file")`
/// for a nonregular file.
fn opened(path: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| match error.raw_os_error() {
            Some(libc::ELOOP) => "is a symbolic link, which the case does not follow".to_owned(),
            _ => format!("is not opened: {error}"),
        })?;
    let status = file
        .metadata()
        .map_err(|error| format!("is not opened: {error}"))?;
    if !status.is_file() {
        return Err("is no regular file".to_owned());
    }
    Ok(file)
}

/// `counted` gives the count of line feed bytes of the file at `path`, read to its end through
/// the one descriptor of [`opened`].
///
/// # Errors
///
/// `counted` propagates errors from [`opened`], retries interrupted reads, and includes the system
/// error for other read failures.
fn counted(path: &Path) -> Result<u64, String> {
    let mut file = opened(path)?;
    let mut chunk = vec![0_u8; 1 << 16];
    let mut count = 0_u64;
    loop {
        match file.read(&mut chunk) {
            Ok(0) => return Ok(count),
            Ok(read) => {
                let feeds = chunk[..read].iter().filter(|&&byte| byte == b'\n').count();
                count = count.saturating_add(u64::try_from(feeds).unwrap_or(u64::MAX));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(format!("is not read to its end: {error}")),
        }
    }
}

/// `row` gives the bytes of the row file at `path`, read through the one descriptor of
/// [`opened`].
///
/// # Errors
///
/// `row` propagates errors from [`opened`], includes the system error for a failed read, and
/// refuses a file of more than [`ROW_BYTES`] bytes.
fn row(path: &Path) -> Result<Vec<u8>, String> {
    let mut held = Vec::new();
    opened(path)?
        .take(ROW_BYTES + 1)
        .read_to_end(&mut held)
        .map_err(|error| format!("is not read to its end: {error}"))?;
    if u64::try_from(held.len()).is_ok_and(|read| read <= ROW_BYTES) {
        Ok(held)
    } else {
        Err(format!(
            "holds more than {ROW_BYTES} bytes, where a count of lines and one line feed take 21 \
             at most"
        ))
    }
}

/// `named` gives `bytes` as the path they spell, or pushes onto `found` one line that names the
/// path, with `kind` for what it is, where the bytes are no UTF-8.
fn named(bytes: Vec<u8>, kind: &str, found: &mut Vec<String>) -> Option<String> {
    match String::from_utf8(bytes) {
        Ok(path) => Some(path),
        Err(error) => {
            let shown = String::from_utf8_lossy(error.as_bytes());
            found.push(format!(
                "{}: {kind} whose path is no UTF-8, which the case does not read",
                shown.escape_debug()
            ));
            None
        }
    }
}

/// The test lists the checkout's tracked Python files and the tracked files under the rows
/// directory, skips the count or read for paths with invalid UTF-8, and fails with one line for
/// each fault of [`faults`] and one for each path it cannot name or count. A Python file it
/// cannot count enters the comparison with a count of 0, so the comparison judges whether a row
/// file names it and the path's own line says why it was not counted.
#[test]
fn each_tracked_python_file_has_a_row_and_holds_at_most_the_row_s_lines() {
    let top = top();
    let tracked = tracked(&top);
    let mut found = Vec::new();
    let mut listed = Vec::new();
    for bytes in tracked.python {
        let Some(path) = named(bytes, "a tracked Python file", &mut found) else {
            continue;
        };
        let count = counted(&top.join(&path)).unwrap_or_else(|reason| {
            found.push(format!("{}: {reason}", path.escape_debug()));
            0
        });
        listed.push((path, count));
    }
    let mut rows: Vec<Row> = Vec::new();
    for bytes in tracked.rows {
        let mut whole = ROWS.as_bytes().to_vec();
        whole.extend(bytes);
        let Some(path) = named(whole, "a tracked file under rows/", &mut found) else {
            continue;
        };
        let held = row(&top.join(&path));
        rows.push((path[ROWS.len()..].to_owned(), held));
    }
    found.extend(faults(&listed, &rows));
    assert!(
        found.is_empty(),
        "the {} tracked Python files differ from the {} tracked files under {ROWS}; \
         docs/DECISIONS.md states under \"Tooling\" when a change deletes, lowers, raises or adds \
         a row file:\n{}",
        listed.len(),
        rows.len(),
        found.join("\n")
    );
}

/// A directory of mode 0700 under a fresh name in the cases' scratch root. Drop removes it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = crate::scratch_support::scratch_root();
        let made = kestrike_tools::temp_dir::make_temp_dir("python-lines-", root);
        Self(made.expect("the scratch directory is made"))
    }

    /// `file` creates the file `name` exclusively, writes `bytes` to it and returns its path.
    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        use std::io::Write;
        let path = self.0.join(name);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        file.write_all(bytes).expect("the file is written");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let removed = std::fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            removed.expect("the case's scratch directory is removed");
        }
    }
}

#[test]
fn a_file_s_count_is_the_number_of_its_line_feed_bytes() {
    let scratch = Scratch::new();
    let long = b"x\n".repeat(100_000);
    for (name, bytes, count) in [
        ("empty", &b""[..], 0),
        ("one", b"a = 1\n", 1),
        ("open", b"a = 1\nb = 2", 1),
        ("feeds", b"\n\n\n", 3),
        ("returns", b"a\r\nb\rc\r\n", 2),
        ("bytes", b"\xff\n\0\n", 2),
        ("long", &long[..], 100_000),
    ] {
        assert_eq!(counted(&scratch.file(name, bytes)), Ok(count), "{name}");
    }
}

#[test]
fn a_link_a_directory_and_an_absent_file_are_refused_each_with_its_sentence() {
    let scratch = Scratch::new();
    let target = scratch.file("target", b"a = 1\n");
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&target, &link).expect("the link is made");
    let refused = "is a symbolic link, which the case does not follow".to_owned();
    assert_eq!(counted(&link), Err(refused.clone()));
    assert_eq!(row(&link), Err(refused.clone()));
    let dangling = scratch.0.join("dangling");
    std::os::unix::fs::symlink("absent", &dangling).expect("the link is made");
    assert_eq!(counted(&dangling), Err(refused));
    let directory = scratch.0.join("directory");
    std::fs::create_dir(&directory).expect("the directory is made");
    assert_eq!(counted(&directory), Err("is no regular file".to_owned()));
    let absent = counted(&scratch.0.join("absent-file")).expect_err("no file stands there");
    assert!(absent.starts_with("is not opened: "), "{absent}");
    assert_eq!(row(&directory), Err("is no regular file".to_owned()));
}

#[test]
fn a_row_file_s_bytes_are_read_whole_up_to_the_bound_and_refused_past_it() {
    let scratch = Scratch::new();
    for (name, bytes) in [
        ("empty", &b""[..]),
        ("count", b"7437\n"),
        ("open", b"7437"),
        ("bytes", b"\xff\0\n"),
        ("full", &[b'1'; 64]),
    ] {
        assert_eq!(
            row(&scratch.file(name, bytes)),
            Ok(bytes.to_vec()),
            "{name}"
        );
    }
    let refused =
        "holds more than 64 bytes, where a count of lines and one line feed take 21 at most";
    for (name, bytes) in [("over", vec![b'1'; 65]), ("long", b"1\n".repeat(100_000))] {
        assert_eq!(
            row(&scratch.file(name, &bytes)),
            Err(refused.to_owned()),
            "{name}"
        );
    }
}
