//! Frozen cases supplement the family recordings at the run table boundary.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, mpsc};
use std::time::{Duration, Instant};

use super::case_tests::{array, fields, object, pairs, text};
use super::traces::{LIMIT, whole};
use super::{Case, DISPATCH, RUN_TABLE, names_tests, recorded_tests};
use crate::json::{self, Value};
use crate::ownership::{Opened, PathError, open_regular};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("sweep_recorded.json");
const PROGRAM: &str = include_str!("watermark_check_recorded.json");
const TRACES: &str = include_str!("traces_recorded.json");
const TENURE_WRITER: &str = include_str!("../../tests/tenure_fixtures_program_recorded.json");
const WRITER_COMMIT: &str = "4494d456b96cb52fcb07f995ac13388bd4719ed1";
const FROZEN_COMMIT: &str = "89124748728a9a149164b043544583082d89f2f3";
const OVER_COMMIT: &str = "0bfaba22bc25f1423b80b7ae1a0d2228402707c0";
const RUNNER_BLOB: &str = "8747df080ea10438b2836b802fe1524cc37038d0";
/// `OVER_COMMIT` holds these blob IDs for the watermark model and check program.
const OVER_WATERMARK: [(&str, &str); 2] = [
    (
        "quint/watermark.qnt",
        "b8e4bff16e6953810bff6cfff55adac33cfc88aa",
    ),
    (
        "quint/watermark_check.py",
        "fd0a2dccd819a873031649655fdb0cd70d915ec1",
    ),
];
/// `OVER_COMMIT` holds these blob IDs for the six other paths of the overlay.
const OVER_OTHERS: [(&str, &str); 6] = [
    (
        "quint/join_check.py",
        "77f91bf5fcce4a45f8a764fa25719ee92ad4e3d7",
    ),
    (
        "quint/joins.qnt",
        "6e0766427d208b306860e9341c89b018fa850242",
    ),
    (
        "quint/preserve.qnt",
        "dfab7f6a97d35f712bcc14be6aa22c36dac5e54d",
    ),
    (
        "quint/preserve_check.py",
        "5a68f5d4ecce2706de7169b62ccec3b2192ac13b",
    ),
    (
        "quint/suffix.qnt",
        "54790127e25dac81b54c3fdfbb7812527b3c68bd",
    ),
    (
        "quint/suffix_check.py",
        "470c4c1ec6b82bcc86154e779538364ed708b53b",
    ),
];
static BLOBS: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    recorded_tests::blobs(DOCUMENT)
        .unwrap()
        .into_iter()
        .collect()
});
static OVER: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    let doc = json::parse_unique(DOCUMENT).unwrap();
    let over = object(get(get(&doc, "recorded"), "over"));
    assert_eq!(text(over.get("commit").unwrap()), OVER_COMMIT);
    let paths: Vec<_> = array(over.get("paths").unwrap()).iter().map(text).collect();
    let blobs: BTreeMap<_, _> = object(over.get("blobs").unwrap())
        .iter()
        .map(|(path, id)| (path.to_str().unwrap().to_owned(), text(id).to_owned()))
        .collect();
    assert!(blobs.keys().map(String::as_str).eq(paths.iter().copied()));
    assert!(blobs.iter().all(|(path, id)| BLOBS[path] != *id));
    blobs
});

/// For a path in `recorded.over.changed`, the sweep recording holds the blob ID of that path's changed text.
/// For the other paths in `recorded.over.paths` it holds the blob ID from `OVER_COMMIT`, and for every other
/// path the blob ID from `FROZEN_COMMIT`.
pub(super) fn frozen_blob(path: &str) -> &'static str {
    OVER.get(path).unwrap_or_else(|| &BLOBS[path])
}

fn holds_its_program(document: &str, path: &str, (commit, base): (&str, &str), named: &str) {
    let doc = json::parse_unique(document).unwrap();
    let head = get(&doc, "recorded");
    assert_eq!(text(get(head, "path")), path);
    let over = get(head, "over");
    assert_eq!(text(get(over, "commit")), commit);
    assert_eq!(text(get(over, "blob")), base);
    let lines = array(get(&doc, "lines"));
    assert!(!lines.is_empty());
    let mut program = String::new();
    for line in lines {
        let line = text(line);
        assert!(!line.contains(['\n', '\r']), "{line:?}");
        program.push_str(line);
        program.push('\n');
    }
    let id = blob_id::<sha1::Sha1>(program.as_bytes());
    assert_eq!(id, text(get(head, "blob")));
    assert_eq!(id, named);
    assert_ne!(id, base);
}

#[test]
fn the_program_document_holds_the_text_of_the_blob_the_recordings_name() {
    let (path, second) = OVER_WATERMARK[1];
    holds_its_program(PROGRAM, path, (OVER_COMMIT, second), frozen_blob(path));
}

#[test]
fn the_tenure_writer_s_document_holds_the_text_of_the_blob_the_traces_recording_names() {
    let path = "quint/tenure_fixtures.py";
    let traces = json::parse_unique(TRACES).unwrap();
    let again = array(get(get(&traces, "recorded"), "again"));
    let named: Vec<&str> = (again.iter())
        .filter_map(|entry| object(get(entry, "blobs")).get(path).map(text))
        .collect();
    let [named] = named[..] else {
        panic!("one entry of the recording names the writer: {named:?}");
    };
    let base = (WRITER_COMMIT, frozen_blob(path));
    holds_its_program(TENURE_WRITER, path, base, named);
}

pub(super) fn source_blob(top: &Path, path: &str) -> Result<String, String> {
    read_blob(top, path, |path| {
        path.ends_with(".py")
            .then(|| BLOBS.get(path).cloned())
            .flatten()
    })
}

/// `read_blob` hashes the bytes that [`read_bytes`] would return, and passes the caller's `missing`
/// callback to `held` where `read_bytes` passes `|_| None`.
pub(super) fn read_blob(
    top: &Path,
    path: &str,
    missing: impl FnOnce(&str) -> Option<String>,
) -> Result<String, String> {
    let full = top.join(path);
    blob_of(&full, path, open_regular(&full), missing)
}

pub(super) fn read_bytes(top: &Path, path: &str) -> Result<Vec<u8>, String> {
    let full = top.join(path);
    held(&full, path, open_regular(&full), |_| None, |bytes| bytes)
}

pub(super) fn path_bytes(file: &Path) -> Result<Vec<u8>, String> {
    let path = file.to_string_lossy();
    held(file, &path, open_regular(file), |_| None, |bytes| bytes)
}

pub(super) fn source_text(top: &Path, path: &str) -> String {
    let bytes = read_bytes(top, path).unwrap_or_else(|refusal| panic!("{refusal}"));
    String::from_utf8(bytes).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// `staged` copies a checkout file into scratch through the bounded reader: it refuses a FIFO, a
/// symbolic link or a file past [`LIMIT`] at `from/file` before attempting to create `into/file`.
pub(super) fn staged(from: &Path, file: impl AsRef<OsStr>, into: &Path) -> Result<(), String> {
    let file = file.as_ref();
    let bytes = checked(from, file)?;
    copied(&into.join(file), &bytes)
}

/// `restaged` applies the same source checks as [`staged`]. A refused source leaves `into/file`
/// as it stood. The rename replaces a link at `into/file` and leaves the link's target as it
/// stands.
pub(super) fn restaged(from: &Path, file: &str, into: &Path) -> Result<(), String> {
    let bytes = checked(from, OsStr::new(file))?;
    let fresh = into.join(format!("{file}.restaging"));
    copied(&fresh, &bytes)?;
    let target = into.join(file);
    fs::rename(&fresh, &target).map_err(|error| {
        let removed = fs::remove_file(&fresh).map_or_else(
            |left| format!("; {}: {left}", fresh.display()),
            |()| String::new(),
        );
        format!("{}: {error}{removed}", target.display())
    })
}

/// `checked` accepts only a regular file at `from/file` and bounds its read by [`LIMIT`].
fn checked(from: &Path, file: &OsStr) -> Result<Vec<u8>, String> {
    let name = Path::new(file).to_string_lossy();
    if !crate::paths::single(file) {
        return Err(format!("{name}: not a single file name"));
    }
    let entry =
        fs::symlink_metadata(from.join(file)).map_err(|error| format!("{name}: {error}"))?;
    if !entry.is_file() {
        return Err(format!("{name}: not a regular file"));
    }
    unfollowed(from, file)
}

/// The entry at `from/file` can change between [`checked`]'s regular-file check and the open.
fn unfollowed(from: &Path, file: &OsStr) -> Result<Vec<u8>, String> {
    let full = from.join(file);
    let name = Path::new(file).to_string_lossy();
    let opened = match super::traces::open_for_read(&full) {
        Ok(opened) => Ok(Opened::File(opened)),
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => Ok(Opened::Other),
        Err(error) => Err(PathError::new(&full, error)),
    };
    held(&full, &name, opened, |_| None, |bytes| bytes)
}

/// `copied` preserves an existing `target`. If cleanup after a write failure also fails, `copied`
/// reports both errors.
fn copied(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut copy = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|error| format!("{}: {error}", target.display()))?;
    copy.write_all(bytes).map_err(|error| {
        let removed =
            fs::remove_file(target).map_or_else(|left| format!("; {left}"), |()| String::new());
        format!("{}: {error}{removed}", target.display())
    })
}

fn blob_of(
    full: &Path,
    path: &str,
    opened: Result<Opened, PathError>,
    missing: impl FnOnce(&str) -> Option<String>,
) -> Result<String, String> {
    held(full, path, opened, missing, |bytes| {
        blob_id::<sha1::Sha1>(&bytes)
    })
}

/// `held` passes the bytes of the open regular file to `read`. It refuses `Opened::Other` as
/// `{path}: not a regular file`, and [`whole`] refuses a file past [`LIMIT`], bytes past the measured
/// size and a failed read. After `Opened::Absent` or a `NotFound` open, `held` calls `missing(path)`
/// only if `fs::symlink_metadata` of `full` also reports `NotFound`; an entry that stands at that
/// check, a dangling link included, is an error.
fn held<T>(
    full: &Path,
    path: &str,
    opened: Result<Opened, PathError>,
    missing: impl FnOnce(&str) -> Option<T>,
    read: impl FnOnce(Vec<u8>) -> T,
) -> Result<T, String> {
    let fallback = |stands: String| match fs::symlink_metadata(full) {
        Err(gone) if gone.kind() == io::ErrorKind::NotFound => {
            missing(path).ok_or_else(|| format!("{path}: {gone}"))
        }
        Err(other) => Err(format!("{path}: {other}")),
        Ok(_) => Err(stands),
    };
    let file = match opened {
        Ok(Opened::File(file)) => file,
        Ok(Opened::Other) => return Err(format!("{path}: not a regular file")),
        Ok(Opened::Absent) => return fallback(format!("{path}: absent")),
        Err(error) if error.error().kind() == io::ErrorKind::NotFound => {
            return fallback(format!("{path}: {}", error.error()));
        }
        Err(error) => return Err(format!("{path}: {}", error.error())),
    };
    let bytes = whole(&file, Path::new(path)).map_err(|refusal| refusal.to_string())?;
    Ok(read(bytes))
}

const FIFO_READS: Duration = Duration::from_secs(10);

const FIFO_START: Duration = Duration::from_secs(10);

#[test]
fn a_source_that_is_a_fifo_fails_before_its_read() {
    let scratch = Scratch::new("source-blob-fifo");
    fs::write(scratch.0.join("model.qnt"), b"module m {}\n").unwrap();
    assert_eq!(
        source_blob(&scratch.0, "model.qnt"),
        Ok(blob_id::<sha1::Sha1>(b"module m {}\n"))
    );
    let recorded = |_: &str| Some("recorded".to_owned());
    assert_eq!(
        read_blob(&scratch.0, "missing.qnt", recorded),
        Ok("recorded".into())
    );
    let path = scratch.0.join("fifo.qnt");
    let fifo = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call, which keeps no pointer.
    let made = unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", io::Error::last_os_error());
    #[cfg(target_os = "linux")]
    let mut at_fifo = crate::control_text::roots_tests::watched(&path);
    let top = scratch.0.clone();
    let into = scratch.0.join("staged");
    fs::create_dir(&into).unwrap();
    let empty = into.clone();
    let case = "a_source_that_is_a_fifo_fails_before_its_read";
    let reads = answered_within(&path, case, move || {
        [
            source_blob(&top, "fifo.qnt"),
            read_blob(&top, "fifo.qnt", recorded),
            read_bytes(&top, "fifo.qnt").map(|bytes| format!("{} bytes", bytes.len())),
            staged(&top, "fifo.qnt", &into).map(|()| "staged".to_owned()),
        ]
    });
    let refused = Err("fifo.qnt: not a regular file".to_owned());
    assert_eq!(
        reads,
        [refused.clone(), refused.clone(), refused.clone(), refused]
    );
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
    #[cfg(target_os = "linux")]
    assert_eq!(crate::control_text::roots_tests::opens(&mut at_fifo), 0);
    let top = scratch.0.clone();
    let late = answered_within(&path, case, move || {
        unfollowed(&top, OsStr::new("fifo.qnt")).map(|_| ())
    });
    assert_eq!(late, Err("fifo.qnt is no regular file".into()));
    // A reader that reads ahead of its kind test takes the queued byte.
    let mut queue = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
        .unwrap();
    queue.write_all(b"q").unwrap();
    let top = scratch.0.clone();
    let queued = answered_within(&path, case, move || {
        unfollowed(&top, OsStr::new("fifo.qnt")).map(|_| ())
    });
    assert_eq!(queued, Err("fifo.qnt is no regular file".into()));
    let mut kept = [0; 2];
    let read = queue.read(&mut kept).map(|count| kept[..count].to_vec());
    assert_eq!(read.map_err(|error| error.kind()), Ok(b"q".to_vec()));
}

/// After the `FIFO_READS` timeout, `FIFO_RELEASE` sets the deadline for release attempts.
const FIFO_RELEASE: Duration = Duration::from_secs(10);

/// A successful writer open lets `worker` complete a blocked FIFO open; closing the last writer
/// lets a read from the empty FIFO return EOF.
fn released(path: &Path, worker: &std::thread::JoinHandle<()>) -> bool {
    let end = Instant::now() + FIFO_RELEASE;
    while !worker.is_finished() && Instant::now() < end {
        let _ = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path);
        std::thread::sleep(Duration::from_millis(10));
    }
    worker.is_finished()
}

pub(super) fn answered_within<T: Send + 'static>(
    source: &Path,
    state: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (started, starts) = mpsc::channel();
    let (answered, answers) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = started.send(Instant::now());
        let _ = answered.send(work());
    });
    let Ok(start) = starts.recv_timeout(FIFO_START) else {
        panic!("{state}: the worker gave no start within {FIFO_START:?}");
    };
    let left = (start + FIFO_READS).saturating_duration_since(Instant::now());
    match answers.recv_timeout(left) {
        Ok(result) => {
            worker.join().unwrap();
            result
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => match worker.join() {
            Err(payload) => std::panic::resume_unwind(payload),
            Ok(()) => panic!("{state}: the worker gave no result"),
        },
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let released = released(source, &worker);
            panic!(
                "{state}: the worker gave no result within {FIFO_READS:?} of its start; the \
                 worker ended within {FIFO_RELEASE:?} of the release: {released}"
            );
        }
    }
}

#[test]
fn the_recorded_blob_stands_for_a_script_the_tree_does_not_hold_alone() {
    let scratch = Scratch::new("source-blob-fallback");
    fs::write(scratch.0.join("model.qnt"), b"module m {}\n").unwrap();
    let recorded = |_: &str| Some("recorded".to_owned());
    // `blob_of` uses the recorded blob if a regular file disappears between the status read and the open, or if the metadata recheck returns `NotFound`.
    let gone = scratch.0.join("gone.py");
    let opened = Err(PathError::new(&gone, io::ErrorKind::NotFound.into()));
    assert_eq!(
        blob_of(&gone, "gone.py", opened, recorded),
        Ok("recorded".into())
    );
    assert_eq!(
        blob_of(
            &scratch.0.join("model.qnt"),
            "model.qnt",
            Ok(Opened::Absent),
            recorded
        ),
        Err("model.qnt: absent".into())
    );
    // `read_blob` propagates `ENOTDIR` when a regular file appears as a parent path component.
    let below = io::Error::from_raw_os_error(libc::ENOTDIR);
    assert_eq!(
        read_blob(&scratch.0, "model.qnt/inner.py", recorded),
        Err(format!("model.qnt/inner.py: {below}"))
    );
    // `source_blob` consults `BLOBS` only for missing paths ending in `.py`.
    assert!(BLOBS.contains_key("quint/put.qnt"));
    let missing = io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(
        source_blob(&scratch.0, "quint/put.qnt"),
        Err(format!("quint/put.qnt: {missing}"))
    );
}

#[test]
fn a_blob_of_more_than_a_mebibyte_is_hashed_whole() {
    let scratch = Scratch::new("source-blob-long");
    let long = vec![b'm'; (1 << 20) + 1];
    fs::write(scratch.0.join("long.qnt"), &long).unwrap();
    assert_eq!(
        source_blob(&scratch.0, "long.qnt"),
        Ok(blob_id::<sha1::Sha1>(&long))
    );
}

#[test]
fn an_entry_that_stands_at_the_path_takes_no_recorded_blob() {
    let scratch = Scratch::new("source-blob-stands");
    let recorded = |_: &str| Some("recorded".to_owned());
    let model = scratch.0.join("model.qnt");
    fs::write(&model, b"module m {}\n").unwrap();
    let found = io::Error::from(io::ErrorKind::NotFound);
    let opened = Err(PathError::new(&model, io::ErrorKind::NotFound.into()));
    assert_eq!(
        blob_of(&model, "model.qnt", opened, recorded),
        Err(format!("model.qnt: {found}"))
    );
    // `open_regular` follows the dangling link and reports `Opened::Absent`.
    std::os::unix::fs::symlink("nowhere.py", scratch.0.join("dangling.py")).unwrap();
    assert_eq!(
        read_blob(&scratch.0, "dangling.py", recorded),
        Err("dangling.py: absent".into())
    );
}

#[test]
fn a_blob_past_the_bound_or_longer_than_its_size_is_refused() {
    let scratch = Scratch::new("source-blob-bound");
    let big = fs::File::create(scratch.0.join("big.qnt")).unwrap();
    big.set_len(LIMIT).unwrap();
    let bound = vec![0; usize::try_from(LIMIT).unwrap()];
    assert_eq!(
        source_blob(&scratch.0, "big.qnt"),
        Ok(blob_id::<sha1::Sha1>(&bound))
    );
    big.set_len(LIMIT + 1).unwrap();
    assert_eq!(
        source_blob(&scratch.0, "big.qnt"),
        Err(format!("big.qnt holds more than {LIMIT} bytes"))
    );
    assert_eq!(
        read_bytes(&scratch.0, "big.qnt"),
        Err(format!("big.qnt holds more than {LIMIT} bytes"))
    );
    let into = scratch.0.join("staged");
    fs::create_dir(&into).unwrap();
    assert_eq!(
        staged(&scratch.0, "big.qnt", &into),
        Err(format!("big.qnt holds more than {LIMIT} bytes"))
    );
    assert_eq!(fs::read_dir(&into).unwrap().count(), 0);
    big.set_len(LIMIT).unwrap();
    assert_eq!(
        read_bytes(&scratch.0, "big.qnt").map(|bytes| bytes.len()),
        Ok(bound.len())
    );
    // A descriptor opened for writing alone passes the size check and fails at its read.
    let full = scratch.0.join("model.qnt");
    fs::write(&full, b"module m {}\n").unwrap();
    let shut = fs::OpenOptions::new().write(true).open(&full).unwrap();
    let refused = io::Error::from_raw_os_error(libc::EBADF).to_string();
    let refused = refused.split(" (os error").next().unwrap();
    assert_eq!(
        blob_of(&full, "model.qnt", Ok(Opened::File(shut)), |_| None),
        Err(format!("model.qnt cannot be read: {refused}"))
    );
    // `/proc/self/status` reports a size of 0 but yields bytes when read.
    #[cfg(target_os = "linux")]
    if fs::metadata("/proc/self/status").is_ok_and(|status| status.len() == 0) {
        let status = Path::new("/proc/self/status");
        let opened = Ok(Opened::File(fs::File::open(status).unwrap()));
        assert_eq!(
            blob_of(status, "status", opened, |_| None),
            Err("status grew while it was read".into())
        );
    }
}

#[test]
fn a_staged_copy_holds_the_source_bytes_and_refuses_a_link() {
    let scratch = Scratch::new("staged-copy");
    let into = scratch.0.join("staged");
    fs::create_dir(&into).unwrap();
    fs::write(scratch.0.join("model.qnt"), b"module m {}\n\xff").unwrap();
    assert_eq!(staged(&scratch.0, "model.qnt", &into), Ok(()));
    assert_eq!(
        fs::read(into.join("model.qnt")).unwrap(),
        b"module m {}\n\xff"
    );
    std::os::unix::fs::symlink("model.qnt", scratch.0.join("link.qnt")).unwrap();
    assert_eq!(
        staged(&scratch.0, "link.qnt", &into),
        Err("link.qnt: not a regular file".into())
    );
    assert!(!into.join("link.qnt").exists());
    // The source entry can change between `checked`'s regular-file check and `unfollowed`'s open.
    assert_eq!(
        unfollowed(&scratch.0, OsStr::new("link.qnt")).map(|_| ()),
        Err("link.qnt: not a regular file".into())
    );
    let raw = OsStr::from_bytes(b"m\xff.qnt");
    fs::write(scratch.0.join(raw), b"module raw {}\n").unwrap();
    assert_eq!(staged(&scratch.0, raw, &into), Ok(()));
    assert_eq!(fs::read(into.join(raw)).unwrap(), b"module raw {}\n");
    let missing = staged(&scratch.0, "missing.qnt", &into).unwrap_err();
    assert!(missing.starts_with("missing.qnt: "), "{missing}");
    let taken = io::Error::from_raw_os_error(libc::EEXIST);
    assert_eq!(
        staged(&scratch.0, "model.qnt", &into),
        Err(format!("{}: {taken}", into.join("model.qnt").display()))
    );
}

#[test]
fn a_staged_name_of_more_than_one_file_name_is_refused_before_any_copy() {
    let scratch = Scratch::new("staged-name");
    let from = scratch.0.join("checkout");
    let deep = scratch.0.join("deep");
    let into = deep.join("staged");
    fs::create_dir(&from).unwrap();
    fs::create_dir_all(&into).unwrap();
    let outside = scratch.0.join("escape.qnt");
    fs::write(&outside, b"module outside {}\n").unwrap();
    let absolute = outside.to_str().unwrap().to_owned();
    let entries = |directory: &Path| fs::read_dir(directory).unwrap().count();
    for name in [
        "../escape.qnt",
        absolute.as_str(),
        "",
        ".",
        "sub/escape.qnt",
    ] {
        let refusal = format!("{name}: not a single file name");
        assert_eq!(staged(&from, name, &into), Err(refusal.clone()), "{name:?}");
        assert_eq!(restaged(&from, name, &into), Err(refusal), "{name:?}");
        let held = (entries(&into), entries(&deep), entries(&scratch.0));
        assert_eq!(held, (0, 1, 3), "{name:?}");
        let kept = fs::read(&outside).unwrap();
        assert_eq!(kept, b"module outside {}\n", "{name:?}");
    }
}

/// On source refusal, `restaged` preserves the staged copy byte for byte as the directory's sole
/// entry. On success, `restaged` replaces the destination entry with a regular file containing
/// the source bytes. If the entry was a symlink, its target retains its bytes. If
/// `model.qnt.restaging` exists, `restaged` returns an error and preserves the bytes of both
/// `model.qnt.restaging` and `model.qnt`.
#[test]
fn a_refused_source_leaves_the_earlier_copy_as_it_stood() {
    let scratch = Scratch::new("restaged-refused");
    let from = scratch.0.join("checkout");
    let into = scratch.0.join("staged");
    fs::create_dir(&from).unwrap();
    fs::create_dir(&into).unwrap();
    let copy = into.join("model.qnt");
    let earlier = b"module earlier {}\n\xff";
    fs::write(&copy, earlier).unwrap();
    let source = from.join("model.qnt");
    let names = |directory: &Path| {
        let mut names: Vec<_> = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort_unstable();
        names
    };
    let refusals: [(&str, &dyn Fn()); 4] = [
        ("missing", &|| ()),
        ("link", &|| {
            fs::write(from.join("other.qnt"), b"module other {}\n").unwrap();
            std::os::unix::fs::symlink("other.qnt", &source).unwrap();
        }),
        ("fifo", &|| {
            let fifo = CString::new(source.as_os_str().as_bytes()).unwrap();
            // SAFETY: `fifo` is a NUL-terminated path that outlives the call, which keeps no pointer.
            let made = unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) };
            assert_eq!(made, 0, "{}", io::Error::last_os_error());
        }),
        ("past the limit", &|| {
            let big = fs::File::create(&source).unwrap();
            big.set_len(LIMIT + 1).unwrap();
        }),
    ];
    for (state, plant) in refusals {
        plant();
        #[cfg(target_os = "linux")]
        let mut at_fifo =
            (state == "fifo").then(|| crate::control_text::roots_tests::watched(&source));
        let (staged_from, staged_into) = (from.clone(), into.clone());
        let restage = move || restaged(&staged_from, "model.qnt", &staged_into);
        let refusal = answered_within(&source, state, restage).expect_err(state);
        #[cfg(target_os = "linux")]
        if let Some(at_fifo) = &mut at_fifo {
            assert_eq!(crate::control_text::roots_tests::opens(at_fifo), 0);
        }
        if matches!(state, "link" | "fifo") {
            assert_eq!(refusal, "model.qnt: not a regular file", "{state}");
        }
        assert!(refusal.starts_with("model.qnt"), "{state}: {refusal}");
        assert_eq!(fs::read(&copy).unwrap(), earlier, "{state}");
        assert_eq!(names(&into), ["model.qnt"], "{state}");
        let _ = fs::remove_file(&source);
    }
    fs::write(&source, b"module later {}\n").unwrap();
    assert_eq!(restaged(&from, "model.qnt", &into), Ok(()));
    assert_eq!(fs::read(&copy).unwrap(), b"module later {}\n");
    assert_eq!(names(&into), ["model.qnt"]);
    fs::remove_file(&copy).unwrap();
    fs::write(into.join("target.qnt"), b"module target {}\n").unwrap();
    std::os::unix::fs::symlink("target.qnt", &copy).unwrap();
    assert_eq!(restaged(&from, "model.qnt", &into), Ok(()));
    assert!(fs::symlink_metadata(&copy).unwrap().is_file());
    assert_eq!(fs::read(&copy).unwrap(), b"module later {}\n");
    assert_eq!(
        fs::read(into.join("target.qnt")).unwrap(),
        b"module target {}\n"
    );
    let taken = into.join("model.qnt.restaging");
    fs::write(&taken, b"taken").unwrap();
    let exists = io::Error::from_raw_os_error(libc::EEXIST);
    assert_eq!(
        restaged(&from, "model.qnt", &into),
        Err(format!("{}: {exists}", taken.display()))
    );
    assert_eq!(fs::read(&taken).unwrap(), b"taken");
    assert_eq!(fs::read(&copy).unwrap(), b"module later {}\n");
    fs::remove_file(&taken).unwrap();
    fs::remove_file(&copy).unwrap();
    fs::create_dir(&copy).unwrap();
    let directory = io::Error::from_raw_os_error(libc::EISDIR);
    assert_eq!(
        restaged(&from, "model.qnt", &into),
        Err(format!("{}: {directory}", copy.display()))
    );
    assert_eq!(names(&into), ["model.qnt", "target.qnt"]);
}

#[test]
fn the_recording_binds_every_frozen_script() {
    let doc = json::parse_unique(DOCUMENT).unwrap();
    let head = get(&doc, "recorded");
    assert_eq!(text(get(head, "commit")), FROZEN_COMMIT);
    assert_eq!(text(get(head, "blob")), RUNNER_BLOB);
    assert_eq!(text(get(head, "python")), "3.9.25");
    assert_eq!(frozen_blob("quint/check.py"), RUNNER_BLOB);
    let over = get(head, "over");
    let changed: Vec<_> = array(get(over, "changed")).iter().map(text).collect();
    assert!(changed.iter().all(|path| OVER.contains_key(*path)));
    assert!(changed.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(OVER.values().all(|id| {
        id.len() == 40 && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
    }));
    let second: Vec<_> = OVER_WATERMARK.into_iter().chain(OVER_OTHERS).collect();
    let mut named: Vec<_> = second.iter().map(|(path, _)| *path).collect();
    named.sort_unstable();
    assert!(named.iter().copied().eq(OVER.keys().map(String::as_str)));
    for (path, second) in second {
        assert_eq!(
            frozen_blob(path) != second,
            changed.contains(&path),
            "{path}"
        );
    }
    let scripts: Vec<_> = BLOBS
        .iter()
        .filter(|(path, _)| path.ends_with(".py"))
        .collect();
    assert_eq!(scripts.len(), 49);
    for (path, _) in scripts {
        let name = path.strip_prefix("quint/").unwrap();
        let stem = name.strip_suffix(".py").unwrap();
        assert!(
            !stem.is_empty() && stem.bytes().all(|c| c.is_ascii_lowercase() || c == b'_'),
            "{path}"
        );
    }
}

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn get<'a>(row: &'a Value, key: &str) -> &'a Value {
    object(row).get(key).unwrap()
}

fn identity(row: &Value) -> (&str, &str) {
    let fields = get(row, "fields");
    (text(get(fields, "family")), text(get(fields, "name")))
}

#[test]
fn the_supplement_follows_the_frozen_order_and_replays_each_native_case() {
    let rows = recorded_tests::rows(DOCUMENT, "cases").unwrap();
    assert_eq!(rows.len(), 1534);
    let ids: BTreeSet<_> = rows.iter().map(identity).collect();
    assert_eq!(ids.len(), rows.len());
    let names = names_tests::rows("names");
    let order = names.iter().map(|row| {
        let [family, name] = array(row) else {
            panic!("expected a family and case name: {row:?}");
        };
        (text(family), text(name))
    });
    assert!(
        rows.iter()
            .map(identity)
            .eq(order.filter(|id| ids.contains(id)))
    );

    for row in &rows {
        let declaration = get(row, "fields");
        assert_eq!(object(declaration).len(), 16);
        let case = Case::try_from(fields(declaration)).unwrap();
        let f = case.fields();
        assert!(!array(get(row, "argv")).is_empty(), "{}", f.name);
        assert!(!array(get(row, "texts")).is_empty(), "{}", f.name);
        if f.family == "join" && f.command != super::Command::Typecheck {
            assert!(!text(get(row, "module")).is_empty(), "{}", f.name);
        } else {
            assert_eq!(get(row, "module"), &Value::Null, "{}", f.name);
        }
    }

    let source = source();
    let loaded = DISPATCH.load_cases(&source).unwrap();
    let active = |family| RUN_TABLE.contains(&family);
    let expected = rows.iter().filter(|row| active(identity(row).0));
    let actual = loaded.cases().iter().filter(|case| {
        let f = case.fields();
        active(f.family.as_str()) && ids.contains(&(f.family.as_str(), f.name.as_str()))
    });
    assert_eq!(expected.clone().count(), actual.clone().count());
    let mut departed = 0;
    for (row, case) in expected.zip(actual) {
        let name = &case.fields().name;
        let declaration = get(row, "fields");
        assert_eq!(object(declaration).len(), 16, "{name}");
        let expected = fields(declaration);
        if recorded_tests::departs(case.fields(), &expected).unwrap() {
            departed += 1;
        }
        assert_eq!(
            case.fields().settings.entries(),
            expected.settings.entries(),
            "{name}"
        );
        let argv: Vec<OsString> = array(get(row, "argv"))
            .iter()
            .map(|v| text(v).into())
            .collect();
        assert_eq!(
            loaded
                .command(
                    case,
                    OsStr::new("quint"),
                    Path::new("/evidence"),
                    Some(9999)
                )
                .unwrap(),
            argv,
            "{name}"
        );
        let inputs: Vec<_> = DISPATCH
            .inputs(case, &source)
            .unwrap()
            .into_iter()
            .map(|(path, body)| (path, hexdigest(body.as_bytes())))
            .collect();
        assert_eq!(inputs, pairs(get(row, "texts")), "{name}");
    }
    assert_eq!(departed, 54);
}

#[test]
fn each_declared_family_refuses_the_recorded_settings() {
    let rows = recorded_tests::rows(DOCUMENT, "refusals").unwrap();
    assert_eq!(rows.len(), 180);
    let source = source();
    let mut exercised = 0;
    for (index, row) in rows.iter().enumerate() {
        assert!(!rows[..index].contains(row), "duplicate refusal: {row:?}");
        let case = Case::try_from(fields(get(row, "case"))).unwrap();
        if DISPATCH
            .0
            .iter()
            .any(|(name, _)| *name == case.fields().family)
        {
            let refusal = DISPATCH.inputs(&case, &source).unwrap_err();
            assert_eq!(
                refusal.to_string(),
                text(get(row, "refusal")),
                "probe {index}"
            );
            exercised += 1;
        }
    }
    assert!(exercised > 0);
}
