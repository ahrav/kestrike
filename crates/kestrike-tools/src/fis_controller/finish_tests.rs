use std::cell::Cell;
use std::ffi::{CString, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Cursor};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::{
    abandon, last_receipt, read_checked, read_receipt, receipt_line, regular_closed, string,
};
use crate::fis_controller::{
    Case, Episode, Failure, Invocation, Judged, Judgment, Launch, Seam, check_manifest,
    check_operator,
};
use crate::fixtures::close;
use crate::hardware_host::Clocks;
use crate::hardware_lane::manifest_path;
use crate::host_stop::{Delivered, Disk, Interrupted, Record, Signal};
use crate::json::{self, MAX_DEPTH, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::Text;

const ROWS: &str = include_str!("finish_receipts.jsonl");

/// `removed` hands `scratch` to the helper's entry of that name, the one removal of its tree,
/// which consumes the value, and panics with the path where the entry returns the removal's
/// error. Ahead of the call it opens the directory, as a directory with no link followed, and
/// behind the returned `Ok` it asserts through that descriptor that the directory has no link
/// left. It looks no name up behind the call: the name is released by then, and another process
/// can take it.
fn removed(scratch: Scratch) {
    use std::os::unix::fs::MetadataExt as _;
    let root = scratch.0.clone();
    let mut directory = OpenOptions::new();
    directory
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
    let held = directory.open(&root);
    let held = held.unwrap_or_else(|error| panic!("{}: {error}", root.display()));
    if let Err(error) = scratch.removed() {
        panic!("{} is not removed: {error}", root.display());
    }
    let links = held.metadata().map(|status| status.nlink());
    assert_eq!(links.ok(), Some(0), "{} keeps a link", root.display());
}

fn kind(receipt: &[u8]) -> (&'static str, bool, Option<String>) {
    let scratch = Scratch::new("fis-receipt");
    let path = scratch.0.join("receipt.json");
    fs::write(&path, receipt).expect("the receipt is written");
    let name = Text::from_os(path.as_os_str());
    let reading = read_receipt(Some(&name), close);
    removed(scratch);
    match reading {
        None => ("unreadable", false, None),
        Some(reading) => {
            assert_eq!(reading.data, receipt);
            let kind = if reading.credited {
                "credited"
            } else {
                "uncredited"
            };
            let died = reading.died.map(|died| died.to_string());
            (kind, reading.failed, died)
        }
    }
}

#[test]
fn each_fixed_receipt_reads_as_its_row_records() {
    let mut rows = 0;
    for line in ROWS.lines() {
        let Value::Object(row) = json::parse(line).expect("a row is JSON") else {
            panic!("a row is an object: {line}");
        };
        let Some(Value::String(receipt)) = row.get("receipt") else {
            panic!("a row holds its receipt: {line}");
        };
        let receipt = receipt.to_str().expect("UTF-8");
        let expected = match row.get("kind") {
            Some(Value::String(kind)) => kind.to_string(),
            other => panic!("a row holds its kind: {other:?}"),
        };
        let failed = row.get("failed") == Some(&Value::Bool(true));
        let died = match row.get("died") {
            Some(Value::Integer(died)) => Some(died.to_string()),
            _ => None,
        };
        let (found, found_failed, found_died) = kind(receipt.as_bytes());
        assert_eq!(
            (found, found_failed, found_died),
            (expected.as_str(), failed, died),
            "{receipt}"
        );
        rows += 1;
    }
    assert_eq!(rows, 88);
}

#[test]
fn a_receipt_in_another_encoding_or_past_the_reader_s_depth_is_unreadable() {
    let credited = r#"{"hardware": {"credited": true}}"#;
    assert_eq!(kind(credited.as_bytes()).0, "credited");
    let marked = [b"\xef\xbb\xbf".as_slice(), credited.as_bytes()].concat();
    let wide: Vec<u8> = credited.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let nested = format!(r#"{{"hardware": {{"credited": true, "x": {deep}}}}}"#);
    for receipt in [marked.as_slice(), &wide, b"\xff", nested.as_bytes()] {
        assert_eq!(kind(receipt).0, "unreadable");
    }
    let surrogate = |text: &[u8]| {
        let head = br#"{"hardware": {"credited": true, "x": ""#;
        [head.as_slice(), text, br#""}}"#].concat()
    };
    assert_eq!(kind(&surrogate(b"\xed\xa0\x80")).0, "unreadable");
    assert_eq!(kind(&surrogate(br"\ud800")).0, "credited");
}

#[test]
fn a_receipt_reads_at_the_reader_s_depth_and_is_unreadable_one_level_past_it() {
    let nested = |arrays: usize| {
        let (open, close) = ("[".repeat(arrays), "]".repeat(arrays));
        format!(r#"{{"hardware": {{"credited": true, "x": {open}{close}}}}}"#)
    };
    assert_eq!(kind(nested(MAX_DEPTH - 2).as_bytes()).0, "credited");
    assert_eq!(kind(nested(MAX_DEPTH - 1).as_bytes()).0, "unreadable");
}

#[test]
fn a_receipt_named_with_a_trailing_slash_or_dot_reads_as_its_plain_name() {
    let scratch = Scratch::new("fis-receipt-pure");
    let path = scratch.0.join("receipt.json");
    let receipt = br#"{"hardware": {"credited": false, "cases": [{"exit": -6}]}}"#;
    fs::write(&path, receipt).expect("the receipt is written");
    for suffix in ["", "/", "/.", "/./"] {
        let name = Text::from(format!("{}{suffix}", path.display()));
        let reading =
            read_receipt(Some(&name), close).unwrap_or_else(|| panic!("{suffix:?} reads"));
        assert_eq!(reading.data, receipt, "{suffix:?}");
        assert!(!reading.credited && !reading.failed, "{suffix:?}");
        assert_eq!(
            reading.died.map(|died| died.to_string()).as_deref(),
            Some("-6")
        );
    }
    let beside = Text::from(format!("{}/..", path.display()));
    assert!(
        read_receipt(Some(&beside), close).is_none(),
        "`..` stays in the name"
    );
    removed(scratch);
}

#[test]
fn no_name_an_empty_name_and_a_missing_file_each_read_as_no_receipt() {
    assert!(read_receipt(None, close).is_none());
    assert!(read_receipt(Some(&Text::new()), close).is_none());
    let scratch = Scratch::new("fis-receipt-missing");
    let missing = Text::from_os(scratch.0.join("absent.json").as_os_str());
    assert!(read_receipt(Some(&missing), close).is_none());
    removed(scratch);
}

#[test]
fn the_receipt_is_the_text_behind_the_last_receipt_line_of_the_log() {
    let rows: [(&[u8], Option<&str>); 12] = [
        (b"", None),
        (b"chatter\n", None),
        (b"receipt: /a\n", Some("/a")),
        (b"receipt: /a", Some("/a")),
        (b"receipt: /a\nreceipt: /b\nlater\n", Some("/b")),
        (b"receipt: /a\r\nnext\n", Some("/a")),
        (b"receipt: /a\rreceipt: /b\r", Some("/b")),
        (b" receipt: /a\nsaid receipt: /b\n", None),
        (b"receipt:/a\n", None),
        (b"receipt: \n", Some("")),
        (b"receipt: /a b \n", Some("/a b ")),
        (b"receipt: /\xff\n", Some("/\u{fffd}")),
    ];
    let scratch = Scratch::new("fis-receipt-line");
    let log = scratch.0.join("case.log");
    assert_eq!(receipt_line(&log, close), None, "a log that does not open");
    for (bytes, expected) in rows {
        fs::write(&log, bytes).expect("the log is written");
        assert_eq!(
            receipt_line(&log, close),
            expected.map(Text::from),
            "{}",
            String::from_utf8_lossy(bytes)
        );
    }
    removed(scratch);
}

#[test]
fn the_log_s_scan_holds_one_line_at_a_time_whatever_ends_its_lines() {
    for (end, lines) in [
        ("\r", 20_000),
        ("\r\n", 20_000),
        ("\n", 20_000),
        ("\r", 200),
    ] {
        let mut log = format!("receipt: /first{end}");
        log.push_str(&format!("chatter of a case{end}").repeat(lines));
        log.push_str(&format!(
            "receipt: /a/long/path/to/the/last/receipt.json{end}tail"
        ));
        let mut line = Vec::new();
        let reader = BufReader::with_capacity(7, Cursor::new(log.into_bytes()));
        let found = last_receipt(reader, &mut line).expect("the log reads");
        let expected = Text::from("/a/long/path/to/the/last/receipt.json");
        assert_eq!(found, Some(expected), "{end:?}");
        assert!(line.capacity() <= 128, "{end:?}: {}", line.capacity());
    }
}

/// A receipt line names a receipt only where its path is at most 4,096 bytes, one byte more
/// than the longest path the kernel takes. A path of that length is the receipt. A line one
/// byte longer names none, also behind an earlier receipt line, whose place it takes as the
/// log's last receipt line; a line of chatter of any length leaves the earlier receipt
/// standing. The scan keeps of a line no more than the prefix, 4,096 bytes of path and one byte
/// more, whatever the line's length: a scan that keeps a line whole holds a megabyte at the
/// last two rows.
#[test]
fn a_receipt_line_past_a_path_s_length_names_no_receipt_and_the_scan_keeps_no_longer_line() {
    let path = |length: usize| format!("/{}", "p".repeat(length - 1));
    let megabyte = 1 << 20;
    let rows = [
        (format!("receipt: {}\n", path(4096)), Some(path(4096))),
        (format!("receipt: {}\n", path(4097)), None),
        (format!("receipt: /first\nreceipt: {}\n", path(4097)), None),
        (
            format!("receipt: /first\n{}\n", "x".repeat(megabyte)),
            Some("/first".to_owned()),
        ),
        (
            format!("receipt: /first\nreceipt: {}", path(megabyte)),
            None,
        ),
    ];
    for (at, (log, named)) in rows.into_iter().enumerate() {
        let mut line = Vec::new();
        let found = last_receipt(Cursor::new(log.into_bytes()), &mut line).expect("the log reads");
        assert_eq!(found, named.map(|named| Text::from(named.as_str())), "{at}");
        assert!(line.capacity() <= 2 * 4112, "{at}: {}", line.capacity());
    }
}

/// The closure increments `closed` before it calls `close(file)`. It returns a `close` error
/// directly and injects `EIO` only if `close` succeeds and the count in `closed` is `failing`.
fn closing(closed: &Cell<usize>, failing: usize) -> impl Fn(File) -> io::Result<()> + '_ {
    move |file| {
        closed.set(closed.get() + 1);
        close(file)?;
        if closed.get() == failing {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        Ok(())
    }
}

/// A log gives its receipt where its scan and its close both succeed, and the close that the
/// caller hands in takes the log's file once. A directory at the log's name is no regular file:
/// the opener gives no file of it, so its rows name no receipt and reach no close.
#[test]
fn a_log_gives_its_receipt_only_where_its_scan_and_its_close_both_succeed() {
    let scratch = Scratch::new("fis-log-close");
    let log = scratch.0.join("case.log");
    fs::write(&log, b"receipt: /a\n").expect("the log is written");
    for (path, fails, expected) in [
        (&log, false, Some("/a")),
        (&log, true, None),
        (&scratch.0, false, None),
        (&scratch.0, true, None),
    ] {
        let closed = Cell::new(0);
        let found = receipt_line(path, closing(&closed, fails.into()));
        let row = format!("{}, a failing close: {fails}", path.display());
        assert_eq!(found, expected.map(Text::from), "{row}");
        assert_eq!(closed.get(), usize::from(path == &log), "{row}");
    }
}

/// A receipt reads where its read and its close both succeed, and the close that the caller
/// hands in takes the receipt's file once. A directory at the receipt's name is no regular
/// file: the opener gives no file of it, so its rows give no reading and reach no close.
#[test]
fn a_receipt_reads_only_where_its_read_and_its_close_both_succeed() {
    let scratch = Scratch::new("fis-receipt-close");
    let path = scratch.0.join("receipt.json");
    let receipt = br#"{"hardware": {"credited": true}}"#;
    fs::write(&path, receipt).expect("the receipt is written");
    for (at, fails, reads) in [
        (&path, false, true),
        (&path, true, false),
        (&scratch.0, false, false),
        (&scratch.0, true, false),
    ] {
        let name = Text::from_os(at.as_os_str());
        let closed = Cell::new(0);
        let reading = read_receipt(Some(&name), closing(&closed, fails.into()));
        let found = reading.map(|reading| (reading.data, reading.credited));
        let row = format!("{}, a failing close: {fails}", at.display());
        assert_eq!(found, reads.then(|| (receipt.to_vec(), true)), "{row}");
        assert_eq!(closed.get(), usize::from(at == &path), "{row}");
    }
}

/// `Idle` counts the judge's answers, each an empty list of reasons. As a case it has ended with 0.
struct Idle(usize);

impl Clocks for Idle {
    fn monotonic_ns(&self) -> io::Result<u64> {
        unreachable!("these arms read no clock")
    }

    fn wall(&self) -> f64 {
        unreachable!("these arms read no clock")
    }

    fn sleep(&mut self, _: &mut Record<'_>, _: Duration) -> Result<(), Interrupted> {
        unreachable!("these arms sleep nowhere")
    }
}

impl Case for Idle {
    fn ended(&mut self) -> io::Result<Option<i32>> {
        unreachable!("these arms ask a case for its wait alone")
    }

    fn wait(&mut self, _: &mut Record<'_>, _: Duration) -> Result<Option<i32>, Failure> {
        Ok(Some(0))
    }

    fn terminate(&mut self) -> io::Result<()> {
        unreachable!("these arms ask a case for its wait alone")
    }

    fn kill(&mut self, _: &mut Record<'_>) -> Result<i32, Failure> {
        unreachable!("these arms ask a case for its wait alone")
    }
}

impl Seam for Idle {
    type Clocks = Self;
    type Case = Self;

    fn call(
        &mut self,
        _: &mut Record<'_>,
        words: &[OsString],
        _: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        unreachable!("these arms make no call: {words:?}")
    }

    fn clocks(&mut self) -> &mut Self {
        unreachable!("these arms read no observer log")
    }

    fn start(&mut self, _: &Launch<'_>) -> io::Result<Self> {
        unreachable!("these arms start no case")
    }

    fn judge(&mut self, _: &mut Record<'_>, _: &Judgment<'_>) -> Result<Judged, Interrupted> {
        self.0 += 1;
        Ok(Judged::Reasons(Vec::new()))
    }
}

fn with_episode<T>(body: impl FnOnce(&mut Episode<'_, Idle>) -> T) -> T {
    let scratch = Scratch::new("fis-witness");
    let top = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves");
    let profiles = fs::read_to_string(top.join("scripts/fis-profiles.json"))
        .map(|text| json::parse(&text).expect("the profiles parse"))
        .expect("the profiles read");
    let manifest = check_manifest(&profiles).expect("the checked-in profiles are admitted");
    let contract = json::parse(
        r#"{"account": "111122223333", "region": "us-east-1", "role_arn": "arn:aws:iam::1:role/fis",
            "volumes": ["vol-0123456789abcdef0"], "attachments": {"vol-0123456789abcdef0": ["i-1"]},
            "effect_timeout_seconds": 2, "stop_alarms": []}"#,
    )
    .expect("the contract parses");
    let operator = check_operator(&contract).expect("the contract is admitted");
    let (observer, artifacts, custody) = (
        scratch.0.join("observer").into_os_string(),
        scratch.0.join("artifacts").into_os_string(),
        scratch.0.join("custody").into_os_string(),
    );
    let hardware = manifest_path(&top);
    let lane = Text::from("true");
    let environ = Vec::new();
    let invocation = Invocation {
        episode: "unit".as_ref(),
        observer: &observer,
        artifacts: &artifacts,
        custody: &custody,
        hardware_manifest: &hardware,
        lane: &lane,
        aws_seconds: 10.0,
        poll: 0.02,
        top: &top,
        environ: &environ,
        reservation: None,
        profiles_sha256: None,
    };
    let name = Text::from("fis-read-latency");
    let mut episode: Episode<'_, Idle> =
        Episode::new(&Disk, invocation, manifest, &name, &operator).expect("the episode is built");
    body(&mut episode)
}

#[test]
fn a_stored_signal_ends_the_witness_of_a_proven_stop_and_of_an_episode_with_no_timeout() {
    for (stopped, signalled) in [(true, true), (true, false), (false, true), (false, false)] {
        let row = format!("a proven stop: {stopped}; a stored signal: {signalled}");
        with_episode(|episode| {
            if stopped {
                let timeout = json::parse(r#"{"ordinal": 3}"#).expect("the event parses");
                episode.insert("first_timeout", timeout);
                episode.insert("stop_under_fault", json::parse("4").expect("it parses"));
            }
            let store = Delivered::new();
            let mut record = Record::new(&store);
            record.arm();
            if signalled {
                store.deliver(Signal::Terminate);
            }
            let mut seam = Idle(0);
            let witnessed = episode.witness(&mut seam, &mut record);
            assert_eq!(seam.0, 0, "{row}: the witness asks no judge");
            let proof = episode.section.get("release_proof");
            if signalled {
                let raised = Failure::Interrupted(Interrupted(Signal::Terminate));
                assert_eq!(witnessed, Err(raised), "{row}");
                assert_eq!(proof, Some(&Value::Bool(false)), "{row}");
                assert_eq!(store.stored(), None, "{row}: the signal is raised once");
            } else {
                assert_eq!(witnessed, Ok(()), "{row}");
                assert_eq!(proof, Some(&Value::Bool(stopped)), "{row}");
            }
            assert_eq!(
                episode.section.get("first_failure"),
                Some(&Value::Null),
                "{row}"
            );
        });
    }
}

#[test]
fn a_failed_close_of_the_log_or_of_the_receipt_ends_the_case_as_an_unreadable_file_does() {
    for failing in [0, 1, 2] {
        with_episode(|episode| {
            let path = Path::new(episode.invocation.custody).with_file_name("receipt.json");
            let receipt = br#"{"hardware": {"credited": true, "manifest_sha256": "ab"}}"#;
            fs::write(&path, receipt).expect("the receipt is written");
            let log = path.with_file_name("case.log");
            fs::write(&log, format!("receipt: {}\n", path.display())).expect("the log is written");
            (episode.case, episode.case_log) = (Some(Idle(0)), Some(log));
            episode.insert("first_timeout", json::parse("3").expect("it parses"));
            episode.insert("stop_under_fault", json::parse("4").expect("it parses"));
            let (store, closed, mut seam) = (Delivered::new(), Cell::new(0), Idle(0));
            let mut record = Record::new(&store);
            let close = closing(&closed, failing);
            let ended = episode.finish_closing(&mut seam, &Disk, &mut record, false, close);
            assert_eq!(ended, Ok(()), "{failing}");
            let member = |key| episode.section.get(key).cloned();
            let found = (member("lane_receipt"), member("first_failure"));
            let asked = (closed.get(), seam.0, member("lane_receipt_sha256"));
            let named = string(&path.display().to_string());
            let unreadable = string("the case wrote no readable lane receipt");
            let (section, calls) = match failing {
                0 => (
                    (named, Value::Null),
                    (2, 1, Some(string(&hexdigest(receipt)))),
                ),
                1 => ((Value::Null, unreadable), (1, 0, None)),
                _ => ((named, unreadable), (2, 0, None)),
            };
            assert_eq!(found, (Some(section.0), Some(section.1)), "{failing}");
            assert_eq!(asked, calls, "{failing}");
            let verdict = if failing == 0 { "HELD" } else { "INCONCLUSIVE" };
            assert_eq!(member("verdict"), Some(string(verdict)), "{failing}");
            let proven = member("release_proof");
            assert_eq!(proven, Some(Value::Bool(true)), "{failing}");
            let digests = ["hardware_manifest", "fis_profiles_sha256", "profile_sha256"];
            let credited = digests.map(|key| episode.section.contains(key));
            assert_eq!(credited, [failing == 0; 3], "{failing}");
        });
    }
}

struct Untouched;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Named {
    Regular,
    Fifo,
    Directory,
    Device,
}

/// `named` returns the receipt path for `kind`: a regular file containing `receipt`, a FIFO
/// with no writer, a directory, or the character device `/dev/null`.
fn named(directory: &Path, kind: Named, receipt: &[u8]) -> PathBuf {
    let path = directory.join(format!("receipt-{kind:?}"));
    match kind {
        Named::Regular => fs::write(&path, receipt).expect("the receipt is written"),
        Named::Fifo => {
            let name = CString::new(path.as_os_str().as_bytes()).expect("the path holds no NUL");
            // SAFETY: `name` is a NUL-terminated path that lives across the call.
            let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
            assert_eq!(made, 0, "mkfifo: {}", io::Error::last_os_error());
        }
        Named::Directory => fs::create_dir(&path).expect("the directory is made"),
        Named::Device => return PathBuf::from("/dev/null"),
    }
    path
}

/// `release` attempts a nonblocking write-open on `path`, sleeping 10 ms between attempts until
/// `worker` finishes or 20 seconds pass, to let a worker blocked in its own open return.
fn release(path: &Path, worker: &thread::JoinHandle<()>) {
    let end = Instant::now() + Duration::from_secs(20);
    while !worker.is_finished() && Instant::now() < end {
        let _ = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path);
        thread::sleep(Duration::from_millis(10));
    }
}

/// A receipt's path that holds no regular file is refused as invalid input and gives no reading,
/// inside the row's deadline: a FIFO with no writer, a directory and a device. The opener gives
/// no file of such an entry, so the close that the caller hands in is reached for the regular
/// file alone.
#[test]
fn a_receipt_path_that_is_no_regular_file_is_refused_and_reaches_no_close() {
    let scratch = Scratch::new("fis-receipt-kind");
    let receipt = br#"{"hardware": {"credited": true}}"#;
    for kind in [Named::Regular, Named::Fifo, Named::Directory, Named::Device] {
        let path = named(&scratch.0, kind, receipt);
        let (sent, done) = mpsc::channel();
        let reader = {
            let path = path.clone();
            thread::spawn(move || {
                let closed = Cell::new(0);
                let read = regular_closed(&path, closing(&closed, 0));
                let name = Text::from_os(path.as_os_str());
                let reading = read_receipt(Some(&name), close).map(|reading| reading.data);
                let _ = sent.send((read.map_err(|error| error.kind()), closed.get(), reading));
            })
        };
        let found = done.recv_timeout(Duration::from_secs(20));
        if found.is_err() {
            release(&path, &reader);
        }
        let (read, closed, reading) =
            found.unwrap_or_else(|_| panic!("{kind:?}: the read returns within its deadline"));
        reader.join().expect("the reader returns");
        let regular = usize::from(kind == Named::Regular);
        assert_eq!(closed, regular, "{kind:?}: the caller's close");
        if kind == Named::Regular {
            assert_eq!(read, Ok(receipt.to_vec()), "{kind:?}");
            assert_eq!(reading, Some(receipt.to_vec()), "{kind:?}");
        } else {
            assert_eq!(read, Err(io::ErrorKind::InvalidInput), "{kind:?}");
            assert_eq!(reading, None, "{kind:?}");
        }
    }
    removed(scratch);
}

/// The test waits up to 20 seconds for the worker's result, so an open that waits for a writer
/// fails the row.
#[test]
fn a_fifo_a_directory_or_a_device_named_as_the_receipt_ends_the_case_with_no_readable_receipt() {
    for kind in [Named::Regular, Named::Fifo, Named::Directory, Named::Device] {
        let (sent, done) = mpsc::channel();
        let (told, path) = mpsc::channel();
        let ender = thread::spawn(move || {
            with_episode(|episode| {
                let scratch = Path::new(episode.invocation.custody).with_file_name("named");
                fs::create_dir(&scratch).expect("the row's directory is made");
                let receipt = br#"{"hardware": {"credited": true, "manifest_sha256": "ab"}}"#;
                let path = named(&scratch, kind, receipt);
                let _ = told.send(path.clone());
                let log = scratch.join("case.log");
                fs::write(&log, format!("receipt: {}\n", path.display()))
                    .expect("the log is written");
                (episode.case, episode.case_log) = (Some(Idle(0)), Some(log));
                let (store, mut seam) = (Delivered::new(), Idle(0));
                let mut record = Record::new(&store);
                let ended = episode.finish(&mut seam, &Disk, &mut record, false);
                let member = |key| episode.section.get(key).cloned();
                let found = (
                    ended,
                    member("lane_receipt"),
                    member("first_failure"),
                    member("lane_receipt_sha256"),
                    seam.0,
                );
                let _ = sent.send((found, path, hexdigest(receipt)));
            });
        });
        let found = done.recv_timeout(Duration::from_secs(20));
        if found.is_err()
            && let Ok(path) = path.try_recv()
        {
            release(&path, &ender);
        }
        let ((ended, lane_receipt, first_failure, digest, judged), path, sha256) =
            found.unwrap_or_else(|_| panic!("{kind:?}: the case ends within its deadline"));
        ender.join().expect("the case's end returns");
        assert_eq!(ended, Ok(()), "{kind:?}");
        let name = string(&path.display().to_string());
        assert_eq!(lane_receipt, Some(name), "{kind:?}");
        if kind == Named::Regular {
            assert_eq!(first_failure, Some(Value::Null), "{kind:?}");
            assert_eq!(digest, Some(string(&sha256)), "{kind:?}");
            assert_eq!(judged, 1, "{kind:?}: the judge reads the receipt");
        } else {
            let unreadable = string("the case wrote no readable lane receipt");
            assert_eq!(first_failure, Some(unreadable), "{kind:?}");
            assert_eq!(digest, None, "{kind:?}");
            assert_eq!(judged, 0, "{kind:?}: no judge is asked");
        }
    }
}

impl Case for Untouched {
    fn ended(&mut self) -> io::Result<Option<i32>> {
        panic!("the case is not looked at")
    }

    fn wait(&mut self, _: &mut Record<'_>, _: Duration) -> Result<Option<i32>, Failure> {
        panic!("the case is not waited for")
    }

    fn terminate(&mut self) -> io::Result<()> {
        panic!("the case is not terminated")
    }

    fn kill(&mut self, _: &mut Record<'_>) -> Result<i32, Failure> {
        panic!("the case is not killed")
    }
}

struct Waited(Option<Duration>);

impl Case for Waited {
    fn ended(&mut self) -> io::Result<Option<i32>> {
        panic!("the case is not looked at")
    }

    fn wait(&mut self, _: &mut Record<'_>, bound: Duration) -> Result<Option<i32>, Failure> {
        self.0 = Some(bound);
        Ok(Some(0))
    }

    fn terminate(&mut self) -> io::Result<()> {
        panic!("the case is not terminated")
    }

    fn kill(&mut self, _: &mut Record<'_>) -> Result<i32, Failure> {
        panic!("the case is not killed")
    }
}

#[test]
fn an_effect_timeout_past_the_largest_float_overflows_behind_the_abandon_mark() {
    let scratch = Scratch::new("fis-abandon-overflow");
    let marks = crate::fis_controller::Marks::new(&scratch.0, std::ffi::OsStr::new("e1"))
        .expect("the marks resolve");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let whole = |zeros: usize| {
        json::Integer::from_digits(false, &format!("1{}", "0".repeat(zeros)))
            .expect("the digits are an integer")
    };
    let failed = abandon(&mut Untouched, &marks, &Disk, &mut record, &whole(309));
    assert_eq!(
        failed,
        Err(Failure::Overflow(Text::from(
            "a wait's seconds pass the largest float"
        )))
    );
    assert_eq!(
        fs::read_to_string(marks.abandoned()).expect("the mark reads"),
        "abandoned",
        "the mark is written ahead of the wait's seconds"
    );

    fs::remove_file(marks.abandoned()).expect("the mark is removed");
    let mut waited = Waited(None);
    let ended = abandon(&mut waited, &marks, &Disk, &mut record, &whole(308));
    assert_eq!(ended, Ok(()));
    assert_eq!(
        waited.0,
        Some(Duration::MAX),
        "the largest float's seconds are a wait"
    );
    assert!(marks.abandoned().exists());
}

struct Faulted {
    fault_at_fill: usize,
    fault: Option<io::Error>,
    fills: usize,
    log: BufReader<Cursor<Vec<u8>>>,
}

impl Faulted {
    fn new(log: &[u8], fault_at_fill: usize, fault: Option<io::Error>) -> Self {
        Self {
            fault_at_fill,
            fault,
            fills: 0,
            log: BufReader::with_capacity(7, Cursor::new(log.to_vec())),
        }
    }
}

impl io::Read for Faulted {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.log.read(buffer)
    }
}

impl io::BufRead for Faulted {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.fills += 1;
        if self.fills == self.fault_at_fill
            && let Some(fault) = self.fault.take()
        {
            return Err(fault);
        }
        self.log.fill_buf()
    }

    fn consume(&mut self, read: usize) {
        self.log.consume(read);
    }
}

#[test]
fn an_interrupted_read_of_the_log_is_retried_and_the_receipt_behind_it_is_found() {
    for fill in [1, 3, 4] {
        let interrupted = io::Error::from(io::ErrorKind::Interrupted);
        let mut log = Faulted::new(
            b"chatter\nreceipt: /a/receipt.json\n",
            fill,
            Some(interrupted),
        );
        let mut line = Vec::new();
        let found = last_receipt(&mut log, &mut line);
        assert_eq!(
            found.map_err(|error| error.kind()),
            Ok(Some(Text::from("/a/receipt.json"))),
            "interrupted at fill {fill}"
        );
        assert!(log.fault.is_none(), "fill {fill} was interrupted");
    }
}

#[test]
fn a_failed_read_of_the_log_is_returned_behind_a_receipt_line_already_scanned() {
    for failing in [true, false] {
        let fault = failing.then(|| io::Error::from_raw_os_error(libc::EIO));
        let mut log = Faulted::new(b"receipt: /a\nchatter\n", 3, fault);
        let mut line = Vec::new();
        let found = last_receipt(&mut log, &mut line).map_err(|error| error.raw_os_error());
        let expected = if failing {
            Err(Some(libc::EIO))
        } else {
            Ok(Some(Text::from("/a")))
        };
        assert_eq!(found, expected, "a failing read: {failing}");
        assert!(log.fills >= 3, "the scan reached fill 3");
    }
}

#[test]
fn a_failed_line_ends_the_walk_of_the_cases_ahead_of_a_later_malformed_summary() {
    let failed = r#"{"summary": ["test result: FAILED. 0 passed"]}"#;
    let malformed = r#"{"summary": [7]}"#;
    for (cases, expected) in [
        ([failed, malformed], ("uncredited", true, None)),
        ([malformed, failed], ("unreadable", false, None)),
    ] {
        let receipt = format!(
            r#"{{"hardware": {{"credited": false, "cases": [{}, {}]}}}}"#,
            cases[0], cases[1]
        );
        assert_eq!(kind(receipt.as_bytes()), expected, "{receipt}");
    }
}

#[test]
fn a_line_buffer_that_holds_bytes_at_the_entry_is_cleared_before_the_scan() {
    for (log, expected) in [
        (&b"chatter\n"[..], None),
        (&b"receipt: /a\n"[..], Some("/a")),
    ] {
        let mut line = b"receipt: /stale".to_vec();
        let found = last_receipt(Cursor::new(log), &mut line).expect("the scan reads");
        assert_eq!(found, expected.map(Text::from), "{log:?}");
    }
}

#[test]
fn a_failed_read_of_an_opened_regular_file_is_returned_and_a_failed_close_stands_ahead_of_it() {
    let memory = Path::new("/proc/self/mem");
    let status = fs::metadata(memory).expect("the file's status reads");
    assert!(
        status.is_file(),
        "the read is reached behind the type check"
    );
    let closed = Cell::new(0);
    let read = regular_closed(memory, closing(&closed, 0)).map_err(|error| error.raw_os_error());
    assert_eq!((read, closed.get()), (Err(Some(libc::EIO)), 1));
    let closed = Cell::new(0);
    let refusing = |file: File| {
        closed.set(closed.get() + 1);
        close(file)?;
        Err(io::Error::from_raw_os_error(libc::ENOSPC))
    };
    let read = regular_closed(memory, refusing).map_err(|error| error.raw_os_error());
    assert_eq!((read, closed.get()), (Err(Some(libc::ENOSPC)), 1));
}

fn opened(path: &Path) -> File {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .expect("the entry opens")
}

#[test]
fn the_type_check_reads_the_opened_descriptor_whatever_stands_at_its_name() {
    let scratch = Scratch::new("fis-receipt-swapped");
    let receipt = br#"{"hardware": {"credited": true}}"#;
    let path = named(&scratch.0, Named::Fifo, receipt);
    let fifo = opened(&path);
    fs::remove_file(&path).expect("the FIFO's name is removed");
    fs::write(&path, receipt).expect("a regular file takes the name");
    let status = fs::metadata(&path).expect("the name's status reads");
    assert!(status.is_file(), "a check by the name would admit it");
    let closed = Cell::new(0);
    let read = read_checked(fifo, receipt.len(), closing(&closed, 0)).map_err(|error| error.kind());
    assert_eq!((read, closed.get()), (Err(io::ErrorKind::InvalidInput), 1));

    let regular = opened(&path);
    fs::remove_file(&path).expect("the file's name is removed");
    fs::create_dir(&path).expect("a directory takes the name");
    let closed = Cell::new(0);
    let read = read_checked(regular, receipt.len(), closing(&closed, 0)).ok();
    assert_eq!((read, closed.get()), (Some(receipt.to_vec()), 1));
    removed(scratch);
}

/// A case log of `length` bytes whose last line names `receipt`: a hole that reads as one line
/// of NUL bytes, then a line feed and the receipt line.
fn long_log(log: &Path, length: u64, receipt: &Path) {
    let line = format!("\nreceipt: {}\n", receipt.display());
    let file = File::create(log).expect("the log is made");
    crate::hit_gate::test_support::sparse(&file, length);
    let behind = length - u64::try_from(line.len()).expect("the line's length fits");
    file.write_all_at(line.as_bytes(), behind)
        .expect("the receipt line is written");
}

/// The scan of the case log reads within a byte budget, the budget of a receipt. A log of
/// exactly that many bytes names the receipt of its last line; the same log with one byte more
/// ahead of that line names none, whatever its lines hold: a scan that reads a log to its end
/// names the receipt of the longer log, and a budget one byte short refuses the first.
#[test]
fn a_case_log_is_scanned_within_its_budget_and_one_past_it_names_no_receipt() {
    let scratch = Scratch::new("fis-log-budget");
    let budget = u64::try_from(crate::hardware_host::RECEIPT_BYTES).expect("the budget fits");
    let receipt = Path::new("/a/receipt.json");
    for (length, named) in [(budget, Some("/a/receipt.json")), (budget + 1, None)] {
        let log = scratch.0.join(format!("case-{length}.log"));
        long_log(&log, length, receipt);
        assert_eq!(fs::metadata(&log).expect("the log's status").len(), length);
        assert_eq!(receipt_line(&log, close), named.map(Text::from), "{length}");
    }
    removed(scratch);
}

/// A case whose log is past its budget ends with no readable lane receipt, in the words of
/// every case with no reading: the section names no receipt, the verdict is inconclusive and no
/// judge is asked, though the log's last line names a receipt that reads and is credited. The
/// same case with a log of exactly the budget reads that receipt and asks the judge.
#[test]
fn a_case_log_past_its_budget_ends_the_case_with_no_readable_receipt() {
    let budget = u64::try_from(crate::hardware_host::RECEIPT_BYTES).expect("the budget fits");
    for (length, read) in [(budget, true), (budget + 1, false)] {
        with_episode(|episode| {
            let scratch = Path::new(episode.invocation.custody).with_file_name("named");
            fs::create_dir(&scratch).expect("the row's directory is made");
            let receipt = br#"{"hardware": {"credited": true, "manifest_sha256": "ab"}}"#;
            let path = named(&scratch, Named::Regular, receipt);
            let log = scratch.join("case.log");
            long_log(&log, length, &path);
            (episode.case, episode.case_log) = (Some(Idle(0)), Some(log));
            let (store, mut seam) = (Delivered::new(), Idle(0));
            let mut record = Record::new(&store);
            let ended = episode.finish(&mut seam, &Disk, &mut record, false);
            assert_eq!(ended, Ok(()), "{length}");
            let member = |key| episode.section.get(key).cloned();
            let name = string(&path.display().to_string());
            let unreadable = string("the case wrote no readable lane receipt");
            let (lane_receipt, first_failure, verdict, judged) = match read {
                true => (name, Value::Null, None, 1),
                false => (Value::Null, unreadable, Some(string("INCONCLUSIVE")), 0),
            };
            assert_eq!(member("lane_receipt"), Some(lane_receipt), "{length}");
            assert_eq!(member("first_failure"), Some(first_failure), "{length}");
            if let Some(verdict) = verdict {
                assert_eq!(member("verdict"), Some(verdict), "{length}");
            }
            assert_eq!(seam.0, judged, "{length}: the judge's count");
        });
    }
}

/// A receipt is read within the reader's budget and refused whole one byte past it: at a budget
/// of its own length the file's bytes are returned, and at one byte less the read is refused as
/// invalid data and returns no byte, with the descriptor closed once either way. A read with no
/// bound returns the file at both budgets. Through the receipt's own reader a file of one byte
/// more than the budget of a receipt is no readable receipt, and the same receipt with blanks
/// behind it up to the budget reads.
#[test]
fn a_receipt_past_the_reader_s_budget_is_refused_whole() {
    let scratch = Scratch::new("fis-receipt-budget");
    let receipt = br#"{"hardware": {"credited": true}}"#;
    let path = named(&scratch.0, Named::Regular, receipt);
    for (most, read) in [
        (receipt.len(), Ok(receipt.to_vec())),
        (receipt.len() - 1, Err(io::ErrorKind::InvalidData)),
    ] {
        let closed = Cell::new(0);
        let found = read_checked(opened(&path), most, closing(&closed, 0));
        assert_eq!(found.map_err(|error| error.kind()), read, "{most}");
        assert_eq!(closed.get(), 1, "{most}");
    }
    let name = Text::from_os(path.as_os_str());
    let budget = u64::try_from(crate::hardware_host::RECEIPT_BYTES).expect("the budget fits");
    for (length, readable) in [(budget, true), (budget + 1, false)] {
        let mut blank = receipt.to_vec();
        blank.resize(usize::try_from(length).expect("the length fits"), b' ');
        crate::hit_gate::test_support::fitting(&path, blank.len());
        fs::write(&path, &blank).expect("the receipt is written");
        let reading = read_receipt(Some(&name), close).map(|reading| reading.data.len());
        let whole = readable.then_some(blank.len());
        assert_eq!(reading, whole, "{length}");
    }
    removed(scratch);
}

/// The read runs on a worker, and the test waits up to 20 seconds for its result, so an open that
/// waits for a writer fails the case. The test's thread holds the FIFO's read end until it has read
/// the queued bytes back. A FIFO reader sees EOF only after the last writer closes, and a child
/// that another thread forks while the writer is open keeps a copy until it runs its program. The
/// test therefore reads once into a buffer one byte longer than the receipt while it holds a
/// second writer open. The read returns at most `receipt.len() + 1` bytes, so the comparison
/// detects missing or extra bytes. For an empty queue, the test maps `WouldBlock` to zero bytes.
#[test]
fn a_fifo_that_holds_a_credited_receipt_s_bytes_reads_as_no_receipt() {
    let scratch = Scratch::new("fis-receipt-queued");
    let receipt = br#"{"hardware": {"credited": true, "manifest_sha256": "ab"}}"#;
    let path = named(&scratch.0, Named::Fifo, receipt);
    let holder = opened(&path);
    let mut writer = OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("the writer opens");
    io::Write::write_all(&mut writer, receipt).expect("the bytes are queued");
    drop(writer);
    let (sent, done) = mpsc::channel();
    let reader = {
        let path = path.clone();
        thread::spawn(move || {
            let name = Text::from_os(path.as_os_str());
            let _ = sent.send(read_receipt(Some(&name), close).is_none());
        })
    };
    let found = done.recv_timeout(Duration::from_secs(20));
    if found.is_err() {
        release(&path, &reader);
    }
    let refused = found.expect("the read returns within its deadline");
    reader.join().expect("the reader returns");
    assert!(refused, "the FIFO reads as no receipt");
    let _second = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
        .expect("a second writer opens");
    let mut queued = vec![0; receipt.len() + 1];
    let read = match io::Read::read(&mut &holder, &mut queued) {
        Ok(read) => read,
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => 0,
        Err(error) => panic!("the holder reads the queue: {error}"),
    };
    assert_eq!(
        &queued[..read],
        receipt,
        "the refused FIFO held a whole credited receipt"
    );
    removed(scratch);
}

/// A case log that is no regular file names no receipt, and its open waits for no writer: a FIFO
/// with no writer and a directory in the log's place each give none, inside the row's 20 seconds,
/// and reach no close, since the opener gives no file of such an entry; the same line in a
/// regular file gives its receipt, and the close takes that file once. A scan that opens
/// the log with a blocking open waits for the FIFO's writer and fails the row at its deadline.
#[test]
fn a_case_log_that_is_no_regular_file_names_no_receipt_and_its_open_waits_for_no_writer() {
    let scratch = Scratch::new("fis-log-kind");
    for kind in [Named::Regular, Named::Fifo, Named::Directory] {
        let log = named(&scratch.0, kind, b"receipt: /a/receipt.json\n");
        let (sent, done) = mpsc::channel();
        let reader = {
            let log = log.clone();
            thread::spawn(move || {
                let closed = Cell::new(0);
                let found = receipt_line(&log, closing(&closed, 0));
                let _ = sent.send((found, closed.get()));
            })
        };
        let found = done.recv_timeout(Duration::from_secs(20));
        if found.is_err() {
            release(&log, &reader);
        }
        let (found, closed) =
            found.unwrap_or_else(|_| panic!("{kind:?}: the scan returns within its deadline"));
        reader.join().expect("the reader returns");
        let named = (kind == Named::Regular).then(|| Text::from("/a/receipt.json"));
        assert_eq!(found, named, "{kind:?}");
        let regular = usize::from(kind == Named::Regular);
        assert_eq!(closed, regular, "{kind:?}: the caller's close");
    }
    removed(scratch);
}

/// The first reason of the judge's own judgment of `receipt` against `launch`, which is its
/// reason for the first of the four names that the receipt records otherwise, where one does.
fn judged_names(receipt: &Value, launch: &Value) -> Option<Text> {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let admitted = |_: &Value| Ok::<(), crate::hardware_lane::Error>(());
    let reasons =
        crate::hardware_lane::judge_launch(&manifest_path(&top), receipt, launch, admitted);
    let first = reasons
        .expect("the judge reads the manifest")
        .into_iter()
        .next();
    first.filter(|reason| reason.to_string().starts_with("the receipt names "))
}

/// An uncredited receipt gives its verdict only as the receipt of the launch. A receipt whose
/// test failed, recorded under the launch's four names, disproves the case. The same receipt
/// under another profile, role, episode or revision, with a name left out, or with none of the
/// four, as the recorded script's fixtures are, is inconclusive
/// by the reason of the first such name and disproves nothing: a controller that reads the failed test
/// ahead of the names disproves the launched case on another run's receipt. The reason is the
/// judge's own for the same receipt and launch, behind the controller's opening words, so the
/// controller's copy of the four names is held to the judge's.
#[test]
fn an_uncredited_receipt_of_another_launch_is_inconclusive_and_disproves_nothing() {
    let launch = r#"{"profile": "fis-read-latency", "role": "owner", "episode": "unit",
        "revision": "0123456789abcdef0123456789abcdef01234567", "mappings": null}"#;
    let launch = json::parse(launch).expect("the launch is JSON");
    let Value::Object(identity) = &launch else {
        panic!("the launch is an object");
    };
    let failed = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out";
    // The name the reason names, and what stands for it: another value, or none; the last row
    // holds none of the four names.
    let rows: [(&str, Option<&str>); 7] = [
        ("the launch's own", None),
        ("profile", Some(r#""fis-write-latency""#)),
        ("role", Some(r#""client""#)),
        ("episode", Some(r#""stale""#)),
        (
            "revision",
            Some(r#""fedcba9876543210fedcba9876543210fedcba98""#),
        ),
        ("episode", None),
        ("profile", None),
    ];
    for (at, (name, other)) in rows.into_iter().enumerate() {
        let mut section = identity.clone();
        section.remove("mappings");
        section.insert("credited", Value::Bool(false));
        let cases = format!(r#"[{{"id": "c", "exit": 1, "summary": ["{failed}"]}}]"#);
        section.insert("cases", json::parse(&cases).expect("the cases are JSON"));
        match (at, other) {
            (0, _) => {}
            (_, Some(other)) => section.insert(name, json::parse(other).expect("JSON")),
            (6, None) => ["profile", "role", "episode", "revision"]
                .into_iter()
                .for_each(|name| drop(section.remove(name))),
            (_, None) => drop(section.remove(name)),
        }
        let mut receipt = crate::json::Object::new();
        receipt.insert("hardware", Value::Object(section));
        let receipt = Value::Object(receipt);
        let (first_failure, verdict) = with_episode(|episode| {
            let scratch = Path::new(episode.invocation.custody).with_file_name("named");
            fs::create_dir(&scratch).expect("the row's directory is made");
            let path = scratch.join("receipt.json");
            fs::write(&path, json::text(&receipt)).expect("the receipt is written");
            let log = scratch.join("case.log");
            fs::write(&log, format!("receipt: {}\n", path.display())).expect("written");
            (episode.case, episode.case_log) = (Some(Idle(0)), Some(log));
            episode.launch_identity = Some(launch.clone());
            let (store, mut seam) = (Delivered::new(), Idle(0));
            let mut record = Record::new(&store);
            let ended = episode.finish(&mut seam, &Disk, &mut record, false);
            assert_eq!(ended, Ok(()), "{at}");
            assert_eq!(seam.0, 0, "{at}: an uncredited receipt reaches no judge");
            let member = |key| episode.section.get(key).cloned();
            (member("first_failure"), member("verdict"))
        });
        let reason = match judged_names(&receipt, &launch) {
            None => {
                assert_eq!(at, 0, "the judge names each changed name");
                assert_eq!(verdict, Some(string("DISPROVEN")), "{at}");
                "the case's lane receipt is uncredited and its test failed".to_owned()
            }
            Some(judged) => {
                assert_eq!(verdict, Some(string("INCONCLUSIVE")), "{at}");
                let named = format!("the receipt names {name} ");
                assert!(judged.to_string().starts_with(&named), "{at}: {judged}");
                judged
                    .to_string()
                    .replacen("the receipt", "the case's lane receipt", 1)
            }
        };
        assert_eq!(first_failure, Some(string(&reason)), "{at}");
    }
}

/// A row of the case of the receipt that lacks the revision: what the receipt holds as its
/// first failure, a member in which it names another launch with that member's value, a
/// failure that stands in the section ahead of the finish, and the section's first failure
/// behind it.
type Unrevised<'a> = (
    Option<&'a str>,
    Option<(&'a str, &'a str)>,
    Option<&'a str>,
    &'a str,
);

/// A receipt that names the launch's profile, role and episode and records no revision is the
/// one a role saves where it ends ahead of its read of the host's facts. It gives no verdict of
/// its own, and the controller's reason, the judge's sentence of the missing name, carries the
/// receipt's own first failure, which says why the role ended: a controller that gives the
/// sentence alone fails the first row, and one that lets such a receipt on to its verdicts
/// disproves the case on the failed line the row's entry holds. The receipt's failure rides
/// with that name alone: a receipt with no first failure, one whose first failure is null, one
/// that also names another profile and one that names another revision each keep the sentence
/// of the name that differs; a controller that asks the name and not the missing value carries
/// another run's failure on the fifth row. A failure that stands in the section stays whole,
/// as the last row holds: the reason reaches the section only where none stands.
#[test]
fn a_receipt_that_lacks_the_revision_alone_gives_its_own_first_failure_and_no_verdict() {
    let revision = "0123456789abcdef0123456789abcdef01234567";
    let launch = format!(
        r#"{{"profile": "fis-read-latency", "role": "owner", "episode": "unit",
            "revision": "{revision}", "mappings": null}}"#
    );
    let launch = json::parse(&launch).expect("the launch is JSON");
    let Value::Object(identity) = &launch else {
        panic!("the launch is an object");
    };
    let failed = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out";
    let ended = "the run directory cannot be held: Permission denied (os error 13)";
    let quoted = format!("\"{ended}\"");
    let unrevised =
        format!("the case's lane receipt names revision None, not the launched '{revision}'");
    let own = format!("{unrevised}; the receipt's first failure: {ended}");
    let other = "the case's lane receipt names profile 'fis-write-latency', not the launched \
                 'fis-read-latency'";
    let moved = "fedcba9876543210fedcba9876543210fedcba98";
    let revised =
        format!("the case's lane receipt names revision '{moved}', not the launched '{revision}'");
    let stalled = "the case ended or stalled before its readiness";
    let rows: [Unrevised<'_>; 6] = [
        (Some(&quoted), None, None, &own),
        (None, None, None, &unrevised),
        (Some("null"), None, None, &unrevised),
        (
            Some(&quoted),
            Some(("profile", "fis-write-latency")),
            None,
            other,
        ),
        (Some(&quoted), Some(("revision", moved)), None, &revised),
        (Some(&quoted), None, Some(stalled), stalled),
    ];
    for (at, (first, another, standing, reason)) in rows.into_iter().enumerate() {
        let mut section = identity.clone();
        section.remove("mappings");
        section.remove("revision");
        section.insert("credited", Value::Bool(false));
        let cases = format!(r#"[{{"id": "c", "exit": 1, "summary": ["{failed}"]}}]"#);
        section.insert("cases", json::parse(&cases).expect("the cases are JSON"));
        if let Some(first) = first {
            section.insert("first_failure", json::parse(first).expect("JSON"));
        }
        if let Some((member, named)) = another {
            section.insert(member, string(named));
        }
        let mut receipt = crate::json::Object::new();
        receipt.insert("hardware", Value::Object(section));
        let receipt = Value::Object(receipt);
        let (first_failure, verdict) = with_episode(|episode| {
            let scratch = Path::new(episode.invocation.custody).with_file_name("named");
            fs::create_dir(&scratch).expect("the row's directory is made");
            let path = scratch.join("receipt.json");
            fs::write(&path, json::text(&receipt)).expect("the receipt is written");
            let log = scratch.join("case.log");
            fs::write(&log, format!("receipt: {}\n", path.display())).expect("written");
            (episode.case, episode.case_log) = (Some(Idle(0)), Some(log));
            episode.launch_identity = Some(launch.clone());
            if let Some(standing) = standing {
                let inconclusive = crate::fis_controller::section::Verdict::Inconclusive;
                episode
                    .section
                    .fail(inconclusive, Text::from(standing), None);
            }
            let (store, mut seam) = (Delivered::new(), Idle(0));
            let mut record = Record::new(&store);
            let ended = episode.finish(&mut seam, &Disk, &mut record, false);
            assert_eq!(ended, Ok(()), "{at}");
            assert_eq!(seam.0, 0, "{at}: an uncredited receipt reaches no judge");
            let member = |key| episode.section.get(key).cloned();
            (member("first_failure"), member("verdict"))
        });
        assert_eq!(verdict, Some(string("INCONCLUSIVE")), "{at}");
        assert_eq!(first_failure, Some(string(reason)), "{at}");
    }
}
