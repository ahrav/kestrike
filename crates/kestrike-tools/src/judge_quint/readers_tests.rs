//! The cases hold the judge's readers and its writer to files made in a scratch directory: the bytes and
//! the digest of one read, the words of each refusal, and what stands behind a write.

use std::ffi::{CString, OsString};
use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};

use super::readers::{
    finished, finite, joined, read_below, read_bounded, read_json, read_sized, resolved,
    resolved_by, retried, unread, write_output,
};
use crate::fixtures::close;
use crate::genmc::refusal::{Code, Error};
use crate::hit_gate::READ_LIMIT;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::Text;

fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("a path without a NUL byte");
    // SAFETY: `name` is a NUL-terminated string that outlives the call, and `mkfifo` reads it alone.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo: {}", io::Error::last_os_error());
}

fn created(path: &Path) -> File {
    File::options()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn written(path: &Path, bytes: &[u8]) {
    crate::fixtures::fits(bytes.len()).expect("the soft RLIMIT_FSIZE admits the file");
    created(path).write_all(bytes).expect("the file is written");
}

/// The error's class and its text, with `{top}` for the scratch directory and a tool failure as
/// `refused`.
fn worded(error: &Error, scratch: &Path) -> String {
    let class = match error {
        Error::Refusal(refusal) => {
            assert_eq!(refusal.code(), Code::ToolFailure, "{refusal:?}");
            "refused"
        }
        Error::Os(_) => "os",
        Error::Value(_) => "value",
        other => panic!("another class: {other:?}"),
    };
    let top = scratch.to_str().expect("a UTF-8 path");
    format!("{class}: {error}").replace(top, "{top}")
}

fn parsed(bytes: &[u8]) -> Result<(String, String), String> {
    let scratch = Scratch::new("judge-quint-readers");
    written(&scratch.0.join("input.json"), bytes);
    match read_json(&scratch.0, Path::new("input.json")) {
        Ok((object, digest)) => Ok((json::line(&Value::Object(object)), digest)),
        Err(error) => Err(worded(&error, &scratch.0)),
    }
}

#[test]
fn read_json_returns_the_object_with_the_digest_of_its_bytes() {
    let longest = format!(r#"{{"n": {}}}"#, "9".repeat(4300));
    let deepest = format!(r#"{{"a": {}{}}}"#, "[".repeat(900), "]".repeat(900));
    for (text, line) in [
        (
            r#"{"a": [1, 2.5, "x", true, null],"b":{}}"#,
            r#"{"a": [1, 2.5, "x", true, null], "b": {}}"#,
        ),
        (
            r#"{"n": NaN, "m": -Infinity}"#,
            r#"{"n": NaN, "m": -Infinity}"#,
        ),
        (r#"{"n": 1e999}"#, r#"{"n": Infinity}"#),
        (r#"{"a": {"b": 1}, "b": 1}"#, r#"{"a": {"b": 1}, "b": 1}"#),
        (longest.as_str(), &longest),
        (&deepest, &deepest),
    ] {
        let digest = hexdigest(text.as_bytes());
        assert_eq!(parsed(text.as_bytes()), Ok((line.to_owned(), digest)));
    }
}

/// The first object to close that repeats a name ends the read, ahead of a syntax error behind it.
#[test]
fn a_repeated_name_in_one_json_object_is_a_tool_failure() {
    for (text, names) in [
        (
            r#"{"cases": {"safety": {}, "other": {}, "safety": {}}}"#,
            "['safety']",
        ),
        (r#"{"b": 1, "a": 1, "b": 2, "a": 2, "b": 3}"#, "['a', 'b']"),
        (r#"{"b": {"a": 1, "a": 2}, "b": 3}"#, "['a']"),
        (r#"{"a": 1, "\u0061": 2} x"#, "['a']"),
        (
            "{\"\u{e9}\": 1, \"z\": 1, \"\u{e9}\": 2, \"z\": 2}",
            "['z', '\u{e9}']",
        ),
        ("{\"\u{378}\": 1, \"\u{378}\": 2}", "['\u{378}']"),
    ] {
        let sentence =
            format!("refused: unreadable {{top}}/input.json: the object repeats {names}");
        assert_eq!(parsed(text.as_bytes()), Err(sentence));
    }
}

#[test]
fn bytes_that_are_no_json_object_are_a_tool_failure() {
    let lead = "refused: unreadable {top}/input.json: ";
    for text in ["[]", "null", "7"] {
        let sentence = format!("{lead}the JSON root is not an object");
        assert_eq!(parsed(text.as_bytes()), Err(sentence));
    }
    let deep = format!(r#"{{"a": {}{}}}"#, "[".repeat(2000), "]".repeat(2000));
    let long = format!(r#"{{"n": {}}}"#, "9".repeat(4301));
    for bytes in [
        &b""[..],
        b"{",
        b"{} x",
        b"{\"a\": \"x\ty\"}",
        b"\xff{}",
        b"{\"a\": \"\xff\"}",
        b"\xef\xbb\xbf{}",
        deep.as_bytes(),
        long.as_bytes(),
    ] {
        let refusal = parsed(bytes).expect_err("the bytes are refused");
        let words = refusal.strip_prefix(lead).unwrap_or_default();
        assert!(!words.trim().is_empty(), "{refusal}");
    }
}

/// `read_json` names the join of the directory and the path below it, and gives the words of
/// `read_below` for a read that fails.
#[test]
fn a_file_read_json_cannot_read_is_a_tool_failure() {
    let scratch = Scratch::new("judge-quint-readers");
    written(&scratch.0.join("real.json"), b"{}");
    symlink("real.json", scratch.0.join("l.json")).expect("the link is made");
    let slashed = PathBuf::from(format!("{}/", scratch.0.display()));
    for (directory, below, words) in [
        (
            &scratch.0,
            "missing.json",
            "No such file or directory (os error 2)",
        ),
        (
            &slashed,
            "missing.json",
            "No such file or directory (os error 2)",
        ),
        (&scratch.0, "l.json", "l.json is a symbolic link"),
        (&scratch.0, "a\0b", "embedded null byte"),
    ] {
        let error = read_json(directory, Path::new(below)).expect_err("the read fails");
        let sentence = format!("refused: unreadable {{top}}/{below}: {words}");
        assert_eq!(worded(&error, &scratch.0), sentence);
    }
}

#[test]
fn read_below_returns_the_bytes_of_one_read_with_their_digest() {
    let scratch = Scratch::new("judge-quint-readers");
    fs::create_dir_all(scratch.0.join("d/m")).expect("the directories are made");
    symlink("d", scratch.0.join("named")).expect("the link is made");
    written(&scratch.0.join("d/m/f"), b"deep\n");
    written(&scratch.0.join("d/empty"), b"");
    for (directory, below, bytes) in [
        ("", "d/m/f", &b"deep\n"[..]),
        ("d", "empty", b""),
        ("named", "m/f", b"deep\n"),
    ] {
        let read = read_below(&scratch.0.join(directory), Path::new(below));
        let read = read.expect("the file reads");
        assert_eq!(
            (read.bytes(), read.digest()),
            (bytes, hexdigest(bytes).as_str())
        );
    }
}

/// A link at any component is refused wherever it leads, and so is an entry that is no regular file;
/// an entry that is absent or stands where a directory should is the system's error.
#[test]
fn an_entry_that_is_no_regular_file_below_plain_directories_is_refused() {
    let scratch = Scratch::new("judge-quint-readers");
    fs::create_dir_all(scratch.0.join("d/m")).expect("the directories are made");
    written(&scratch.0.join("d/m/f"), b"deep\n");
    fifo(&scratch.0.join("p"));
    for (link, target) in [
        ("l", "d"),
        ("d/l", "m"),
        ("d/m/l", "f"),
        ("dangling", "nowhere"),
        ("loop", "loop"),
    ] {
        symlink(target, scratch.0.join(link)).expect("the link is made");
    }
    for below in [
        "l/m/f",
        "d/l/f",
        "d/m/l",
        "l",
        "dangling",
        "dangling/f",
        "loop",
        "loop/f",
    ] {
        let error = read_below(&scratch.0, Path::new(below)).expect_err("a link");
        let sentence = format!("refused: {below} is a symbolic link");
        assert_eq!(worded(&error, &scratch.0), sentence);
    }
    for (directory, below) in [(&*scratch.0, "d"), (Path::new("/dev"), "null")] {
        let error = read_below(directory, Path::new(below)).expect_err("no regular file");
        let sentence = format!("refused: {below} is no regular file");
        assert_eq!(worded(&error, &scratch.0), sentence);
    }
    for (below, errno) in [
        ("missing", libc::ENOENT),
        ("missing/f", libc::ENOENT),
        ("d/m/f/x", libc::ENOTDIR),
        ("p/x", libc::ENOTDIR),
    ] {
        match read_below(&scratch.0, Path::new(below)) {
            Err(Error::Os(error)) => assert_eq!(error.raw_os_error(), Some(errno), "{below}"),
            other => panic!("{below}: {other:?}"),
        }
    }
}

#[test]
fn resolved_returns_the_path_with_its_links_resolved() {
    let scratch = Scratch::new("judge-quint-readers");
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    fs::create_dir(top.join("real")).expect("the directory is made");
    written(&top.join("real/f"), b"");
    symlink("real", top.join("l")).expect("the link is made");
    symlink("nowhere", top.join("dangling")).expect("the link is made");
    symlink("loop", top.join("loop")).expect("the link is made");
    let below = |path: &str| PathBuf::from(format!("{}/{path}", top.display()));
    for (path, target) in [
        ("real/f", "real/f"),
        ("l", "real"),
        ("/l/./f", "real/f"),
        ("missing", "missing"),
        ("dangling", "nowhere"),
        ("missing/../x", "x"),
    ] {
        assert_eq!(
            resolved(&below(path)).ok(),
            Some(top.join(target)),
            "{path}"
        );
    }
    for path in ["loop", "real/f/x", "/real/f/./x"] {
        let error = resolved(&below(path)).expect_err("the path has no target");
        let lead = format!("refused: {{top}}/{path} cannot be resolved: ");
        let refusal = worded(&error, &top);
        assert!(
            refusal.len() > lead.len() && refusal.starts_with(&lead),
            "{refusal}"
        );
    }
}

#[test]
fn a_nul_behind_a_link_loop_is_refused_only_where_the_walk_reads_it() {
    let scratch = Scratch::new("judge-quint-readers");
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    symlink("loop", top.join("loop")).expect("the self-link");
    File::create(top.join("f")).expect("the file");
    let at = |below: &[u8]| {
        let mut path = top.as_os_str().as_bytes().to_vec();
        path.extend_from_slice(below);
        PathBuf::from(OsString::from_vec(path))
    };
    let looped = at(b"/loop/a\0b/..");
    match resolved(&looped) {
        Err(Error::Refusal(refusal)) => {
            assert_eq!(refusal.code(), Code::ToolFailure);
            let lead = format!("{} cannot be resolved: ", Text::from_os(looped.as_os_str()));
            let words = format!("symlink loop from {}", top.join("loop").display());
            assert_eq!(refusal.reason(), format!("{lead}{words}"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(resolved(&at(b"/loop/a\0b/../..")).ok(), Some(top.clone()));
    assert_eq!(
        resolved(&at(b"/loop/a\0b/../../f")).ok(),
        Some(top.join("f"))
    );
    for read in [&b"/a\0b"[..], b"/loop/a\0b"] {
        match resolved(&at(read)) {
            Err(Error::Value(said)) => assert_eq!(said, "embedded null byte"),
            other => panic!("{other:?}"),
        }
    }
}

/// The largest float is `2^1024 - 2^971`, which is an integer of 309 digits.
#[test]
fn finite_holds_for_a_number_from_zero_through_the_largest_float() {
    let largest = format!("{:.0}", f64::MAX);
    let above = format!("{}9", &largest[..308]);
    assert!(largest.len() == 309 && largest.ends_with('8'), "{largest}");
    let holds = |text: &str| finite(&json::parse(text).expect("a value"));
    for text in [
        "0",
        "-0.0",
        "7",
        "41.0",
        "5e-324",
        "1.7976931348623157e+308",
        &largest,
    ] {
        assert!(holds(text), "{text}");
    }
    for text in [
        "Infinity", "NaN", "-1.0", "-1", "-5e-324", "true", "false", "null", r#""1.0""#, "[]",
        &above,
    ] {
        assert!(!holds(text), "{text}");
    }
}

/// A refused write leaves what stands as it is.
#[test]
fn write_output_creates_or_replaces_the_file_and_refuses_another_entry() {
    let scratch = Scratch::new("judge-quint-readers");
    let report = scratch.0.join("report.json");
    for text in ["{\"code\": 0}\n", "new\n"] {
        write_output(&report, text).expect("the report is written");
        assert_eq!(fs::read_to_string(&report).expect("the report reads"), text);
    }
    fs::create_dir(scratch.0.join("d")).expect("the directory is made");
    symlink("d", scratch.0.join("l")).expect("the link is made");
    symlink("report.json", scratch.0.join("r")).expect("the link is made");
    let refused = |below: &str| {
        let path = PathBuf::from(format!("{}/{below}", scratch.0.display()));
        let error = write_output(&path, "{}\n").expect_err("the write is refused");
        worded(&error, &scratch.0)
    };
    for (below, words) in [
        ("d", "names an existing entry that is not a regular file"),
        ("r", "names an existing entry that is not a regular file"),
        ("d/../x", "holds a `..` step; name the path without one"),
        ("l/x", "lies in '{top}/l', a symbolic link"),
    ] {
        assert_eq!(
            refused(below),
            format!("refused: --output '{{top}}/{below}' {words}")
        );
    }
    let spelled = refused("/l/./x");
    assert_eq!(
        spelled,
        "refused: --output '{top}/l/x' lies in '{top}/l', a symbolic link"
    );
    assert_eq!(refused("a\0b"), "value: embedded null byte");
    assert!(refused("l/a\0b").starts_with("refused: --output "));
    let long = "x".repeat(300);
    for below in ["missing/x", &long] {
        let fault = refused(below);
        assert!(fault.starts_with("os: --output '{top}/"), "{fault}");
    }
    assert_eq!(
        fs::read_to_string(&report).expect("the report reads"),
        "new\n"
    );
    let mut names: Vec<_> = fs::read_dir(&scratch.0)
        .expect("the directory lists")
        .map(|entry| entry.expect("the directory lists").file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["d", "l", "r", "report.json"]);
}

fn held_open(path: &Path) -> File {
    File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .expect("the FIFO opens for reading and writing")
}

fn drained(file: &mut File) -> Vec<u8> {
    let mut buffer = [0u8; 64];
    match file.read(&mut buffer) {
        Ok(count) => buffer[..count].to_vec(),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Vec::new(),
        Err(error) => panic!("the FIFO reads: {error}"),
    }
}

fn refused_with(found: &Result<super::Read, Error>, words: &str) -> bool {
    match found {
        Err(Error::Refusal(refusal)) => {
            refusal.reason() == words && refusal.code() == Code::ToolFailure
        }
        _ => false,
    }
}

#[test]
fn a_fifo_and_a_link_to_one_are_refused_unread() {
    let scratch = Scratch::new("judge-quint-readers");
    let pipe = scratch.0.join("p");
    fifo(&pipe);
    symlink("p", scratch.0.join("l")).expect("the link is made");
    for (below, words) in [("p", "p is no regular file"), ("l", "l is a symbolic link")] {
        let mut held = held_open(&pipe);
        held.write_all(b"held").expect("the FIFO takes the bytes");
        let found = read_below(&scratch.0, Path::new(below));
        assert!(refused_with(&found, words), "{below}: {found:?}");
        assert_eq!(drained(&mut held), b"held", "{below}");
    }
    let mut held = held_open(&pipe);
    held.write_all(b"held").expect("the FIFO takes the bytes");
    let mut reader = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&pipe)
        .expect("the FIFO opens");
    let mut taken = [0u8; 4];
    reader
        .read_exact(&mut taken)
        .expect("the reader takes the bytes");
    assert_eq!(&taken, b"held");
    assert_eq!(drained(&mut held), b"");
}

#[test]
fn the_bound_reads_a_file_of_its_size_and_refuses_one_byte_more() {
    let scratch = Scratch::new("judge-quint-readers");
    written(&scratch.0.join("four"), b"four");
    written(&scratch.0.join("five"), b"fives");
    let read = read_bounded(&scratch.0, Path::new("four"), 4, close).expect("four bytes read");
    assert_eq!(read.bytes(), b"four");
    assert_eq!(read.digest(), hexdigest(b"four"));
    let found = read_bounded(&scratch.0, Path::new("five"), 4, close);
    assert!(
        refused_with(&found, "five is larger than 4 bytes"),
        "{found:?}"
    );
    assert_eq!(READ_LIMIT, 1 << 30);
    crate::fixtures::fits(1_073_741_825).expect("the soft RLIMIT_FSIZE admits the file");
    let sparse = File::create_new(scratch.0.join("sparse")).expect("the file is made");
    sparse.set_len(1_073_741_825).expect("the length is set");
    let found = crate::heap::limited(1 << 16, || read_below(&scratch.0, Path::new("sparse")));
    assert!(
        refused_with(&found, "sparse is larger than 1073741824 bytes"),
        "{found:?}"
    );
}

#[test]
fn a_below_other_than_plain_names_is_a_value_error() {
    let scratch = Scratch::new("judge-quint-readers");
    written(&scratch.0.join("f"), b"f");
    for below in ["", "/f", "a//f", "./f", "a/..", "f/"] {
        let words = format!("{below} is no relative path of plain names");
        match read_below(&scratch.0, Path::new(below)) {
            Err(Error::Value(said)) => assert_eq!(said, words),
            other => panic!("{below}: {other:?}"),
        }
    }
    let read = read_below(&scratch.0, Path::new("f")).expect("a plain name reads");
    assert_eq!(read.into_bytes(), b"f");
}

#[test]
fn a_file_whose_read_passes_the_bound_its_status_reports_is_refused() {
    let found = read_bounded(Path::new("/proc/self"), Path::new("status"), 4, close);
    assert!(
        refused_with(&found, "status is larger than 4 bytes"),
        "{found:?}"
    );
    let read = read_bounded(Path::new("/proc/self"), Path::new("status"), 1 << 20, close)
        .expect("the status reads under a larger bound");
    assert!(read.bytes().len() > 4);
}

#[test]
fn a_fifo_with_no_writer_is_refused_without_waiting() {
    let scratch = Scratch::new("judge-quint-readers");
    fifo(&scratch.0.join("p"));
    let directory = scratch.0.clone();
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let found = read_below(&directory, Path::new("p"));
        sent.send(refused_with(&found, "p is no regular file"))
            .expect("the case waits for the result");
    });
    let refused = received
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("read_below returns within 30 seconds");
    assert!(refused);
}

struct Counted<'d> {
    data: &'d [u8],
    reads: usize,
}

impl io::Read for Counted<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.reads += 1;
        self.data.read(buffer)
    }
}

fn larger() -> Error {
    crate::genmc::refusal::tool_failure("larger".to_owned())
}

#[test]
fn a_reported_size_above_the_bound_is_refused_before_any_read() {
    let mut reader = Counted {
        data: b"fives",
        reads: 0,
    };
    assert!(matches!(
        read_sized(&mut reader, 5, 4, larger),
        Err(Error::Refusal(_))
    ));
    assert_eq!(reader.reads, 0);
    let mut reader = Counted {
        data: b"four",
        reads: 0,
    };
    assert_eq!(
        read_sized(&mut reader, 4, 4, larger).expect("four bytes"),
        b"four"
    );
    assert!(reader.reads > 0);
}

#[test]
fn a_stream_longer_than_its_reported_size_stops_one_byte_past_the_bound() {
    for (bound, length) in [(4usize, 10usize), (10_000, 20_000)] {
        let data = vec![b'x'; length];
        let mut reader = Counted {
            data: &data,
            reads: 0,
        };
        let found = read_sized(&mut reader, 0, bound as u64, larger);
        assert!(
            matches!(found, Err(Error::Refusal(_))),
            "{bound}: {found:?}"
        );
        assert_eq!(reader.data.len(), length - bound - 1, "{bound}");
    }
    let data = [b'x'; 10];
    let mut reader = Counted {
        data: &data,
        reads: 0,
    };
    let found = read_sized(&mut reader, 4, 4, larger);
    assert!(matches!(found, Err(Error::Refusal(_))), "{found:?}");
    assert_eq!(reader.data.len(), 5);
    let data = [b'x'; 4];
    let read = read_sized(&mut &data[..], 0, 4, larger).expect("the bound's bytes");
    assert_eq!(read, data);
}

/// Each `read` of a `Scripted` consumes its next entry in order, copying the bytes or returning the
/// error; an empty vector reads as `Ok(0)`.
struct Scripted(Vec<io::Result<Vec<u8>>>);

impl io::Read for Scripted {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.0.is_empty() {
            return Ok(0);
        }
        let bytes = self.0.remove(0)?;
        buffer[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }
}

#[test]
fn an_interrupted_read_is_read_again_and_another_failed_read_is_an_operating_system_error() {
    let mut reader = Scripted(vec![
        Ok(b"ab".to_vec()),
        Err(io::ErrorKind::Interrupted.into()),
        Ok(b"cd".to_vec()),
    ]);
    let read = read_sized(&mut reader, 0, 8, larger).expect("the bytes around the interruption");
    assert_eq!(read, b"abcd");
    let mut reader = Scripted(vec![
        Ok(b"ab".to_vec()),
        Err(io::Error::from_raw_os_error(libc::EIO)),
        Ok(b"cd".to_vec()),
    ]);
    match read_sized(&mut reader, 0, 8, larger) {
        Err(Error::Os(error)) => assert_eq!(error.raw_os_error(), Some(libc::EIO)),
        other => panic!("{other:?}"),
    }
    assert_eq!(reader.0.len(), 1, "the read after the failure is left");
}

#[test]
fn a_failed_close_takes_the_place_of_a_failed_read_and_of_no_other_outcome() {
    let eio = || io::Error::from_raw_os_error(libc::EIO);
    let ebadf = || io::Error::from_raw_os_error(libc::EBADF);
    let os = |found: Result<Vec<u8>, Error>| match found {
        Err(Error::Os(error)) => error.raw_os_error(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        os(finished(Err(Error::Os(eio())), Err(ebadf()))),
        Some(libc::EBADF)
    );
    assert_eq!(os(finished(Err(Error::Os(eio())), Ok(()))), Some(libc::EIO));
    assert_eq!(
        os(finished(Ok(b"x".to_vec()), Err(ebadf()))),
        Some(libc::EBADF)
    );
    assert!(matches!(
        finished(Err(larger()), Err(ebadf())),
        Err(Error::Refusal(_))
    ));
    assert_eq!(
        finished(Ok(b"x".to_vec()), Ok(())).expect("the bytes"),
        b"x"
    );
}

#[test]
fn a_file_whose_status_passes_the_bound_is_refused_with_its_descriptor_unread() {
    let scratch = Scratch::new("judge-quint-readers");
    written(&scratch.0.join("five"), b"fives");
    written(&scratch.0.join("four"), b"four");
    let offsets = std::cell::RefCell::new(Vec::new());
    let observed = |mut file: File| {
        use std::io::Seek as _;
        offsets.borrow_mut().push(file.stream_position()?);
        close(file)
    };
    let found = read_bounded(&scratch.0, Path::new("five"), 4, observed);
    assert!(
        refused_with(&found, "five is larger than 4 bytes"),
        "{found:?}"
    );
    let read = read_bounded(&scratch.0, Path::new("four"), 4, observed).expect("four bytes");
    assert_eq!(read.bytes(), b"four");
    assert_eq!(*offsets.borrow(), [0, 4]);
}

#[test]
fn a_failed_reservation_of_the_buffers_growth_and_of_read_json_is_an_out_of_memory_error() {
    let unfit = |found: &Result<Vec<u8>, Error>| {
        matches!(found, Err(Error::Os(error))
            if error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none())
    };
    let bytes = vec![b' '; 8192];
    let found = crate::heap::limited(4096, || read_sized(&mut &bytes[..], 0, READ_LIMIT, larger));
    assert!(unfit(&found), "{found:?}");
    let read = read_sized(&mut &bytes[..], 0, READ_LIMIT, larger).expect("the bytes read");
    assert_eq!(read.len(), 8192);
    let scratch = Scratch::new("judge-quint-readers");
    let mut text = b"{\"a\": \"".to_vec();
    text.extend_from_slice(&[b'x'; 1 << 16]);
    text.extend_from_slice(b"\"}");
    written(&scratch.0.join("wide.json"), &text);
    let found = crate::heap::limited(1 << 16, || {
        read_json(&scratch.0, Path::new("wide.json")).map(|_| Vec::new())
    });
    assert!(unfit(&found), "{found:?}");
    let (object, _) = read_json(&scratch.0, Path::new("wide.json")).expect("the object reads");
    assert_eq!(object.len(), 1);
}

#[test]
fn a_failed_reservation_is_an_out_of_memory_error() {
    let bytes = vec![b' '; 1 << 16];
    let found = crate::heap::limited(1 << 12, || {
        read_sized(&mut &bytes[..], 1 << 16, READ_LIMIT, larger)
    });
    assert!(
        matches!(&found, Err(Error::Os(error)) if error.kind() == io::ErrorKind::OutOfMemory),
        "{found:?}"
    );
    let read = read_sized(&mut &bytes[..], 1 << 16, READ_LIMIT, larger).expect("the bytes read");
    assert_eq!(read.len(), 1 << 16);
}

#[test]
fn resolved_walks_again_where_the_first_walk_finds_no_entry() {
    let calls = std::cell::Cell::new(0);
    let walk = |_: &Path| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            Err(io::ErrorKind::NotFound.into())
        } else {
            Ok(PathBuf::from("/again"))
        }
    };
    let found = resolved_by(Path::new("x"), walk).expect("the second walk's path");
    assert_eq!((found, calls.get()), (PathBuf::from("/again"), 2));
    let scratch = Scratch::new("judge-quint-readers");
    let missing = scratch.0.join("missing");
    let calls = std::cell::Cell::new(0);
    let walk = |_: &Path| {
        calls.set(calls.get() + 1);
        Ok(if calls.get() == 1 {
            missing.clone()
        } else {
            PathBuf::from("/again")
        })
    };
    let found = resolved_by(Path::new("x"), walk).expect("the second walk's path");
    assert_eq!((found, calls.get()), (PathBuf::from("/again"), 2));
    let walk = |_: &Path| Err(io::ErrorKind::NotFound.into());
    let found = resolved_by(Path::new("x"), walk);
    assert!(matches!(found, Err(Error::Os(_))), "{found:?}");
}

#[test]
fn a_link_loop_on_the_second_walk_is_a_runtime_error() {
    let scratch = Scratch::new("judge-quint-readers");
    let missing = scratch.0.join("missing");
    for first in [Err(io::ErrorKind::NotFound), Ok(missing.clone())] {
        let calls = std::cell::Cell::new(0);
        let walk = |given: &Path| {
            assert_eq!(given, Path::new("x"));
            calls.set(calls.get() + 1);
            match (calls.get(), &first) {
                (1, Ok(target)) => Ok(target.clone()),
                (1, Err(kind)) => Err(io::Error::from(*kind)),
                _ => Err(io::Error::other("symlink loop from /l")),
            }
        };
        match resolved_by(Path::new("x"), walk) {
            Err(Error::Runtime(said)) => assert_eq!(said, "symlink loop from /l"),
            other => panic!("{first:?}: {other:?}"),
        }
        assert_eq!(calls.get(), 2);
    }
}

#[test]
fn retried_opens_again_after_an_interrupted_open() {
    let calls = std::cell::Cell::new(0);
    let opened = retried(|| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            Err(io::ErrorKind::Interrupted.into())
        } else {
            File::open("/dev/null").map(OwnedFd::from)
        }
    });
    assert!(opened.is_ok() && calls.get() == 2);
    let calls = std::cell::Cell::new(0);
    let opened = retried(|| {
        calls.set(calls.get() + 1);
        Err(io::Error::from_raw_os_error(libc::EACCES))
    });
    assert!(opened.is_err() && calls.get() == 1);
}

#[test]
fn an_empty_directory_is_the_working_directory() {
    let scratch = Scratch::new("judge-quint-readers");
    written(&scratch.0.join("input.json"), b"{\"a\": 1}");
    let directory = scratch.0.clone();
    let (here, empty, refused) = std::thread::spawn(move || {
        // SAFETY: `unshare(CLONE_FS)` takes no pointer; once it returns 0, `set_current_dir` changes
        // the working directory of this thread's own file system context.
        let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
        assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
        std::env::set_current_dir(&directory).expect("the thread enters the scratch directory");
        let here = read_below(Path::new("."), Path::new("input.json"));
        let empty = read_below(Path::new(""), Path::new("input.json"));
        (here, empty, unreadable("", "missing.json"))
    })
    .join()
    .expect("the thread ends");
    let here = here.expect("the file reads below .");
    assert_eq!(here.bytes(), b"{\"a\": 1}");
    assert_eq!(
        empty.expect("the file reads below the empty directory"),
        here
    );
    assert!(
        refused.starts_with("unreadable missing.json: "),
        "{refused}"
    );
}

#[test]
fn a_nul_in_the_directory_is_a_value_error() {
    let directory = Path::new("a\0b");
    match read_below(directory, Path::new("f")) {
        Err(Error::Value(said)) => assert_eq!(said, "embedded null byte"),
        other => panic!("{other:?}"),
    }
    match read_json(directory, Path::new("f")) {
        Err(Error::Refusal(refusal)) => {
            assert_eq!(refusal.reason(), "unreadable a\0b/f: embedded null byte");
        }
        other => panic!("{other:?}"),
    }
}

fn unreadable(directory: &str, below: &str) -> String {
    match read_json(Path::new(directory), Path::new(below)) {
        Err(Error::Refusal(refusal)) => refusal.reason().to_owned(),
        other => panic!("{directory} {below}: {other:?}"),
    }
}

#[test]
fn read_json_names_the_path_as_pathlib_joins_it() {
    let name = "kestrike-judge-quint-readers-no-such-entry";
    let lead = |path: &str| format!("unreadable {path}: ");
    assert!(unreadable("/", name).starts_with(&lead(&format!("/{name}"))));
    assert!(unreadable("//", name).starts_with(&lead(&format!("//{name}"))));
    assert!(unreadable("/./", name).starts_with(&lead(&format!("/{name}"))));
    assert!(unreadable(".", name).starts_with(&lead(name)));
    assert_eq!(
        unreadable("/evidence", "/input.json"),
        "unreadable /input.json: /input.json is no relative path of plain names"
    );
}

#[test]
fn joined_spells_the_join_as_pathlib_does_and_read_json_names_it() {
    let name = "kestrike-judge-quint-readers-no-such-entry";
    for (directory, below, spelled) in [
        ("/", "x", "/x"),
        ("//", "x", "//x"),
        ("/./", "x", "/x"),
        (".", "x", "x"),
        ("", "x", "x"),
        ("/evidence", "/input.json", "/input.json"),
        ("a//b/.", "c", "a/b/c"),
        ("a/b/", "c/./d", "a/b/c/d"),
    ] {
        let text = joined(Path::new(directory), Path::new(below));
        assert_eq!(text.to_string(), spelled, "{directory:?} {below:?}");
    }
    let text = joined(Path::new("//"), Path::new(name));
    assert!(unreadable("//", name).starts_with(&format!("unreadable {text}: ")));
}

#[test]
fn a_directory_spelled_past_path_max_with_a_short_pure_join_reads() {
    let scratch = Scratch::new("judge-quint-readers");
    written(&scratch.0.join("f"), b"{\"a\": 1}");
    let mut spelled = scratch.0.clone().into_os_string();
    while spelled.len() < 4096 {
        spelled.push("/.");
    }
    let directory = PathBuf::from(spelled);
    let read = read_below(&directory, Path::new("f")).expect("the file reads");
    assert_eq!(read.bytes(), b"{\"a\": 1}");
    let (object, digest) = read_json(&directory, Path::new("f")).expect("the object reads");
    assert_eq!((object.len(), digest), (1, hexdigest(b"{\"a\": 1}")));
}

#[test]
fn a_join_of_path_max_bytes_is_too_long_to_open() {
    let scratch = Scratch::new("judge-quint-readers");
    let base = scratch.0.as_os_str().len() + 1;
    let below = |total: usize| {
        let mut names = Vec::new();
        let mut left = total - base;
        while left > 0 {
            let take = left.min(200);
            let name = "n".repeat(if left > take { take - 1 } else { take });
            left -= name.len() + usize::from(left > take);
            names.push(name);
        }
        PathBuf::from(names.join("/"))
    };
    for (total, errno) in [(4096, libc::ENAMETOOLONG), (4095, libc::ENOENT)] {
        let below = below(total);
        assert_eq!(base + below.as_os_str().len(), total);
        match read_below(&scratch.0, &below) {
            Err(Error::Os(error)) => assert_eq!(error.raw_os_error(), Some(errno), "{total}"),
            other => panic!("{total}: {other:?}"),
        }
        let path = joined(&scratch.0, &below);
        let error = io::Error::from_raw_os_error(errno);
        match read_json(&scratch.0, &below) {
            Err(Error::Refusal(refusal)) => {
                assert_eq!(refusal.reason(), format!("unreadable {path}: {error}"));
            }
            other => panic!("{total}: {other:?}"),
        }
    }
}

#[test]
fn a_reachable_file_reads_at_a_join_of_path_max_less_one_byte_and_is_refused_at_path_max() {
    let scratch = Scratch::new("judge-quint-readers");
    let base = scratch.0.as_os_str().len() + 1;
    let mut names = Vec::new();
    let mut left = 4093 - base;
    while left > 0 {
        let take = left.min(200);
        let name = "d".repeat(if left > take { take - 1 } else { take });
        left -= name.len() + usize::from(left > take);
        names.push(name);
    }
    let parent = PathBuf::from(names.join("/"));
    fs::create_dir_all(scratch.0.join(&parent)).expect("the directories are made");
    written(&scratch.0.join(&parent).join("x"), b"{}");
    let held = File::open(scratch.0.join(&parent)).expect("the parent opens");
    let leaf = CString::new("xy").expect("no NUL");
    // SAFETY: `held` is an open directory and `leaf` a NUL-terminated name, both live for the call;
    // the descriptor `openat` returns is owned by `OwnedFd` alone.
    let opened = unsafe {
        libc::openat(
            std::os::fd::AsRawFd::as_raw_fd(&held),
            leaf.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC,
            0o600,
        )
    };
    assert!(opened >= 0, "{}", io::Error::last_os_error());
    // SAFETY: `opened` is a descriptor that this case alone holds.
    let mut file = unsafe { <File as std::os::fd::FromRawFd>::from_raw_fd(opened) };
    file.write_all(b"{}").expect("the file is written");
    drop(file);
    let shorter = parent.join("x");
    assert_eq!(base + shorter.as_os_str().len(), 4095);
    let read = read_below(&scratch.0, &shorter).expect("the file reads at 4,095 bytes");
    assert_eq!(
        (read.bytes(), read.digest()),
        (&b"{}"[..], hexdigest(b"{}").as_str())
    );
    let (object, digest) = read_json(&scratch.0, &shorter).expect("the object reads");
    assert_eq!((object.len(), digest), (0, hexdigest(b"{}")));
    let longer = parent.join("xy");
    assert_eq!(base + longer.as_os_str().len(), 4096);
    match read_below(&scratch.0, &longer) {
        Err(Error::Os(error)) => assert_eq!(error.raw_os_error(), Some(libc::ENAMETOOLONG)),
        other => panic!("{other:?}"),
    }
    let error = io::Error::from_raw_os_error(libc::ENAMETOOLONG);
    match read_json(&scratch.0, &longer) {
        Err(Error::Refusal(refusal)) => {
            let path = joined(&scratch.0, &longer);
            assert_eq!(refusal.reason(), format!("unreadable {path}: {error}"));
            assert_eq!(
                (refusal.code(), refusal.completion()),
                (Code::ToolFailure, "tool failure")
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_failed_close_of_the_read_file_is_an_operating_system_error() {
    let scratch = Scratch::new("judge-quint-readers");
    written(&scratch.0.join("f"), b"{}");
    let failed = |file: File| {
        drop(file);
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    match read_bounded(&scratch.0, Path::new("f"), 4, failed) {
        Err(Error::Os(error)) => assert_eq!(error.raw_os_error(), Some(libc::EIO)),
        other => panic!("{other:?}"),
    }
    let read = read_bounded(&scratch.0, Path::new("f"), 4, close).expect("the file reads");
    assert_eq!(read.bytes(), b"{}");
}

#[test]
fn a_system_out_of_memory_error_is_unreadable_and_a_failed_reservation_stays() {
    let path = Text::from("/evidence/f");
    let system = Error::Os(io::Error::from_raw_os_error(libc::ENOMEM));
    match unread(&path, system) {
        Error::Refusal(refusal) => {
            let error = io::Error::from_raw_os_error(libc::ENOMEM);
            assert_eq!(refusal.reason(), format!("unreadable /evidence/f: {error}"));
        }
        other => panic!("{other:?}"),
    }
    let reservation = Error::Os(io::ErrorKind::OutOfMemory.into());
    match unread(&path, reservation) {
        Error::Os(error) => assert_eq!(
            (error.kind(), error.raw_os_error()),
            (io::ErrorKind::OutOfMemory, None)
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_nul_path_that_spells_the_entrys_status_step_is_a_value_error() {
    let scratch = Scratch::new("judge-quint-readers");
    let named = "x is not written: the entry's status: y\0z";
    let path = scratch.0.join(named);
    match write_output(&path, "text\n") {
        Err(Error::Value(said)) => assert_eq!(said, "embedded null byte"),
        other => panic!("{other:?}"),
    }
    assert_eq!(fs::read_dir(&scratch.0).expect("lists").count(), 0);
    let long = scratch.0.join("n".repeat(300));
    let path = long.join(named);
    match write_output(&path, "text\n") {
        Err(Error::Os(error)) => {
            let sentence = error.to_string();
            assert!(sentence.contains("the directory's status"), "{sentence}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(fs::read_dir(&scratch.0).expect("lists").count(), 0);
}
