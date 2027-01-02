//! These tests check the readers and value rules of `shared` against rows from
//! `shapes_recorded.json`. The tests use the name of each file row to set up its entry in a scratch
//! directory.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};

use super::shared::{
    Link, PINS_BYTES, PINS_LINES, READ_DEPTH, READ_LIMIT, Unread, bounded_read, dict_of, nonblank,
    open_nowait, pin_lines, positive, read_json, same_json,
};
use super::test_support::{
    BUFFER_NO_ROOM, ROOM, args, ascii_or_utf8, case, field, fifo_at, items, object, padded,
    recorded_rows, unwaited,
};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

fn returned(row: &Value) -> Option<&Value> {
    object(row).get("returned")
}

fn message(row: &Value) -> &str {
    ascii_or_utf8(field(row, "message"))
}

fn byte(value: &Value) -> u8 {
    json::line(value).parse().expect("a byte")
}

#[test]
fn same_json_holds_only_for_one_value_of_one_type_at_every_level() {
    let rows = recorded_rows("same_json");
    assert_eq!(rows.len(), 63);
    for row in rows {
        let [left, right] = args(row) else {
            panic!("{}: two arguments", case(row))
        };
        let Some(Value::Bool(same)) = returned(row) else {
            panic!("{}: a boolean", case(row))
        };
        assert_eq!(same_json(left, right), *same, "{}", case(row));
    }
}

#[test]
fn each_predicate_takes_its_kind_alone() {
    let mut counted = 0;
    for (function, rule) in [
        ("nonblank", nonblank as fn(&Value) -> bool),
        ("positive", positive),
    ] {
        for row in recorded_rows(function) {
            let Some(Value::Bool(holds)) = returned(row) else {
                panic!("{}: a boolean", case(row))
            };
            assert_eq!(rule(&args(row)[0]), *holds, "{}", case(row));
            counted += 1;
        }
    }
    for row in recorded_rows("dict_of") {
        let wanted = returned(row).expect("dict_of returns");
        let got = Value::Object(dict_of(&args(row)[0]).into_owned());
        assert_eq!(json::line(&got), json::line(wanted), "{}", case(row));
        counted += 1;
    }
    assert_eq!(counted, 50);
}

fn private_dir(path: &Path) {
    DirBuilder::new().mode(0o700).create(path).unwrap();
}

/// `place` writes a file of the row's `text` or `bytes`, makes a directory of mode 0700, or makes a
/// symlink to the target named by `link`. For an `absent` or a `named` entry, `place` leaves `path`
/// unchanged.
fn place(path: &Path, spec: &Value) {
    let spec = object(spec);
    if let Some(text) = spec.get("text") {
        let Value::String(text) = text else {
            panic!("a text")
        };
        fs::write(path, text.to_str().expect("UTF-8 text")).unwrap();
    } else if let Some(bytes) = spec.get("bytes") {
        fs::write(path, items(bytes).iter().map(byte).collect::<Vec<_>>()).unwrap();
    } else if spec.get("directory").is_some() {
        private_dir(path);
    } else if let Some(target) = spec.get("link") {
        symlink(ascii_or_utf8(target), path).unwrap();
    } else {
        let kind = ["absent", "named"]
            .iter()
            .any(|kind| spec.get(kind).is_some());
        assert!(kind, "a known kind of file");
    }
}

fn sentence(result: Result<Value, super::shared::Crash>) -> String {
    let crash = result.expect_err("a crash");
    crash.sentence().to_str().expect("UTF-8").to_owned()
}

#[test]
fn a_file_that_cannot_be_read_is_a_crash_that_names_it() {
    let scratch = Scratch::new("read-json");
    fs::write(scratch.0.join("target.json"), "{\"x\": 1}").unwrap();
    let rows = recorded_rows("read_json");
    assert_eq!(rows.len(), 33);
    assert_eq!(READ_DEPTH, 256);
    let mut deep = Vec::new();
    for row in rows {
        let name = ascii_or_utf8(&args(row)[0]);
        let opened = ascii_or_utf8(field(row, "opened"));
        assert!(!name.split('/').any(|part| part == ".."), "{name}");
        let rooted = name.strip_prefix("//");
        let path = match rooted {
            Some(rest) => PathBuf::from(format!("/{}/{rest}", scratch.0.display())),
            None => scratch.0.join(name),
        };
        place(&path, field(row, "file"));
        let shown = Text::from_os(path.as_os_str());
        let prefix = format!("unreadable {shown}: ");
        let got = read_json(&path);
        let Some(wanted) = returned(row) else {
            let reason = sentence(got);
            let reason = reason
                .strip_prefix(&prefix)
                .expect("the crash names the path");
            let script = message(row)
                .strip_prefix(&format!("unreadable {name}: "))
                .unwrap();
            if let "FileNotFoundError" | "IsADirectoryError" = ascii_or_utf8(field(row, "cause")) {
                let full = match (opened, opened.strip_prefix("//")) {
                    (".", _) => scratch.0.clone(),
                    (_, Some(rest)) => PathBuf::from(format!("/{}/{rest}", scratch.0.display())),
                    _ => scratch.0.join(opened),
                };
                let repr = crate::python::repr_3_9(&Value::String(Text::from_os(full.as_os_str())));
                let quoted = crate::python::repr_3_9(&Value::String(Text::from(opened)));
                let named = script.replace(&quoted, &repr);
                assert_eq!(reason, named, "{}", case(row));
            }
            continue;
        };
        if object(row).get("difference").is_some() {
            let refusal = format!("{prefix}it nests deeper than 256 levels");
            assert_eq!(sentence(got), refusal, "{}", case(row));
            deep.push(case(row));
        } else {
            let value = got.unwrap_or_else(|crash| panic!("{}: {crash}", case(row)));
            assert_eq!(json::line(&value), json::line(wanted), "{}", case(row));
        }
    }
    assert_eq!(
        deep,
        [
            "arrays nested 257 levels",
            "objects nested 257 levels",
            "an object of arrays nested 257 levels"
        ]
    );
}

#[test]
fn a_fifo_with_no_writer_and_a_device_are_no_regular_file_and_get_no_wait() {
    let scratch = Scratch::new("read-fifo");
    let fifo = scratch.0.join("fifo.json");
    fifo_at(&fifo);
    let read = fifo.clone();
    let from_fifo = unwaited(&fifo, move || sentence(read_json(&read)));
    let refused = |path: &Path| format!("unreadable {}: it is no regular file", path.display());
    assert_eq!(from_fifo, refused(&fifo));
    let null = Path::new("/dev/null");
    assert_eq!(sentence(read_json(null)), refused(null));
}

#[test]
fn a_fifo_that_holds_bytes_is_refused_by_each_reader_with_its_bytes_unread() {
    use std::io::{Read as _, Write as _};
    let scratch = Scratch::new("read-queued");
    let fifo = scratch.0.join("queued.json");
    fifo_at(&fifo);
    let mut held = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    held.write_all(b"{}\n").unwrap();
    let shown = fifo.display().to_string();
    let read = fifo.clone();
    assert_eq!(
        unwaited(&fifo, move || sentence(read_json(&read))),
        format!("unreadable {shown}: it is no regular file")
    );
    let read = fifo.clone();
    let bounded = unwaited(&fifo, move || {
        bounded_read(open_nowait(&read, Link::Followed).unwrap(), READ_LIMIT)
    });
    assert_eq!(
        bounded,
        Err(Unread::Refused("it is no regular file".to_owned()))
    );
    #[cfg(target_os = "linux")]
    {
        let declared = |path: &Path| match crate::scan_barriers::read_declaration(path) {
            Err(crate::scan_barriers::End::Refused(refusal)) => refusal.sentence().to_string(),
            _ => panic!("the declaration at {} is read", path.display()),
        };
        let read = fifo.clone();
        assert_eq!(
            unwaited(&fifo, move || declared(&read)),
            format!("unreadable declaration {shown}: it is no regular file")
        );
        assert_eq!(
            declared(Path::new("/dev/null")),
            "unreadable declaration /dev/null: it is no regular file"
        );
    }
    let mut queued = [0u8; 8];
    assert_eq!(held.read(&mut queued).ok(), Some(3), "a reader took bytes");
    assert_eq!(&queued[..3], b"{}\n");
}

#[test]
fn depth_counts_each_level_of_arrays_and_objects() {
    for (text, levels) in [
        ("1", 0),
        ("[]", 1),
        ("{}", 1),
        ("[[]]", 2),
        ("{\"a\": {}}", 2),
        ("[0, [], [[1]]]", 3),
        ("\"[[\\\"[\"", 0),
        ("{\"a\": [[[]]], \"a\": 1}", 4),
    ] {
        assert_eq!(super::shared::depth(text), levels, "{text}");
    }
}

#[test]
fn a_deep_value_that_a_repeated_name_replaces_is_refused() {
    let scratch = Scratch::new("read-replaced");
    let path = scratch.0.join("replaced.json");
    let deep = format!("{}{}", "[".repeat(256), "]".repeat(256));
    fs::write(&path, format!("{{\"a\": {deep}, \"a\": 1}}")).unwrap();
    let refusal = format!(
        "unreadable {}: it nests deeper than 256 levels",
        path.display()
    );
    assert_eq!(sentence(read_json(&path)), refusal);
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_over_the_read_limit_is_a_crash_and_one_at_the_limit_is_decoded() {
    let scratch = Scratch::new("read-limit");
    let path = scratch.0.join("sparse.json");
    let file = File::create(&path).unwrap();
    let prefix = format!("unreadable {}: ", path.display());
    let longest = usize::try_from(READ_LIMIT + 1).unwrap();
    crate::fixtures::fits(longest).expect("RLIMIT_FSIZE admits a file one byte over the limit");
    file.set_len(READ_LIMIT).unwrap();
    let at_limit = sentence(read_json(&path));
    assert_eq!(at_limit, format!("{prefix}expected a value at byte 0"));
    file.set_len(READ_LIMIT + 1).unwrap();
    let over = sentence(read_json(&path));
    assert_eq!(over, format!("{prefix}it holds more than 1073741824 bytes"));
}

/// Both readers refuse a file over their limit by its size, and neither moves the position of the
/// open file. The file is one byte over a limit of 1 MiB and is read under a thread limit of 256 KiB
/// on the heap, so a reader that filled its buffer up to its own limit would end at the buffer's
/// refusal. A second descriptor of each open file shares its position, which an ordinary read ahead
/// of the judgment would have moved, even one of a single byte. A read at an offset, or one that seeks
/// back, would leave it, so the case does not hold that no byte is read.
#[test]
fn a_file_over_the_limit_is_refused_by_its_size_with_no_buffer() {
    use super::shared::{NUMBER_BYTES, read_opened};
    use std::io::Seek;
    const LIMIT: u64 = 1 << 20;
    let scratch = Scratch::new("read-size");
    let path = scratch.0.join("sparse.json");
    File::create(&path).unwrap().set_len(LIMIT + 1).unwrap();
    let files = [(); 2].map(|()| File::open(&path).unwrap());
    let held = files.each_ref().map(|file| file.try_clone().unwrap());
    let [document, bytes] = files;
    let read = crate::heap::limited(1 << 18, || {
        read_opened(document, &path, LIMIT, NUMBER_BYTES, json::try_parse)
    });
    let bounded = crate::heap::limited(1 << 18, || bounded_read(bytes, LIMIT));
    let refused = "it holds more than 1048576 bytes";
    let sentences = format!("unreadable {}: {refused}", path.display());
    let refusal = Err(Unread::Refused(refused.into()));
    assert_eq!((sentence(read), bounded), (sentences, refusal));
    let read = held.map(|mut file| file.stream_position().unwrap());
    assert_eq!(read, [0, 0], "the position stands");
}

/// A regular file that tells no position is judged by the bound of its read, whatever its status
/// says. A pipe stands for the descriptor of one: it does not seek, and it is lent with the status
/// of a regular file of the row's size.
#[test]
fn a_file_that_tells_no_position_is_judged_by_its_read() {
    use super::shared::sized_read;
    use std::io::Write;
    use std::os::fd::OwnedFd;
    let scratch = Scratch::new("read-unseekable");
    let regular = File::create(scratch.0.join("file")).unwrap();
    for (size, bytes, wanted) in [
        (4, "abcd", Some("abcd")),
        (5, "abcd", Some("abcd")),
        (5, "abcde", None),
    ] {
        regular.set_len(size).unwrap();
        let (reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(bytes.as_bytes()).unwrap();
        drop(writer);
        let file = File::from(OwnedFd::from(reader));
        let read = sized_read(&file, &regular.metadata().unwrap(), 4);
        let wanted = wanted.map(|text| text.as_bytes().to_vec());
        assert_eq!(read.unwrap(), wanted, "{size} bytes, {bytes}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_read_limit_is_the_hit_gates() {
    assert_eq!(READ_LIMIT, crate::hit_gate::READ_LIMIT);
}

#[test]
fn a_bounded_read_refuses_what_is_no_regular_file_or_holds_more() {
    let scratch = Scratch::new("bounded-read");
    let rows = recorded_rows("bounded_read");
    assert_eq!(rows.len(), 8);
    for row in rows {
        let [name, limit] = args(row) else {
            panic!("{}: a name and a limit", case(row))
        };
        let (name, limit) = (ascii_or_utf8(name), json::line(limit).parse().unwrap());
        let spec = field(row, "file");
        let path = if name.starts_with('/') {
            Path::new(name).to_path_buf()
        } else {
            scratch.0.join(name)
        };
        let mut options = OpenOptions::new();
        options.read(true);
        if object(spec)
            .get("text")
            .or(object(spec).get("bytes"))
            .is_some()
        {
            place(&path, spec);
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        } else if object(spec).get("directory").is_some() {
            place(&path, spec);
        }
        let got = bounded_read(options.open(&path).unwrap(), limit);
        match (returned(row), object(row).get("raised").map(ascii_or_utf8)) {
            (Some(bytes), _) => {
                let bytes: Vec<u8> = items(bytes).iter().map(byte).collect();
                assert_eq!(got, Ok(bytes), "{}", case(row));
            }
            (None, Some("ValueError")) => {
                assert_eq!(
                    got,
                    Err(Unread::Refused(message(row).into())),
                    "{}",
                    case(row)
                );
            }
            (None, Some("IsADirectoryError")) => {
                let ours = "[Errno 21] Is a directory";
                assert_eq!(got, Err(Unread::System(ours.into())), "{}", case(row));
                let number = message(row).strip_prefix(ours).unwrap().strip_prefix(": ");
                assert!(
                    number.is_some_and(|n| n.parse::<u32>().is_ok()),
                    "{}",
                    case(row)
                );
            }
            (None, raised) => panic!("{}: {raised:?}", case(row)),
        }
    }
}

#[test]
fn a_bounded_read_counts_its_limit_from_the_files_position() {
    use std::io::{Seek, SeekFrom};
    let scratch = Scratch::new("bounded-position");
    let path = scratch.0.join("three");
    fs::write(&path, "abc").unwrap();
    let at_one = || {
        let mut file = File::open(&path).unwrap();
        file.seek(SeekFrom::Start(1)).unwrap();
        file
    };
    assert_eq!(bounded_read(at_one(), 2), Ok(b"bc".to_vec()));
    let over = Unread::Refused("it holds more than 1 bytes".into());
    assert_eq!(bounded_read(at_one(), 1), Err(over));
}

#[test]
fn a_relative_path_is_spelled_as_pathlib_spells_it() {
    for (given, opened) in [
        ("", "."),
        (".", "."),
        ("./", "."),
        ("./target.json", "target.json"),
        ("a/./b/", "a/b"),
        ("none//x/", "none/x"),
        ("target.json/.", "target.json"),
        ("//x", "//x"),
        ("///x", "/x"),
    ] {
        let spelled = super::shared::spelled(Path::new(given));
        assert_eq!(
            spelled.as_os_str().as_bytes(),
            opened.as_bytes(),
            "{given:?}"
        );
    }
}

#[test]
fn the_readers_stop_one_byte_past_the_limit() {
    use std::io::Seek;
    let scratch = Scratch::new("read-stop");
    let path = scratch.0.join("six");
    fs::write(&path, "abcdef").unwrap();
    let mut file = File::open(&path).unwrap();
    assert_eq!(super::shared::read_at_most(&file, 2).unwrap(), None);
    assert_eq!(file.stream_position().unwrap(), 3);
    let mut file = File::open(&path).unwrap();
    assert_eq!(
        super::shared::read_at_most(&file, 6).unwrap(),
        Some(b"abcdef".to_vec())
    );
    assert_eq!(file.stream_position().unwrap(), 6);
}

/// A read buffer that finds no room is the crash of the file and the reservation, and the
/// bounded read's refusal of its own kind.
///
/// The last rows hold the read buffer's arm of `read_json` by its words and its mark. The
/// file is a document with spaces behind it up to twice the thread's limit, so the buffer,
/// which takes the file in chunks of 8,192 bytes and doubles, is refused the room for one
/// more chunk ahead of any parse. The crash names the file and that reservation and carries
/// the mark of a refused reservation (`Crash::found_no_room`); with the limit lifted the same
/// file is read. The control is a name at which no file stands, whose crash carries no mark.
/// A read that builds the buffer's crash with no mark fails.
#[test]
fn a_buffer_that_finds_no_room_is_a_crash_and_a_refusal_of_its_own_kind() {
    use crate::heap::{limited, refusals};

    let scratch = Scratch::new("read-room");
    let path = scratch.0.join("wide.json");
    fs::write(&path, format!("\"{}\"", "a".repeat(1 << 20))).unwrap();
    let read = crate::heap::limited(1 << 18, || read_json(&path));
    let reason = sentence(read);
    let prefix = format!("unreadable {}: ", path.display());
    assert!(reason.starts_with(&prefix), "{reason}");
    assert!(
        reason.ends_with("more bytes do not fit in memory"),
        "{reason}"
    );
    let file = File::open(&path).unwrap();
    let bounded = crate::heap::limited(1 << 18, || bounded_read(file, 1 << 21));
    let Err(Unread::NoRoom(text)) = bounded else {
        panic!("a refusal of the buffer's own kind: {bounded:?}")
    };
    assert!(text.ends_with("more bytes do not fit in memory"), "{text}");

    let padded_file = scratch.0.join("padded.json");
    fs::write(&padded_file, padded(r#"{"id": "wide"}"#)).unwrap();
    let read = || {
        let read = read_json(&padded_file);
        read.map(|read| matches!(read, Value::Object(_)))
            .map_err(|crash| (crash.to_string(), crash.found_no_room()))
    };
    let fault = format!("unreadable {}: {BUFFER_NO_ROOM}", padded_file.display());
    assert_eq!(refusals(|| limited(ROOM, read)), (Err((fault, true)), 1));
    assert_eq!(read(), Ok(true));
    let absent = read_json(&scratch.0.join("absent.json")).expect_err("a crash");
    assert!(!absent.found_no_room(), "{absent}");
}

#[test]
fn a_read_that_fails_is_the_systems_error() {
    let scratch = Scratch::new("read-fails");
    let path = scratch.0.join("three");
    fs::write(&path, "abc").unwrap();
    let file = OpenOptions::new().write(true).open(&path).unwrap();
    let bad = format!("[Errno {}] Bad file descriptor", libc::EBADF);
    assert_eq!(bounded_read(file, 3), Err(Unread::System(bad)));
    let nul = scratch.0.join("a\0b");
    let reason = sentence(read_json(&nul));
    let shown = Text::from_os(nul.as_os_str());
    let named = format!("unreadable {shown}: file name contained an unexpected NUL byte: ");
    assert!(reason.starts_with(&named), "{reason}");
}

#[test]
fn a_failed_close_outranks_every_outcome_but_a_directorys() {
    use super::shared::{Unclosed, closed_over, settled};
    use std::io;
    let os = |code| io::Error::from_raw_os_error(code);
    let directory = settled::<()>(Err(os(libc::EISDIR)), Err(os(libc::EIO)));
    assert!(
        matches!(directory, Err(Unclosed::Directory(error)) if error.raw_os_error() == Some(libc::EISDIR))
    );
    let read = settled::<()>(Err(os(libc::ENXIO)), Err(os(libc::EIO)));
    assert!(
        matches!(read, Err(Unclosed::Failed(error)) if error.raw_os_error() == Some(libc::EIO))
    );
    let read = settled::<()>(Err(os(libc::ENXIO)), Ok(()));
    assert!(
        matches!(read, Err(Unclosed::Failed(error)) if error.raw_os_error() == Some(libc::ENXIO))
    );
    let closing = settled(Ok(7), Err(os(libc::EIO)));
    assert!(
        matches!(closing, Err(Unclosed::Failed(error)) if error.raw_os_error() == Some(libc::EIO))
    );
    assert!(matches!(settled(Ok(7), Ok(())), Ok(7)));
    let eio = format!("[Errno {}] Input/output error", libc::EIO);
    let refused = Err::<(), _>(Unread::Refused("it is no regular file".into()));
    let no_room = Err::<(), _>(Unread::NoRoom(
        "8192 more bytes do not fit in memory".into(),
    ));
    assert_eq!(
        closed_over(no_room.clone(), Err(os(libc::EIO))),
        Err(Unread::System(eio.clone()))
    );
    assert_eq!(closed_over(no_room.clone(), Ok(())), no_room);
    assert_eq!(
        closed_over(refused.clone(), Err(os(libc::EIO))),
        Err(Unread::System(eio.clone()))
    );
    assert_eq!(
        closed_over(Ok(7), Err(os(libc::EIO))),
        Err(Unread::System(eio))
    );
    assert_eq!(closed_over(refused.clone(), Ok(())), refused);
}

#[test]
fn the_longest_number_is_counted_outside_strings() {
    use super::shared::{NUMBER_BYTES, longest_number};
    for (text, bytes) in [
        ("[]", 0),
        ("[1, 22, -3.5e+10]", 8),
        ("\"123456789\"", 0),
        ("{\"12345\": 1.25, \"\\\"99999\": 7}", 4),
        ("0.0000000000", 12),
    ] {
        assert_eq!(longest_number(text), bytes, "{text}");
    }
    assert_eq!(NUMBER_BYTES, 999_999_000);
}

#[test]
fn a_file_with_a_number_over_the_bound_is_a_crash() {
    use super::shared::{Link, NUMBER_BYTES, read_json_within};
    let scratch = Scratch::new("read-number");
    let path = scratch.0.join("number.json");
    fs::write(&path, "[0.12345, \"0.123456789\"]").unwrap();
    let prefix = format!("unreadable {}: ", path.display());
    let within = read_json_within(&path, Link::Followed, READ_LIMIT, 7).unwrap();
    assert_eq!(json::line(&within), "[0.12345, \"0.123456789\"]");
    let over = sentence(read_json_within(&path, Link::Followed, READ_LIMIT, 6));
    assert_eq!(
        over,
        format!("{prefix}it holds a number of more than 6 bytes")
    );
    let long = sentence(read_json_within(&path, Link::Followed, 5, NUMBER_BYTES));
    assert_eq!(long, format!("{prefix}it holds more than 5 bytes"));
}

#[test]
fn pin_lines_lists_a_text_at_its_bound_and_counts_a_longer_one_ahead_of_any_copy() {
    let read = |text: &str, strip: bool| {
        pin_lines(text, strip, |bound| bound)
            .map(|lines| lines.iter().map(ToString::to_string).collect::<Vec<_>>())
    };
    let lines = |words: &[&str]| Ok(words.iter().map(ToString::to_string).collect::<Vec<_>>());
    assert_eq!(read("a\r\nb\n\nc", false), lines(&["a", "b", "", "c"]));
    assert_eq!(read("\n a\nb \n\n", false), lines(&["", " a", "b ", ""]));
    assert_eq!(read("\n a\nb \n\n", true), lines(&["a", "b"]));
    assert_eq!(read("", true), lines(&[]));

    let over_lines = Err("more than 4096 lines".to_owned());
    let at = "- pin\n".repeat(PINS_LINES);
    assert_eq!(read(&at, false).map(|lines| lines.len()), Ok(PINS_LINES));
    assert_eq!(read(&format!("{at}- pin"), false), over_lines);
    // When `strip` is true, `pin_lines` applies `PINS_LINES` after trimming the white space.
    let padded = format!("{}{at}{}", "\n".repeat(100), "\n".repeat(100));
    assert_eq!(read(&padded, true).map(|lines| lines.len()), Ok(PINS_LINES));
    assert_eq!(read(&padded, false), over_lines);

    let over_bytes = Err("more than 1048576 bytes".to_owned());
    assert_eq!(PINS_BYTES, 1 << 20);
    assert_eq!(
        read(&"x".repeat(PINS_BYTES), true),
        lines(&[&"x".repeat(PINS_BYTES)])
    );
    assert_eq!(read(&"x".repeat(PINS_BYTES + 1), true), over_bytes);
    assert_eq!(read(&" ".repeat(PINS_BYTES + 1), true), over_bytes);
    assert_eq!(read(&"\n".repeat(PINS_BYTES + 1), false), over_bytes);

    for flooded in ["\n".repeat(PINS_BYTES), "x".repeat(PINS_BYTES + 1)] {
        let (refused, asked) = crate::heap::asked(|| pin_lines(&flooded, false, drop));
        assert_eq!(refused, Err(()));
        assert!(asked < 64, "{asked} bytes asked for a text past a bound");
    }
}

#[test]
fn pin_lines_counts_the_lines_that_a_split_of_the_text_gives() {
    let breaks = [
        "\n", "\r", "\r\n", "\u{b}", "\u{c}", "\u{1c}", "\u{1d}", "\u{1e}", "\u{85}", "\u{2028}",
        "\u{2029}",
    ];
    let mut texts: Vec<String> = vec![String::new(), "a".to_owned(), "a\n\rb\r\r\nc".to_owned()];
    for first in breaks {
        texts.push(first.to_owned());
        for second in breaks {
            texts.push(format!("{first}{second}"));
            texts.push(format!("a{first}b{second}"));
            texts.push(format!("a{first}{second}b"));
            texts.push(format!("{first}a{second}"));
        }
    }
    for text in &texts {
        let count = Text::from(text.as_str()).splitlines().len();
        for most in [count.saturating_sub(1), count, count + 1] {
            assert_eq!(
                super::shared::lines_past(text, most),
                count > most,
                "{text:?} against {most}"
            );
        }
    }
}

#[test]
fn a_cut_keeps_the_first_code_points_and_counts_the_ones_behind_them() {
    use super::shared::{QUOTED, cut, cut_note};
    let parts = |text: &str, most: usize| {
        cut(&Text::from(text), most).map(|(first, more)| (first.to_string(), more))
    };
    assert_eq!(parts("", 0), None);
    assert_eq!(parts("abc", 3), None);
    assert_eq!(parts("abc", 2), Some(("ab".to_owned(), 1)));
    assert_eq!(parts("abc", 0), Some((String::new(), 3)));
    assert_eq!(
        parts("\u{e9}\u{20ac}\u{1f600}z", 3),
        Some(("\u{e9}\u{20ac}\u{1f600}".to_owned(), 1))
    );
    assert_eq!(
        parts("\u{e9}\u{20ac}\u{1f600}z", 1),
        Some(("\u{e9}".to_owned(), 3))
    );
    let lone = json::parse(r#""a\ud800b""#).expect("a text with a lone surrogate");
    let Value::String(lone) = lone else {
        panic!("the case's text");
    };
    let (first, more) = cut(&lone, 2).expect("the text holds three code points");
    assert_eq!(
        (json::line(&Value::String(first)).as_str(), more),
        (r#""a\ud800""#, 1)
    );
    assert_eq!(QUOTED, 8192);
    assert_eq!(cut_note(7), " (cut behind 8192 characters, 7 more)");
}

fn line_parts(value: &Value, most: usize) -> Option<(String, usize)> {
    let line: Vec<char> = json::line(value).chars().collect();
    (line.len() > most).then(|| (line[..most].iter().collect(), line.len() - most))
}

#[test]
fn a_line_is_cut_where_the_line_json_writes_for_the_value_is() {
    use super::shared::line_cut;
    let long = format!(
        r#"{{"k\"\u00e9": ["{}\n\\\u0001", "{}"]}}"#,
        "\u{e9}\\\"".repeat(700),
        "\u{1f600}".repeat(1500)
    );
    let texts = [
        "null",
        "true",
        "-12",
        "1.5",
        "1e300",
        r#""""#,
        r#""a\ud800b""#,
        "[]",
        "{}",
        "[[], {}, [[]]]",
        r#"[1, "two", null, {"three": [3.25, false]}, ""]"#,
        r#"{"a": {"b": {"c": ["d", {"e": "f"}]}}, "g": "h"}"#,
        long.as_str(),
    ];
    let mut values: Vec<Value> = texts
        .iter()
        .map(|text| json::parse(text).expect("the case's JSON"))
        .collect();
    values.extend(recorded_rows("same_json").into_iter().cloned());
    assert!(
        values.len() > texts.len(),
        "the recorded rows join the cases"
    );
    for value in &values {
        let length = json::line(value).chars().count();
        for most in [0, 1, 2, 7, 256, 1023, 1024, 1025, 8192, length, length + 1] {
            let most = most.min(length + 1);
            for most in [most.saturating_sub(1), most] {
                let cut = line_cut(value, most).map(|(first, more)| (first.to_string(), more));
                assert_eq!(cut, line_parts(value, most), "{most} of {length}");
            }
        }
    }
}

/// During `line_cut`, the allocator rejects each request above 64 KiB on the calling thread.
#[test]
fn a_line_is_cut_under_a_limit_below_the_line_s_length() {
    use super::shared::line_cut;
    let value = Value::Array(vec![Value::String(Text::from("\u{e9}".repeat(2 << 20)))]);
    let wanted = Some((
        format!("[\"{}", "\\u00e9".repeat(42)),
        6 * (2 << 20) + 4 - 254,
    ));
    let cut = crate::heap::limited(1 << 16, || line_cut(&value, 254));
    assert_eq!(cut.map(|(first, more)| (first.to_string(), more)), wanted);
}
