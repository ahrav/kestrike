//! The cases read `stop_recorded.json`, whose first member names the commit, the interpreter's release,
//! the recorder's command and the blob of each file the recorder loaded, and holds the recorder's
//! program. The recorder writes `<custody>` for its custody directory and `<boot>`
//! for the path of its boot identity; each case writes its own boot identity in a scratch directory.
//!
//! A change that departs by intent from a rule the recorded script held removes the rows that rule
//! decides in the same change and names them there with its reason; the repository's history keeps
//! the rows.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::{
    MarkerError, mark_dead_supervisor, unmark_custody, unmark_sentinel, write_custody_marker,
};
use crate::hardware_host::probe::{alone, chosen, finished};
use crate::hardware_host::within::{BESIDE, fifo, partner, released, returned_during, within};
use crate::hardware_host::{held_custody, held_custody_strict};
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

const BOOT: &str = "0123abcd-0000-4000-8000-00000000beef";

pub(crate) fn recorded() -> Object {
    match json::parse(include_str!("stop_recorded.json")).expect("the recorded file is JSON") {
        Value::Object(document) => document,
        other => panic!("the recorded file is an object, not {other:?}"),
    }
}

pub(crate) fn rows(document: &Object, name: &str) -> Vec<Object> {
    let Some(Value::Array(rows)) = document.get(name) else {
        panic!("the recorded file holds {name}");
    };
    rows.iter()
        .map(|row| match row {
            Value::Object(row) => row.clone(),
            other => panic!("a row of {name} is an object, not {other:?}"),
        })
        .collect()
}

pub(crate) fn text(row: &Object, name: &str) -> String {
    match row.get(name) {
        Some(Value::String(text)) => text.to_str().expect("a recorded text is UTF-8").to_owned(),
        other => panic!("the row's {name} is a text, not {other:?}"),
    }
}

pub(crate) fn boot(scratch: &Scratch) -> PathBuf {
    let path = scratch.0.join("boot_id");
    fs::write(&path, format!("{BOOT}\n")).expect("the boot identity is written");
    path
}

/// `listing` maps entry names to UTF-8 file contents. It returns `None` if `fs::read_dir` fails.
pub(crate) fn listing(directory: &Path) -> Option<BTreeMap<String, String>> {
    let entries = fs::read_dir(directory).ok()?;
    Some(
        entries
            .map(|entry| {
                let entry = entry.expect("the directory lists");
                let name = entry.file_name().to_str().expect("a UTF-8 name").to_owned();
                let body = fs::read_to_string(entry.path()).expect("each entry reads as UTF-8");
                (name, body)
            })
            .collect(),
    )
}

/// `files` replaces `<custody>` with `custody` in each recorded file body and returns `None` for a null
/// `files` field.
pub(crate) fn files(row: &Object, custody: &str) -> Option<BTreeMap<String, String>> {
    match row.get("files") {
        Some(Value::Null) => None,
        Some(Value::Object(files)) => Some(
            files
                .iter()
                .map(|(name, body)| {
                    let Value::String(body) = body else {
                        panic!("a recorded file is a text");
                    };
                    let body = body.to_str().expect("UTF-8").replace("<custody>", custody);
                    (name.to_str().expect("UTF-8").to_owned(), body)
                })
                .collect(),
        ),
        other => panic!("the row's files are an object or null, not {other:?}"),
    }
}

fn record(row: &Object) -> Object {
    match row.get("record") {
        Some(Value::Object(record)) => record.clone(),
        other => panic!("the row's record is an object, not {other:?}"),
    }
}

#[test]
fn every_recorded_marker_holds_the_script_s_bytes() {
    let document = recorded();
    let markers = rows(&document, "markers");
    assert_eq!(
        markers.len(),
        6,
        "the four names, a member boot and nested values"
    );
    for (at, row) in markers.iter().enumerate() {
        let scratch = Scratch::new("marker-bytes");
        let custody = scratch.0.join(format!("custody-{at}/deep"));
        let name = text(row, "name");
        write_custody_marker(&custody, &name, &record(row), &boot(&scratch))
            .expect("the marker is written");
        assert_eq!(listing(&custody), files(row, ""), "the marker {name}");
    }
}

fn held(record: &[(&str, Value)]) -> Object {
    let mut object = Object::new();
    for (key, value) in record {
        object.insert(*key, value.clone());
    }
    object
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn number(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

#[test]
fn a_write_without_a_boot_identity_of_the_kernel_s_shape_is_refused_and_makes_nothing() {
    let document = recorded();
    let refused = rows(&document, "refused");
    assert_eq!(refused.len(), 3);
    for row in refused {
        let scratch = Scratch::new("marker-refused");
        let path = scratch.0.join("boot_id");
        match text(&row, "boot").as_str() {
            "absent" => {}
            "malformed" => fs::write(&path, "not-a-boot-id\n").expect("written"),
            "upper" => fs::write(&path, format!("{}\n", BOOT.to_uppercase())).expect("written"),
            other => panic!("no recorded state {other}"),
        }
        let custody = scratch.0.join("custody");
        let record = held(&[("pgid", number(4343)), ("custody", string("held"))]);
        let error = write_custody_marker(&custody, "4343", &record, &path)
            .expect_err("the write is refused");
        assert!(matches!(error, MarkerError::Boot(_)), "{error:?}");
        let expected = text(&row, "error").replace("<boot>", path.to_str().expect("UTF-8"));
        assert_eq!(error.to_string(), expected);
        assert_eq!(row.get("made"), Some(&Value::Bool(false)));
        assert!(!custody.exists(), "no directory is made");
    }
}

pub(crate) fn decoded(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadecimal"))
        .collect()
}

#[test]
fn every_recorded_dead_supervisor_leaves_the_script_s_files_and_line() {
    let document = recorded();
    let dead = rows(&document, "dead");
    assert_eq!(
        dead.len(),
        13,
        "ten sentinels, a failed write and two labels"
    );
    for row in dead {
        let scratch = Scratch::new("marker-dead");
        let custody = scratch.0.join("custody");
        fs::create_dir(&custody).expect("the custody directory is made");
        let supervisor = match row.get("supervisor") {
            Some(Value::Integer(pid)) => pid.to_string().parse::<u32>().expect("a pid"),
            other => panic!("the row's supervisor is an integer, not {other:?}"),
        };
        match row.get("content") {
            Some(Value::String(hex)) => {
                let sentinel = custody.join(format!("starting-{supervisor}.json"));
                fs::write(sentinel, decoded(hex.to_str().expect("UTF-8"))).expect("written");
            }
            Some(Value::Null) => {}
            other => panic!("the row's content is a text or null, not {other:?}"),
        }
        let boot = match row.get("readable") {
            Some(Value::Bool(true)) => boot(&scratch),
            Some(Value::Bool(false)) => scratch.0.join("no-boot"),
            other => panic!("the row's readable is a boolean, not {other:?}"),
        };
        let line = mark_dead_supervisor(
            &custody,
            &Text::from(text(&row, "label").as_str()),
            supervisor,
            &Text::from(text(&row, "episode").as_str()),
            &Text::from(text(&row, "custody").as_str()),
            &boot,
        );
        let printed = text(&row, "printed")
            .replace("<custody>", custody.to_str().expect("UTF-8"))
            .replace("<boot>", boot.to_str().expect("UTF-8"));
        let returned = line.map(|line| format!("{}\n", line.to_str().expect("UTF-8")));
        let state = text(&row, "sentinel");
        assert_eq!(returned.unwrap_or_default(), printed, "the line of {state}");
        assert_eq!(listing(&custody), files(&row, ""), "the files of {state}");
    }
}

#[test]
fn the_sweep_s_marker_for_a_dead_supervisor_takes_over_its_sentinel() {
    let scratch = Scratch::new("marker-takes-over");
    let (custody, boot) = (scratch.0.join("custody"), boot(&scratch));
    let sentinel = held(&[
        ("pgid", Value::Null),
        ("supervisor", number(4242)),
        ("episode", string("e")),
        ("profile", string("p")),
        ("role", string("r")),
        ("case", string("the::case")),
        ("custody", string("unknown: the::case was starting")),
    ]);
    write_custody_marker(&custody, "starting-4242", &sentinel, &boot).expect("written");
    let died = Text::from("unknown; its supervisor died by signal 9");
    let (label, episode) = (Text::from("p/r"), Text::from("e"));
    assert_eq!(
        mark_dead_supervisor(&custody, &label, 4242, &episode, &died, &boot),
        None
    );
    let names: Vec<String> = listing(&custody).expect("listed").into_keys().collect();
    assert_eq!(names, ["supervisor-4242.json"]);
    let marker = parsed(&custody.join("supervisor-4242.json"));
    assert_eq!(marker.get("pgid"), Some(&Value::Null));
    assert_eq!(marker.get("case"), Some(&string("the::case")));
    let Some(Value::String(written)) = marker.get("custody") else {
        panic!("the marker holds its custody");
    };
    assert!(written.contains(&Text::from("the::case was starting")));
    assert_eq!(
        mark_dead_supervisor(&custody, &label, 4343, &episode, &died, &boot),
        None
    );
    assert_eq!(
        parsed(&custody.join("supervisor-4343.json")).get("case"),
        None
    );
}

pub(crate) fn parsed(path: &Path) -> Object {
    let text = fs::read_to_string(path).expect("the marker reads");
    match json::parse(&text).expect("the marker is JSON") {
        Value::Object(marker) => marker,
        other => panic!("the marker is an object, not {other:?}"),
    }
}

#[test]
fn an_unreadable_boot_identity_holds_every_marker_and_writes_none() {
    let scratch = Scratch::new("marker-unreadable-boot");
    let custody = scratch.0.join("custody");
    let record = held(&[
        ("pgid", number(1 << 22)),
        ("members", Value::Object(Object::new())),
    ]);
    write_custody_marker(&custody, "4194304", &record, &boot(&scratch)).expect("written");
    fs::write(custody.join("unbooted.json"), r#"{"pgid": null}"#).expect("written");
    let before = listing(&custody);
    let unreadable = scratch.0.join("no-such-boot-id");
    let refused = write_custody_marker(&custody, "4343", &record, &unreadable)
        .expect_err("no identity, no marker");
    assert!(refused.to_string().contains("boot identity"), "{refused}");
    assert_eq!(listing(&custody), before);
    let names: Vec<String> = before.expect("listed").into_keys().collect();
    assert_eq!(names, ["4194304.json", "unbooted.json"]);
}

#[test]
fn a_malformed_current_boot_identity_holds_every_marker_and_writes_none() {
    let scratch = Scratch::new("marker-malformed-boot");
    let custody = scratch.0.join("custody");
    let record = held(&[
        ("pgid", number(1 << 22)),
        ("members", Value::Object(Object::new())),
    ]);
    write_custody_marker(&custody, "4194304", &record, &boot(&scratch)).expect("written");
    let malformed = scratch.0.join("boot-id");
    fs::write(&malformed, "not-a-boot-id\n").expect("written");
    assert!(write_custody_marker(&custody, "4343", &record, &malformed).is_err());
    let names: Vec<String> = listing(&custody).expect("listed").into_keys().collect();
    assert_eq!(names, ["4194304.json"]);
}

#[test]
fn a_marker_name_that_holds_no_regular_file_is_refused_and_left_as_it_stands() {
    let scratch = Scratch::new("marker-irregular");
    let (custody, boot) = (scratch.0.join("custody"), boot(&scratch));
    fs::create_dir(&custody).expect("made");
    let target = scratch.0.join("target");
    fs::write(&target, "kept\n").expect("written");
    symlink(&target, custody.join("link.json")).expect("linked");
    symlink(scratch.0.join("nowhere"), custody.join("dangling.json")).expect("linked");
    fs::create_dir(custody.join("directory.json")).expect("made");
    fifo(&custody.join("fifo.json"));
    let earlier = format!("{{\"an earlier record\": \"{}\"}}\n", "x".repeat(80));
    fs::write(custody.join("regular.json"), &earlier).expect("written");
    let record = held(&[("pgid", Value::Null)]);
    for name in ["link", "dangling", "directory", "fifo"] {
        let path = custody.join(format!("{name}.json"));
        let (directory, written, identity) = (custody.clone(), record.clone(), boot.clone());
        let error = within(name, move || {
            write_custody_marker(&directory, name, &written, &identity)
        })
        .expect_err(name);
        assert!(
            matches!(error, MarkerError::Irregular(_)),
            "{name}: {error:?}"
        );
        assert_eq!(
            error.to_string(),
            format!(
                "{} is no regular file, so no custody marker is written there",
                path.display()
            )
        );
    }
    assert_eq!(fs::read_to_string(&target).expect("read"), "kept\n");
    assert!(
        !scratch.0.join("nowhere").exists(),
        "the dangling link's target stays absent"
    );
    assert!(
        fs::symlink_metadata(custody.join("link.json"))
            .expect("stands")
            .is_symlink()
    );
    let regular = custody.join("regular.json");
    let before = fs::metadata(&regular).expect("stands").ino();
    write_custody_marker(&custody, "regular", &record, &boot).expect("a regular file is rewritten");
    let rewritten = format!("{{\"boot\": \"{BOOT}\", \"pgid\": null}}\n");
    assert!(
        earlier.len() > rewritten.len(),
        "the earlier text is longer"
    );
    assert_eq!(fs::read_to_string(&regular).expect("read"), rewritten);
    assert_eq!(
        fs::metadata(&regular).expect("stands").ino(),
        before,
        "in place"
    );
}

/// `queue` requires a FIFO read end opened with `O_NONBLOCK` and reads from `pipe` once into a
/// buffer of `room` bytes. `queue` returns the bytes read. For `room > 0`, a read from an empty
/// FIFO yields `WouldBlock` while a writer is open and EOF after all writers close; `queue` returns
/// an empty vector for either outcome.
///
/// # Panics
///
/// `queue` panics where the read fails with an error other than `WouldBlock`.
fn queue(mut pipe: &fs::File, room: usize) -> Vec<u8> {
    let mut bytes = vec![0; room];
    let read = match pipe.read(&mut bytes) {
        Ok(read) => read,
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => 0,
        Err(error) => panic!("the read of the FIFO's queue fails: {error}"),
    };
    bytes.truncate(read);
    bytes
}

/// The test's thread holds the read end of the marker's FIFO, which turns the library's write-only
/// nonblocking open from `ENXIO` into a descriptor; the library refuses the FIFO and queues nothing
/// in it. The control keeps a write end open, so the empty FIFO yields `WouldBlock`; a subsequent
/// read detects the byte the control writes.
///
/// The test queues bytes in the sentinel's FIFO and closes its own write end before the library's
/// call. The library's read-only nonblocking open returns a descriptor with or without a writer.
/// The test's read end keeps the queue readable after the library unlinks the sentinel, and the
/// FIFO's second name lets the test hold a write end open during the read. The library preserves
/// the contents of the queue: the FIFO is a byte stream that the test alone writes, so one read
/// with room for one byte beyond the queued bytes detects both missing bytes and extra bytes.
///
/// A FIFO's reader sees end of file only after every copy of the write end is closed. A child that
/// another thread forks while a write end is open holds a copy of that close-on-exec descriptor
/// until it runs its program or exits. The test itself holds a write end open during each queue
/// check, so a nonblocking read of the empty FIFO returns `WouldBlock`. Each queue check therefore
/// reads the queue once.
#[test]
fn a_fifo_with_its_other_end_open_is_refused_by_the_opened_descriptor_s_status() {
    let scratch = Scratch::new("marker-open-fifo");
    let (custody, boot) = (scratch.0.join("custody"), boot(&scratch));
    fs::create_dir(&custody).expect("made");
    let marker = custody.join("4242.json");
    fifo(&marker);
    let reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&marker)
        .expect("the read end opens");
    let record = held(&[("pgid", number(4242))]);
    let error = write_custody_marker(&custody, "4242", &record, &boot).expect_err("refused");
    assert!(matches!(error, MarkerError::Irregular(_)), "{error:?}");
    let mut control = fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&marker)
        .expect("the control's write end opens");
    assert_eq!(queue(&reader, 1), b"", "nothing is written into the pipe");
    control
        .write_all(b"x")
        .expect("the control's byte is queued");
    assert_eq!(queue(&reader, 1), b"x", "a byte in the pipe is read");
    drop(control);
    let sentinel = custody.join("starting-5.json");
    fifo(&sentinel);
    let second = scratch.0.join("second-name");
    fs::hard_link(&sentinel, &second).expect("the FIFO takes a second name");
    let held_open = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&sentinel)
        .expect("the read end opens");
    let mut writer = fs::OpenOptions::new()
        .write(true)
        .open(&sentinel)
        .expect("the write end opens");
    let queued = br#"{"case": "piped::case"}"#;
    writer.write_all(queued).expect("queued");
    drop(writer);
    let (label, episode, died) = (Text::from("p/r"), Text::from("e"), Text::from("c"));
    let (directory, identity) = (custody.clone(), boot.clone());
    let (named, given, ended) = (label.clone(), episode.clone(), died.clone());
    let line = released(
        "the dead supervisor's marker over a FIFO sentinel whose writer the test closed",
        move || mark_dead_supervisor(&directory, &named, 5, &given, &ended, &identity),
        || partner(&sentinel),
    );
    assert_eq!(line, None);
    assert_eq!(parsed(&custody.join("supervisor-5.json")).get("case"), None);
    assert!(!sentinel.exists(), "the sentinel's name is removed");
    let _second_writer = fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&second)
        .expect("a second write end opens");
    assert_eq!(
        queue(&held_open, queued.len() + 1),
        queued,
        "the queued bytes stay unread"
    );
}

#[test]
fn a_sentinel_that_is_no_regular_file_names_no_case_and_its_name_is_removed() {
    let scratch = Scratch::new("marker-sentinel-link");
    let (custody, boot) = (scratch.0.join("custody"), boot(&scratch));
    fs::create_dir(&custody).expect("made");
    let target = scratch.0.join("sentinel");
    fs::write(&target, r#"{"case": "linked::case"}"#).expect("written");
    symlink(&target, custody.join("starting-1.json")).expect("linked");
    fifo(&custody.join("starting-2.json"));
    fs::copy(&target, custody.join("starting-3.json")).expect("copied");
    let (label, episode, died) = (Text::from("p/r"), Text::from("e"), Text::from("c"));
    for (supervisor, case) in [(1, None), (2, None), (3, Some(string("linked::case")))] {
        let sentinel = custody.join(format!("starting-{supervisor}.json"));
        let (directory, identity) = (custody.clone(), boot.clone());
        let (named, given, ended) = (label.clone(), episode.clone(), died.clone());
        let line = released(
            "the dead supervisor's marker over an irregular sentinel",
            move || mark_dead_supervisor(&directory, &named, supervisor, &given, &ended, &identity),
            || partner(&sentinel),
        );
        assert_eq!(line, None);
        let marker = parsed(&custody.join(format!("supervisor-{supervisor}.json")));
        assert_eq!(marker.get("case").cloned(), case, "supervisor {supervisor}");
        assert!(!sentinel.exists());
    }
    assert!(target.exists(), "the link's target stays");
}

#[test]
fn an_unmark_removes_its_marker_alone_and_passes_over_a_failed_removal() {
    let scratch = Scratch::new("marker-unmark");
    let custody = scratch.0.join("custody");
    fs::create_dir(&custody).expect("made");
    for name in [
        "4242.json",
        "4343.json",
        "starting-7.json",
        "starting-8.json",
    ] {
        fs::write(custody.join(name), "{}").expect("written");
    }
    fs::create_dir(custody.join("9.json")).expect("made");
    unmark_custody(&custody, 4242);
    unmark_sentinel(&custody, "starting-7");
    unmark_custody(&custody, 5555);
    unmark_sentinel(&custody, "starting-5555");
    unmark_custody(&custody, 9);
    unmark_custody(&scratch.0.join("absent"), 4343);
    let names: Vec<String> = fs::read_dir(&custody)
        .expect("listed")
        .map(|entry| {
            entry
                .expect("listed")
                .file_name()
                .into_string()
                .expect("UTF-8")
        })
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    assert_eq!(names, ["4343.json", "9.json", "starting-8.json"]);
}

#[test]
fn a_name_that_holds_a_slash_writes_and_removes_nothing_outside_the_directory() {
    let scratch = Scratch::new("marker-slash");
    let (custody, boot) = (scratch.0.join("custody"), boot(&scratch));
    let outside = scratch.0.join("outside.json");
    fs::write(&outside, "kept\n").expect("written");
    let record = held(&[("pgid", Value::Null)]);
    for name in [
        "../outside",
        outside.with_extension("").to_str().expect("UTF-8"),
    ] {
        let error = write_custody_marker(&custody, name, &record, &boot).expect_err(name);
        assert!(matches!(error, MarkerError::Name(_)), "{error:?}");
        assert_eq!(
            error.to_string(),
            format!(
                "{} holds a '/', so no custody marker is written under it",
                Text::from(name).repr()
            )
        );
        unmark_sentinel(&custody, name);
    }
    assert!(!custody.exists(), "no directory is made");
    let refused = write_custody_marker(&custody, "../outside", &record, &scratch.0.join("no-boot"))
        .expect_err("refused");
    assert!(matches!(refused, MarkerError::Boot(_)), "{refused:?}");
    assert!(
        !custody.exists(),
        "the boot check stands first and makes nothing"
    );
    write_custody_marker(&custody, "inside", &record, &boot).expect("a plain name is written");
    for name in [
        "../outside",
        outside.with_extension("").to_str().expect("UTF-8"),
    ] {
        unmark_sentinel(&custody, name);
    }
    assert_eq!(fs::read_to_string(&outside).expect("kept"), "kept\n");
    unmark_sentinel(&scratch.0, "outside");
    assert!(!outside.exists(), "a plain sentinel name is removed");
}

#[test]
fn a_directory_under_a_regular_file_is_a_system_error_that_names_it() {
    let scratch = Scratch::new("marker-system");
    let boot = boot(&scratch);
    fs::write(scratch.0.join("file"), "").expect("written");
    let custody = scratch.0.join("file/custody");
    let record = held(&[("pgid", Value::Null)]);
    let error = write_custody_marker(&custody, "4242", &record, &boot).expect_err("refused");
    assert!(matches!(error, MarkerError::System(_)), "{error:?}");
    assert_eq!(
        error.to_string(),
        format!(
            "[Errno 20] Not a directory: {}",
            Text::from_os(custody.as_os_str()).repr()
        )
    );
    let (label, episode) = (Text::from("p/r"), Text::from("e"));
    let line = mark_dead_supervisor(&custody, &label, 3, &episode, &Text::from("c"), &boot);
    let expected = format!(
        "- p/r: the custody marker could not be written under {}: {error}",
        custody.display()
    );
    assert_eq!(line, Some(Text::from(expected.as_str())));
}

#[test]
fn a_boot_path_that_is_no_utf_8_keeps_its_bytes_in_the_returned_line() {
    let scratch = Scratch::new("marker-boot-bytes");
    let custody = scratch.0.join("custody");
    let boot = scratch.0.join(std::ffi::OsStr::from_bytes(b"no-boot-\xff"));
    let (label, episode) = (Text::from("p/r"), Text::from("e"));
    let line = mark_dead_supervisor(&custody, &label, 3, &episode, &Text::from("c"), &boot);
    let expected = Text::from("- p/r: the custody marker could not be written under ");
    let mut expected = expected;
    expected.push_text(&Text::from_os(custody.as_os_str()));
    expected.push_text(&Text::from(": the boot identity at "));
    expected.push_text(&Text::from_os(boot.as_os_str()));
    expected.push_text(&Text::from(
        " is unreadable, so no custody marker can be written",
    ));
    assert_eq!(line, Some(expected));
    assert!(!custody.exists(), "no directory is made");
}

#[test]
fn a_sentinel_nested_within_the_parser_s_depth_names_its_case() {
    let scratch = Scratch::new("marker-deep-sentinel");
    let (custody, boot) = (scratch.0.join("custody"), boot(&scratch));
    fs::create_dir(&custody).expect("made");
    let depth = crate::json::MAX_DEPTH - 2;
    let nested = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    let sentinel = format!("{{\"deep\": {nested}, \"case\": \"deep::case\"}}");
    fs::write(custody.join("starting-6.json"), sentinel).expect("written");
    let (label, episode) = (Text::from("p/r"), Text::from("e"));
    assert_eq!(
        mark_dead_supervisor(&custody, &label, 6, &episode, &Text::from("c"), &boot),
        None
    );
    let marker = parsed(&custody.join("supervisor-6.json"));
    assert_eq!(marker.get("case"), Some(&string("deep::case")));
}

#[test]
fn an_open_the_kernel_refuses_is_a_system_error_that_names_the_marker() {
    let scratch = Scratch::new("marker-long-name");
    let (custody, boot) = (scratch.0.join("custody"), boot(&scratch));
    fs::create_dir(&custody).expect("made");
    let name = "n".repeat(252);
    let record = held(&[("pgid", Value::Null)]);
    let error = write_custody_marker(&custody, &name, &record, &boot).expect_err("refused");
    assert!(matches!(error, MarkerError::System(_)), "{error:?}");
    let path = custody.join(format!("{name}.json"));
    assert_eq!(
        error.to_string(),
        format!(
            "[Errno 36] File name too long: {}",
            Text::from_os(path.as_os_str()).repr()
        )
    );
    assert_eq!(listing(&custody), Some(BTreeMap::new()));
}

fn nested(depth: usize, object: bool) -> Value {
    let wrapped = |value: Value| {
        if object {
            let mut members = Object::new();
            members.insert("a", value);
            Value::Object(members)
        } else {
            Value::Array(vec![value])
        }
    };
    let mut value = wrapped(Value::Null);
    for _ in 1..depth {
        value = wrapped(value);
    }
    value
}

#[test]
fn a_member_nested_to_the_reader_s_depth_is_refused_and_one_level_less_is_written() {
    for object in [false, true] {
        let scratch = Scratch::new("marker-depth");
        let (custody, boot) = (scratch.0.join("custody"), boot(&scratch));
        let proc = scratch.0.join("proc");
        fs::create_dir(&proc).expect("an empty table");
        let deepest = held(&[
            ("pgid", Value::Null),
            ("deep", nested(json::MAX_DEPTH - 1, object)),
        ]);
        write_custody_marker(&custody, "kept", &deepest, &boot).expect("written");
        let depth = json::MAX_DEPTH - 1;
        let (open, close) = if object {
            ("{\"a\": ", "}")
        } else {
            ("[", "]")
        };
        let line = format!(
            "{{\"boot\": \"{BOOT}\", \"deep\": {}null{}, \"pgid\": null}}\n",
            open.repeat(depth),
            close.repeat(depth)
        );
        assert_eq!(
            fs::read_to_string(custody.join("kept.json")).expect("read"),
            line,
            "the deepest marker's bytes"
        );
        let read = held_custody(&custody, &proc, &boot).expect("judged");
        let shallow = held(&[("pgid", Value::Null), ("deep", Value::Null)]);
        write_custody_marker(&custody, "kept", &shallow, &boot).expect("written");
        let control = held_custody(&custody, &proc, &boot).expect("judged");
        assert_eq!(
            read, control,
            "the reader judges the deepest marker as a shallow one"
        );
        let earlier = custody.join("refused.json");
        fs::write(&earlier, "earlier\n").expect("written");
        let deeper = held(&[("deep", nested(json::MAX_DEPTH, object))]);
        let error = write_custody_marker(&custody, "refused", &deeper, &boot).expect_err("refused");
        assert!(matches!(error, MarkerError::Depth(_)), "{error:?}");
        assert_eq!(
            error.to_string(),
            format!(
                "'deep' nests {} levels or more, so no custody marker is written",
                json::MAX_DEPTH
            )
        );
        assert_eq!(fs::read_to_string(&earlier).expect("kept"), "earlier\n");
        let absent = scratch.0.join("absent");
        let error = write_custody_marker(&absent, "refused", &deeper, &boot).expect_err("refused");
        assert!(matches!(error, MarkerError::Depth(_)), "{error:?}");
        assert!(!absent.exists(), "no directory is made");
    }
}

/// Runs in a child of [`an_empty_directory_names_the_working_directory`] alone, in the working
/// directory `<probe>/cwd`, and returns at once in any other run.
#[test]
fn empty_directory_probe() {
    let Some(directory) = chosen("hardware_host::marker::tests::empty_directory_probe") else {
        return;
    };
    std::env::set_current_dir(directory.join("cwd")).expect("the working directory is set");
    let (empty, boot, proc) = (
        Path::new(""),
        directory.join("boot_id"),
        directory.join("proc"),
    );
    assert_eq!(
        held_custody(empty, &proc, &boot).expect("judged"),
        Vec::<Text>::new()
    );
    assert!(matches!(
        held_custody_strict(empty, &proc, &boot),
        Err(crate::hardware_host::CustodyError::Listing(_))
    ));
    assert!(
        !held_custody(Path::new("."), &proc, &boot)
            .expect("judged")
            .is_empty(),
        "the unreadable marker holds the host by the name ."
    );
    let record = held(&[("pgid", number(4242))]);
    write_custody_marker(empty, "4242", &record, &boot).expect("written");
    assert!(
        Path::new("4242.json").exists(),
        "the marker stands in the working directory"
    );
    unmark_custody(empty, 4242);
    assert!(
        !Path::new("4242.json").exists(),
        "the unmark removes it there"
    );
    fs::write("starting-5.json", r#"{"case": "the::case"}"#).expect("written");
    fs::write("x.json", "{}").expect("written");
    let (label, episode, died) = (Text::from("p/r"), Text::from("e"), Text::from("c"));
    assert_eq!(
        mark_dead_supervisor(empty, &label, 5, &episode, &died, &boot),
        None
    );
    unmark_sentinel(empty, "x");
    finished(&directory);
}

#[test]
fn an_empty_directory_names_the_working_directory() {
    let scratch = Scratch::new("marker-empty-directory");
    boot(&scratch);
    let cwd = scratch.0.join("cwd");
    for made in [&cwd, &scratch.0.join("proc")] {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(made)
            .expect("made");
    }
    fs::write(cwd.join("held.json"), "no JSON").expect("written");
    alone(
        "hardware_host::marker::tests::empty_directory_probe",
        &scratch.0,
        None,
    );
    let names: Vec<String> = listing(&cwd).expect("listed").into_keys().collect();
    assert_eq!(names, ["held.json", "supervisor-5.json"]);
    let marker = parsed(&cwd.join("supervisor-5.json"));
    assert_eq!(marker.get("case"), Some(&string("the::case")));
}

/// Runs in a child of [`a_new_marker_takes_mode_0666`] alone, under umask 0, and returns at once in
/// any other run: it makes a control file of mode 0666 and a marker in the directory it is given.
#[test]
fn marker_mode_probe() {
    let Some(directory) = chosen("hardware_host::marker::tests::marker_mode_probe") else {
        return;
    };
    fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o666)
        .open(directory.join("control"))
        .expect("the control is made");
    let record = held(&[("pgid", Value::Null)]);
    write_custody_marker(&directory, "made", &record, &directory.join("boot_id")).expect("written");
    finished(&directory);
}

#[test]
fn a_new_marker_takes_mode_0666() {
    let scratch = Scratch::new("marker-mode");
    boot(&scratch);
    alone(
        "hardware_host::marker::tests::marker_mode_probe",
        &scratch.0,
        Some("umask 0"),
    );
    let mode = |name: &str| {
        fs::metadata(scratch.0.join(name))
            .unwrap_or_else(|error| panic!("{name} stands: {error}"))
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode("control"), 0o666);
    assert_eq!(mode("made.json"), 0o666);
}

/// The marker's open, which keeps `O_NOFOLLOW` and its own errors, holds the rule of an open
/// that does not wait, for a read and for a write.
#[test]
fn the_marker_s_open_waits_for_no_end_and_gives_a_regular_file_alone() {
    crate::hardware_host::within::waits_for_no_end("the marker's open for a read", |path| {
        super::opened(path, fs::OpenOptions::new().read(true)).is_ok()
    });
    crate::hardware_host::within::waits_for_no_end("the marker's open for a write", |path| {
        super::opened(path, fs::OpenOptions::new().write(true)).is_ok()
    });
}

/// The sweep reads a dead supervisor's sentinel within a bound of its own, 32 KiB, and a longer
/// sentinel names no case, as one that cannot be read. Each sentinel of the case is a whole
/// record with white space behind it, written as bytes, so a read to the file's end takes the
/// longer one for its record: the case fails there for the missing bound and not for what the
/// file holds. A sentinel of exactly the bound still gives its case.
///
/// A sentinel of twice the bound holds the read to its length, which the marker does not show:
/// the reads of that call return the bound and one byte of the sentinel to the thread, with
/// [`BESIDE`] for the boot identity. A read to the file's end that turns the sentinel down by
/// its length afterwards writes the same marker and fails there.
#[test]
fn a_sentinel_is_read_within_its_own_bound_and_one_byte_past_it_names_no_case() {
    let bound = 32 << 10;
    let scratch = Scratch::new("marker-sentinel-bound");
    let (custody, boot) = (scratch.0.join("custody"), boot(&scratch));
    fs::create_dir(&custody).expect("the custody directory is made");
    let died = Text::from("unknown; its supervisor died by signal 9");
    let (label, episode) = (Text::from("p/r"), Text::from("e"));
    let case = |supervisor: u32, length: usize| {
        let sentinel = custody.join(format!("starting-{supervisor}.json"));
        let mut bytes = br#"{"case": "the::case"}"#.to_vec();
        bytes.resize(length, b' ');
        crate::hit_gate::test_support::fitting(&sentinel, length);
        fs::write(&sentinel, bytes).expect("the sentinel is written");
        let (marked, read) = returned_during(|| {
            mark_dead_supervisor(&custody, &label, supervisor, &episode, &died, &boot)
        });
        assert_eq!(marked, None, "{length}: the marker is written");
        let marker = parsed(&custody.join(format!("supervisor-{supervisor}.json")));
        (marker.get("case").cloned(), read)
    };
    assert_eq!(
        case(1, bound).0,
        Some(string("the::case")),
        "a sentinel of the bound"
    );
    assert_eq!(
        case(2, bound + 1).0,
        None,
        "a sentinel one byte past the bound"
    );
    let (named, read) = case(3, 2 * bound);
    assert_eq!(named, None, "a sentinel of twice the bound");
    if let Some(read) = read {
        let bound = u64::try_from(bound).expect("the bound fits 64 bits");
        assert!(
            bound < read && read <= bound + 1 + BESIDE,
            "the sweep's reads returned {read} bytes beside a sentinel of twice the bound"
        );
    }
}

/// The sweep writes the sentinel's `case` into the supervisor's marker twice, inside `custody`
/// and as `case`, and the marker's line writes a DEL byte as an escape of six bytes, the most a
/// byte of a sentinel becomes. A sentinel that fills its bound with a `case` of DEL bytes shows
/// the most that a byte of a sentinel adds to a marker: twelve bytes for each byte of the `case`,
/// which with this case's short label, episode and custody sentence stays within the 1 MiB that
/// the census reads of a marker, so the census names the marker's profile and role. It is the
/// worst growth for a byte of a sentinel and not the longest marker: the label, the episode and
/// the custody sentence that a caller hands in have no bound. A sentinel of four times the bound
/// names no case, and the census names its marker's
/// profile and role as well: a read that takes such a sentinel writes its `case` twice, the
/// marker passes the census's bound, and the census reads the sweep's own marker as one that
/// cannot be read.
#[test]
fn a_sentinel_at_and_past_its_bound_leaves_a_marker_the_census_reads_by_profile_and_role() {
    const DIED: &str = "unknown; its supervisor died by signal 9";
    let (bound, most) = (32 << 10, 1 << 20);
    let scratch = Scratch::new("marker-sentinel-fills");
    let (custody, boot) = (scratch.0.join("custody"), boot(&scratch));
    let table = scratch.0.join("proc");
    fs::create_dir(&custody).expect("the custody directory is made");
    fs::create_dir(&table).expect("the process table is made");
    let (label, episode) = (Text::from("p/r"), Text::from("e"));
    let around = br#"{"case": ""}"#.len();
    for (supervisor, length, named) in [(1, bound, true), (2, 4 * bound, false)] {
        let filled = "\u{7f}".repeat(length - around);
        let sentinel = custody.join(format!("starting-{supervisor}.json"));
        let bytes = format!(r#"{{"case": "{filled}"}}"#).into_bytes();
        assert_eq!(bytes.len(), length, "the sentinel holds {length} bytes");
        // A sweep that takes this sentinel whole writes twelve bytes of the marker for each byte
        // of its `case`, and a sweep that wrongly takes the second row's sentinel writes a
        // marker past the census's bound. The soft file-size limit is asked for that marker,
        // with a page for its other members, ahead of the row's first write: a write past the
        // limit ends the whole test process.
        let marker = custody.join(format!("supervisor-{supervisor}.json"));
        crate::hit_gate::test_support::fitting(&marker, 12 * length + 4096);
        fs::write(&sentinel, bytes).expect("the sentinel is written");
        let died = Text::from(DIED);
        let marked = mark_dead_supervisor(&custody, &label, supervisor, &episode, &died, &boot);
        assert_eq!(marked, None, "{length}: the marker is written");
        let written = fs::metadata(&marker).expect("the marker stands").len();
        let written = usize::try_from(written).expect("a length fits usize");
        let custody_text = if named {
            format!("{DIED}; {filled} was starting")
        } else {
            DIED.to_owned()
        };
        let line = format!(
            "an unknown group of p/r (episode e): {custody_text}; remove {} once its case is \
             contained",
            marker.display()
        );
        let held = held_custody(&custody, &table, &boot).expect("the census reads");
        assert_eq!(held, [Text::from(line)], "{length}: the census's line");
        let case = parsed(&marker).get("case").cloned();
        if named {
            assert_eq!(case, Some(string(&filled)), "{length}: the case");
            assert!(
                12 * filled.len() <= written && written <= most,
                "{length}: the marker holds {written} bytes"
            );
        } else {
            assert_eq!(case, None, "{length}: the case");
        }
        fs::remove_file(&marker).expect("the marker goes");
    }
}

/// The marker by which a kill form's case of the host pair's exercise reserves its host is one that the
/// lane reads as holding it, under the lane's own custody directory. The marker's line is the one kept
/// among that exercise's fixtures, which the exercise's own case compares with what its writer gives.
/// The lane's writer gives the same bytes for the same members, so the exercise writes the lane's form.
/// Under the boot the marker records, a sweep's read gives the host as held, with the marker's custody
/// and release texts, and the marker stands; under another boot it holds nothing and is removed. The
/// exercise module names the custody directory once, and that path is the lane's constant: an exercise
/// that wrote its marker under another directory would leave a host that no sweep reads as held.
#[test]
fn the_exercise_s_kill_marker_holds_its_host_to_the_boot_under_the_lane_s_custody_directory() {
    let kept = include_str!("../../../kestrike/src/net/host_pair_tests/fixtures/kill-marker.json");
    let kept_boot = "6f2a9a1c-0000-4000-8000-000000000001";
    let scratch = Scratch::new("marker-kill");
    let (custody, boot) = (scratch.0.join("custody"), scratch.0.join("boot"));
    fs::create_dir(scratch.0.join("proc")).expect("made");
    fs::write(&boot, kept_boot).expect("written");
    let members = [
        (
            "custody",
            "exclusive use of this host for the kill of kestrike-owner@lab.service",
        ),
        ("profile", "owner-standby-takeover"),
        ("release", "the host has booted"),
        ("role", "owner"),
    ];
    let mut record = Object::new();
    record.insert("pgid", Value::Null);
    for (member, text) in members {
        record.insert(member, Value::String(Text::from(text)));
    }
    let name = "kill-kestrike-owner@lab.service";
    write_custody_marker(&custody, name, &record, &boot).expect("written");
    let marker = custody.join(format!("{name}.json"));
    assert_eq!(fs::read_to_string(&marker).expect("the marker"), kept);
    let held = held_custody(&custody, &scratch.0.join("proc"), &boot).expect("judged");
    let held: Vec<String> = held.iter().map(ToString::to_string).collect();
    let line = format!(
        "an unknown group of owner-standby-takeover/owner (episode None): exclusive use of this host \
         for the kill of kestrike-owner@lab.service; remove {} once the host has booted",
        marker.display()
    );
    assert_eq!(held, [line]);
    assert!(marker.exists(), "a marker of the running boot stands");
    fs::write(&boot, BOOT).expect("written");
    let held = held_custody(&custody, &scratch.0.join("proc"), &boot).expect("judged");
    assert!(held.is_empty() && !marker.exists(), "{held:?}");

    let exercise = include_str!("../../../kestrike/src/net/host_pair_tests/exercise.rs");
    let named = |line: &&str| line.starts_with("const CUSTODY_DIR: &str = ");
    let named: Vec<&str> = exercise.lines().filter(named).collect();
    let lane = crate::hardware_lane::CUSTODY_DIR;
    assert_eq!(named, [format!("const CUSTODY_DIR: &str = \"{lane}\";")]);
}
