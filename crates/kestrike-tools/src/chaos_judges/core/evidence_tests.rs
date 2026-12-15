#![cfg(target_os = "linux")]

use std::fs::{self, OpenOptions};
use std::io;
use std::os::unix::fs::symlink;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use super::super::evidence_support::{Run, object, told, value};
use super::super::{INCOMPLETE, INVALID};
use super::Evidence;
use crate::json::{Text, Value};
use crate::paths::pure_os;
use crate::paths::tests::in_directory;
use crate::python::hexdigest;

const NO_RECORD: &str = "the run wrote no run.json, so it stopped before campaign started";

fn refused(run: &Run) -> (super::super::Code, String) {
    told(&run.open().expect_err("the opening is refused"))
}

/// Under Python 3.9.25, `chaos/judges/core/validity.py` whose `run.json` became a directory
/// between the listing of the evidence directory and the record's read printed
/// `run.json is unreadable: IsADirectoryError: [Errno 21] Is a directory: 4` behind the row
/// without `--receipt`, and the same line with descriptor 5 with a receipt's directory open,
/// one and two directories below `chaos/receipts`.
#[test]
fn a_record_that_turns_into_a_directory_behind_the_listing_names_the_script_s_descriptor() {
    for (descriptor, opens) in [(4, None), (4, Some(4)), (5, Some(5))] {
        let run = Run::new("r-one");
        run.write("run.json", b"{}");
        let directory = run.directory();
        let mut evidence = match opens {
            None => Evidence::open(&directory).expect("the directory opens"),
            Some(number) => Evidence::listed_as(&directory, number).expect("the listing"),
        };
        fs::remove_file(directory.join("run.json")).expect("the record leaves");
        fs::create_dir(directory.join("run.json")).expect("a directory takes its name");
        let read = evidence.load_record();
        let line = format!(
            "run.json is unreadable: IsADirectoryError: [Errno 21] Is a directory: {descriptor}"
        );
        let told = told(&read.expect_err("a directory is no record"));
        assert_eq!(told, (INVALID, line), "{opens:?}");
    }
    let run = Run::new("r-one");
    run.write("run.json", br#"{"k": 1}"#);
    let under = Evidence::open_under(&run.directory(), 5).expect("the directory opens");
    assert_eq!(*under.full_run().unwrap(), object(r#"{"k": 1}"#));
    assert_eq!(under.file_descriptor, 5);
}

#[test]
fn a_missing_directory_and_a_directory_without_a_record_are_incomplete() {
    let run = Run::new("r-one");
    let absent = Evidence::open(&run.beside("absent")).expect_err("absent");
    assert_eq!(told(&absent), (INCOMPLETE, NO_RECORD.to_owned()));
    run.write("other.json", b"{}");
    assert_eq!(refused(&run), (INCOMPLETE, NO_RECORD.to_owned()));
}

#[test]
fn a_link_at_the_directory_s_name_is_invalid_even_behind_a_trailing_slash() {
    let run = Run::new("r-one");
    run.write("run.json", b"{}");
    let link = run.beside("link");
    symlink(run.directory(), &link).expect("a link");
    for spelled in [link.clone(), link.join(""), link.join(".")] {
        let (code, detail) = told(&Evidence::open(&spelled).expect_err("a link is refused"));
        assert_eq!(code, INVALID, "{}", spelled.display());
        let rule = "the evidence directory is no directory of its own, or is a link: ";
        assert!(detail.starts_with(rule), "{detail}");
    }
}

#[test]
fn the_run_s_name_is_the_last_name_of_the_normalized_path() {
    let run = Run::new("r-one");
    run.write("run.json", br#"{"k": 1}"#);
    let spelled = run.directory().join("..").join("r-one").join("");
    let evidence = Evidence::open(&spelled).expect("the directory opens");
    assert_eq!(*evidence.name(), "r-one");
    assert_eq!(*evidence.full_run().unwrap(), object(r#"{"k": 1}"#));
    assert!(evidence.problem().is_none());
    let far = run.beside("far");
    fs::create_dir_all(far.join("deep")).expect("two directories");
    fs::write(far.join("run.json"), br#"{"from": "far"}"#).expect("a record");
    symlink(far.join("deep"), run.directory().join("hop")).expect("a link");
    let through = Evidence::open(&run.directory().join("hop").join("..")).expect("it opens");
    assert_eq!(*through.name(), "r-one");
    assert_eq!(*through.full_run().unwrap(), object(r#"{"from": "far"}"#));
}

#[test]
fn indexed_fields_and_the_complete_record_share_the_first_reads_bytes_and_digest() {
    let run = Run::new("r-one");
    let first = br#"{"extra":{"extension":1},"mode":"live"}"#;
    run.write("run.json", first);
    let mut evidence = run.open().unwrap();
    fs::remove_file(run.directory().join("run.json")).unwrap();
    run.write("run.json", b"{}");
    let key = Text::from("extra");
    let value = evidence.run_member(&key).unwrap().unwrap();
    assert!(std::ptr::eq(
        value,
        evidence.run_member(&key).unwrap().unwrap()
    ));
    assert_eq!(evidence.full_run().unwrap().get_text(&key), Some(value));
    let view = object(r#"{"mode":"control","other":1}"#);
    evidence.judged_as(view.clone(), None, |e| {
        assert_eq!(*e.full_run().unwrap(), view);
        assert_eq!(e.run_member(&key).unwrap(), None);
        assert_eq!(e.run_member(&"other".into()).unwrap(), view.get("other"));
    });
    assert!(evidence.live());
    assert_eq!(
        *evidence.full_run().unwrap(),
        object(std::str::from_utf8(first).unwrap())
    );
    let expected = Value::String(crate::python::hexdigest(first).into());
    assert_eq!(evidence.digests().unwrap().get("run.json"), Some(&expected));
}

#[test]
fn an_absolute_path_opens_under_a_working_directory_that_left() {
    let run = Run::new("r-one");
    run.write("run.json", br#"{"k": 1}"#);
    let inside = in_directory(&run.directory(), || {
        Evidence::open(Path::new(".")).map(|evidence| evidence.name().to_string())
    });
    assert_eq!(inside, Ok("r-one".to_owned()));
    let gone = run.beside("gone");
    fs::create_dir(&gone).expect("a directory");
    let (absolute, relative) = in_directory(&gone, || {
        fs::remove_dir(&gone).expect("the working directory leaves");
        let absolute = Evidence::open(&run.directory())
            .and_then(|evidence| evidence.full_run().map(|run| run.into_owned()));
        (absolute, Evidence::open(Path::new("r-one")).map(drop))
    });
    assert_eq!(absolute, Ok(object(r#"{"k": 1}"#)));
    let fault = "judge fault: FileNotFoundError: [Errno 2] No such file or directory";
    assert_eq!(
        told(&relative.expect_err("no working directory")),
        (INVALID, fault.to_owned())
    );
}

#[test]
fn the_run_s_name_reads_the_working_directory_for_a_relative_path_alone() {
    let gone = || Err(io::Error::from_raw_os_error(libc::ENOENT));
    let here = || Ok(PathBuf::from("/roots/r-one"));
    let named = |path: &str, here: fn() -> io::Result<PathBuf>| {
        let name = super::run_name(&pure_os(path.as_bytes()), here);
        name.map(|name| name.to_string()).map_err(|v| told(&v))
    };
    for absolute in [
        "/roots/r-two",
        "/roots/r-two/",
        "/roots/r-two/sub/..",
        "//r-two",
    ] {
        assert_eq!(named(absolute, gone), Ok("r-two".to_owned()), "{absolute}");
    }
    for relative in ["", ".", "sub/..", "../r-one/", "./sub/../."] {
        assert_eq!(named(relative, here), Ok("r-one".to_owned()), "{relative}");
        let fault = "judge fault: FileNotFoundError: [Errno 2] No such file or directory";
        let refused = named(relative, gone).expect_err("no working directory");
        assert_eq!(refused, (INVALID, fault.to_owned()), "{relative}");
    }
    assert_eq!(named("deeper/r-three", here), Ok("r-three".to_owned()));
}

#[test]
fn the_first_entry_that_is_no_regular_file_is_kept_as_the_problem() {
    let run = Run::new("r-one");
    run.write("run.json", b"{}");
    run.write("z.json", b"{}");
    fs::create_dir(run.directory().join("sub")).expect("a directory");
    symlink("run.json", run.directory().join("lnk")).expect("a link");
    symlink("nowhere", run.directory().join("dangling")).expect("a link");
    let evidence = run
        .open()
        .expect("the opening keeps the problem for the check");
    let problem = told(evidence.problem().expect("a problem"));
    let sentence = "the evidence directory holds 'dangling', which is no regular file";
    assert_eq!(problem, (INVALID, sentence.to_owned()));
    assert_eq!(
        evidence.check(&object("{}")).err().map(|v| told(&v)),
        Some(problem)
    );
    let digests = evidence.read_digests();
    let names: Vec<String> = digests.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(names, ["dangling", "lnk", "run.json"]);
    assert_eq!(digests.get("lnk"), Some(&Value::Null));
}

#[test]
fn a_record_that_is_a_link_a_list_or_a_cut_document_is_invalid() {
    let linked = Run::new("r-one");
    linked.write("real.json", b"{}");
    symlink("real.json", linked.directory().join("run.json")).expect("a link");
    let sentence = "the evidence directory's run.json is no regular file";
    assert_eq!(refused(&linked), (INVALID, sentence.to_owned()));

    let list = Run::new("r-one");
    list.write("run.json", b"[]");
    assert_eq!(
        refused(&list),
        (INVALID, "run.json is not a JSON object".to_owned())
    );

    let cut = Run::new("r-one");
    cut.write("run.json", br#"{"a": "#);
    let (code, detail) = refused(&cut);
    assert_eq!(code, INVALID);
    assert!(
        detail.starts_with("run.json is unreadable: JSONDecodeError: "),
        "{detail}"
    );

    let twice = Run::new("r-one");
    twice.write("run.json", br#"{"a": 1, "a": 2}"#);
    let sentence = "run.json is unreadable: ValueError: the member 'a' stands twice in one object";
    assert_eq!(refused(&twice), (INVALID, sentence.to_owned()));
}

#[test]
fn an_unreadable_sentence_holds_the_first_120_code_points_of_the_error() {
    let run = Run::new("r-one");
    let name = "\u{e9}\\n".repeat(40);
    run.write(
        "run.json",
        format!(r#"{{"{name}": 1, "{name}": 2}}"#).as_bytes(),
    );
    let (_, detail) = refused(&run);
    let head = "run.json is unreadable: ValueError: the member '";
    assert_eq!(detail, format!("{head}{}", "\u{e9}\\n".repeat(36)));

    let other = Run::new("r-one");
    let mut evidence = other.opened(&object("{}"));
    let name = format!("{}.jsonl", "\u{e9}".repeat(130));
    let absent = evidence.lines(&name).expect_err("absent");
    let head = format!("{name} is unreadable: FileNotFoundError: ");
    let sentence = format!("{head}{}", "\u{e9}".repeat(120));
    assert_eq!(told(&absent), (INVALID, sentence));
}

#[test]
fn a_name_outside_the_listing_reads_as_absent_and_a_replaced_file_is_refused() {
    let run = Run::new("r-one");
    let mut evidence = run.opened(&object(r#"{"k": 1}"#));
    run.write("late.json", b"{}");
    let reason = Text::from("the reason");
    let late = evidence
        .json("late.json", INCOMPLETE, &reason)
        .expect_err("absent");
    assert_eq!(told(&late), (INCOMPLETE, "the reason".to_owned()));
    let lines = evidence.lines("late.jsonl").expect_err("absent");
    let sentence = "late.jsonl is unreadable: FileNotFoundError: late.jsonl";
    assert_eq!(told(&lines), (INVALID, sentence.to_owned()));

    fs::remove_file(run.directory().join("run.json")).expect("the record leaves");
    symlink("late.json", run.directory().join("run.json")).expect("a link");
    let digests = evidence
        .digests()
        .expect("the read record keeps its digest");
    assert_eq!(digests.len(), 1);
    let first = hexdigest(br#"{"k": 1}"#);
    assert_eq!(
        digests.get("run.json"),
        Some(&Value::String(Text::from(first)))
    );
}

#[test]
fn a_file_past_the_evidence_bound_is_refused_by_its_bound() {
    let run = Run::new("r-one");
    run.write("run.json", b"{}");
    let record = OpenOptions::new()
        .write(true)
        .open(run.directory().join("run.json"))
        .expect("the record opens");
    crate::hit_gate::test_support::sparse(&record, super::EVIDENCE_BYTES + 1);
    let sentence = "run.json is unreadable: OSError: run.json holds more than 268435456 bytes";
    assert_eq!(refused(&run), (INVALID, sentence.to_owned()));
}

#[test]
fn a_second_ask_after_a_failed_parse_reads_again_and_keeps_the_first_digest() {
    let run = Run::new("r-one");
    run.write("status.json", b"[1, 2]\n");
    let mut evidence = run.opened(&object("{}"));
    let reason = Text::new();
    let first = evidence
        .json("status.json", INVALID, &reason)
        .expect_err("a list");
    assert_eq!(
        told(&first),
        (INVALID, "status.json is not a JSON object".to_owned())
    );
    fs::write(run.directory().join("status.json"), b"{}").expect("the file changes");
    let second = evidence
        .json("status.json", INVALID, &reason)
        .expect("an object now");
    assert!(second.is_empty());
    let digests = evidence.read_digests();
    let first = "1fb3ffcf3df89e31f56932d4a64a23eede8a2f6707898bf14d1fc42a78286868";
    let kept = Value::String(Text::from(first));
    assert_eq!(digests.get("status.json"), Some(&kept));
}

#[test]
fn a_parsed_object_and_parsed_lines_are_kept_for_the_next_ask() {
    let run = Run::new("r-one");
    run.write("a.json", br#"{"k": 1}"#);
    run.write("b.jsonl", b"1\n");
    let mut evidence = run.opened(&object("{}"));
    let reason = Text::new();
    let mut asked = || {
        let object = evidence.json("a.json", INVALID, &reason).expect("reads");
        (object, evidence.lines("b.jsonl").expect("reads"))
    };
    let first = asked();
    fs::write(run.directory().join("a.json"), br#"{"k": 2}"#).expect("the file changes");
    fs::write(run.directory().join("b.jsonl"), b"2\n").expect("the file changes");
    assert_eq!(asked(), first);
    assert_eq!(
        (&*first.0, &**first.1),
        (&object(r#"{"k": 1}"#), &[value("1")][..])
    );
    let digests = evidence.read_digests();
    for (name, bytes) in [("a.json", &br#"{"k": 1}"#[..]), ("b.jsonl", b"1\n")] {
        let kept = Value::String(Text::from(hexdigest(bytes)));
        assert_eq!(digests.get(name), Some(&kept), "{name}");
    }
}

#[test]
fn each_read_goes_through_the_directory_that_the_opening_holds() {
    let run = Run::new("r-one");
    let fill = |from: &str| {
        run.write("a.json", format!(r#"{{"from": "{from}"}}"#).as_bytes());
        run.write("b.jsonl", format!("\"{from}\"\n").as_bytes());
        run.write("c.json", from.as_bytes());
    };
    fill("held");
    let mut evidence = run.opened(&object("{}"));
    fs::rename(run.directory(), run.beside("aside")).expect("the directory moves");
    fs::create_dir(run.directory()).expect("a directory at the first path");
    run.write("run.json", b"{}");
    fill("new");
    let read = evidence.json("a.json", INVALID, &Text::new());
    assert_eq!(*read.expect("reads"), object(r#"{"from": "held"}"#));
    assert_eq!(
        *evidence.lines("b.jsonl").expect("reads"),
        [value(r#""held""#)]
    );
    let digests = evidence.digests().expect("reads");
    let held = Value::String(Text::from(hexdigest(b"held")));
    assert_eq!(digests.get("c.json"), Some(&held));
}

#[test]
fn a_listed_file_that_left_is_absent_or_unreadable_and_a_refused_name_has_no_digest() {
    let run = Run::new("r-one");
    let names = ["a.json", "b.jsonl", "c.json"];
    for name in names {
        run.write(name, b"{}\n");
    }
    let mut evidence = run.opened(&object("{}"));
    for name in names {
        fs::remove_file(run.directory().join(name)).expect("the file leaves");
    }
    symlink("run.json", run.directory().join("c.json")).expect("a link");
    let reason = Text::from("the reason");
    let gone = evidence
        .json("a.json", INCOMPLETE, &reason)
        .expect_err("gone");
    assert_eq!(told(&gone), (INCOMPLETE, "the reason".to_owned()));
    let unreadable = [
        (
            evidence.lines("b.jsonl").map(drop),
            "b.jsonl is unreadable: FileNotFoundError: ",
        ),
        (
            evidence.json("c.json", INCOMPLETE, &reason).map(drop),
            "c.json is unreadable: OSError: ",
        ),
    ];
    for (read, head) in unreadable {
        let (code, detail) = told(&read.expect_err("refused"));
        assert_eq!(code, INVALID, "{head}");
        assert!(detail.starts_with(head), "{detail}");
    }
    fs::remove_file(run.directory().join("c.json")).expect("the link leaves");
    for name in names {
        run.write(name, b"{}\n");
    }
    let digests = evidence
        .digests()
        .expect("each refused name is passed over");
    let read: Vec<String> = digests.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(read, ["run.json"]);
}

#[test]
fn an_entry_that_left_before_its_kind_was_read_has_no_kind_and_another_failure_passes_on() {
    use super::super::read::{Kind, kind};
    let gone = kind(Err(io::Error::from(io::ErrorKind::NotFound)));
    assert!(matches!(gone, Ok(None)), "{gone:?}");
    let denied = kind(Err(io::Error::from(io::ErrorKind::PermissionDenied)));
    let passed = denied.map_err(|error| error.kind()).err();
    assert_eq!(passed, Some(io::ErrorKind::PermissionDenied));
    for (mode, named) in [
        (libc::S_IFDIR | 0o755, Kind::Other),
        (libc::S_IFREG | 0o644, Kind::Regular),
        (libc::S_IFLNK | 0o777, Kind::Link),
        (libc::S_IFIFO | 0o600, Kind::Other),
    ] {
        assert_eq!(kind(Ok(mode)).ok(), Some(Some(named)), "{mode:o}");
    }
}

/// The script's `_json` gives its missing-file verdict for a `FileNotFoundError` of the open and
/// of a call behind the open alike.
#[test]
fn a_file_not_found_behind_the_open_reads_as_absent_too() {
    use super::super::ReadError;
    let error = |kind: io::ErrorKind| io::Error::from(kind);
    assert!(super::absent(&ReadError::System(error(
        io::ErrorKind::NotFound
    ))));
    assert!(super::absent(&ReadError::Opened(error(
        io::ErrorKind::NotFound
    ))));
    assert!(!super::absent(&ReadError::Opened(error(
        io::ErrorKind::PermissionDenied
    ))));
    assert!(!super::absent(&ReadError::Memory));
}

#[test]
fn lines_are_framed_by_line_feeds_and_blank_frames_are_left_out() {
    let run = Run::new("r-one");
    run.write(
        "a.jsonl",
        b"{\"a\": 1}\r\n \t\x0b\x0c\r\n\n[2]\n\"\xe2\x80\xa8\"\n",
    );
    run.write("empty.jsonl", b"");
    run.write("cut.jsonl", b"1\n2");
    run.write("bad.jsonl", b"1\n{\n");
    run.write("feed.jsonl", b"1\x0c2\n");
    let mut evidence = run.opened(&object("{}"));
    let read = evidence.lines("a.jsonl").expect("three records");
    let separator = Value::String(Text::from("\u{2028}"));
    assert_eq!(
        *read,
        [
            Value::Object(object(r#"{"a": 1}"#)),
            super::super::evidence_support::value("[2]"),
            separator
        ]
    );
    assert!(evidence.lines("empty.jsonl").expect("no record").is_empty());
    let cut = evidence.lines("cut.jsonl").expect_err("a cut file");
    let sentence = "cut.jsonl is unreadable: ValueError: its last record has no line feed";
    assert_eq!(told(&cut), (INVALID, sentence.to_owned()));
    for name in ["bad.jsonl", "feed.jsonl"] {
        let (code, detail) = told(&evidence.lines(name).expect_err("no JSON"));
        assert_eq!(code, INVALID);
        let head = format!("{name} is unreadable: JSONDecodeError: ");
        assert!(detail.starts_with(&head), "{detail}");
    }
}

#[test]
fn a_refused_reservation_while_a_file_is_parsed_is_the_judge_fault_of_a_memory_error() {
    let run = Run::new("r-one");
    let wide = format!(r#"{{"a": [{}]}}"#, vec!["0"; 1 << 13].join(","));
    run.write("wide.json", wide.as_bytes());
    run.write("many.jsonl", "0\n".repeat(1 << 13).as_bytes());
    let mut evidence = run.opened(&object("{}"));
    let reason = Text::from("absent");
    let (document, lines) = crate::heap::limited(1 << 16, || {
        let document = evidence.json("wide.json", INVALID, &reason).map(drop);
        (document, evidence.lines("many.jsonl").map(drop))
    });
    let fault = (INVALID, "judge fault: MemoryError: ".to_owned());
    assert_eq!(
        document.map_err(|verdict| told(&verdict)),
        Err(fault.clone())
    );
    assert_eq!(lines.map_err(|verdict| told(&verdict)), Err(fault));
    assert_eq!(evidence.lines("many.jsonl").expect("reads").len(), 1 << 13);
}

#[test]
fn the_digest_pass_ends_at_the_first_failed_read_and_leaves_a_refused_name_out() {
    let run = Run::new("r-one");
    for name in ["a.json", "b.json", "c.json"] {
        run.write(name, name.as_bytes());
    }
    let mut evidence = run.opened(&object("{}"));
    fs::remove_file(run.directory().join("b.json")).expect("the file leaves");
    symlink("a.json", run.directory().join("b.json")).expect("a link");
    let refused = evidence
        .digests()
        .expect_err("a link stands at a listed name");
    let sentence = refused.sentence().to_string();
    assert!(sentence.ends_with(": 'b.json'"), "{sentence}");
    let names = |evidence: &Evidence| -> Vec<String> {
        let digests = evidence.read_digests();
        digests.iter().map(|(name, _)| name.to_string()).collect()
    };
    assert_eq!(names(&evidence), ["a.json", "run.json"]);
    let digests = evidence.digests().expect("the refused name is passed over");
    assert_eq!(names(&evidence), ["a.json", "c.json", "run.json"]);
    let third = Value::String(Text::from(hexdigest(b"c.json")));
    assert_eq!(digests.get("c.json"), Some(&third));
}

/// The script's `_read` marks a name refused for an `OSError` alone, so its digest pass reads a
/// file again whose first read raised `MemoryError`.
#[test]
fn a_read_whose_reservation_is_refused_is_read_again_by_the_digest_pass() {
    use super::super::ReadError;
    let run = Run::new("r-one");
    run.write("wide.json", b"{}");
    let mut evidence = run.opened(&object("{}"));
    let reason = Text::from("absent");
    let (first, passed) = crate::heap::limited(1 << 16, || {
        let first = evidence.json("wide.json", INVALID, &reason).map(drop);
        (first, evidence.digests().map(drop))
    });
    let fault = (INVALID, "judge fault: MemoryError: ".to_owned());
    assert_eq!(first.map_err(|verdict| told(&verdict)), Err(fault));
    assert!(matches!(passed, Err(ReadError::Memory)), "{passed:?}");
    let digests = evidence.digests().expect("the name was not refused");
    let read = Value::String(Text::from(hexdigest(b"{}")));
    assert_eq!(digests.get("wide.json"), Some(&read));
}

#[test]
fn judged_as_puts_the_read_record_back_and_drops_the_given_status() {
    let run = Run::new("r-one");
    let record = run.record();
    run.write("sweep-status.json", b"[]");
    let mut evidence = run.opened(&record);
    let given = object(r#"{"given": true}"#);
    let inside = evidence.judged_as(
        object(r#"{"mode": "control"}"#),
        Some(given.clone()),
        |held| (held.live(), held.status()),
    );
    assert_eq!(inside, (false, Ok(given)));
    assert_eq!(*evidence.full_run().unwrap(), record);
    let read = evidence.status().expect_err("the copy on file is a list");
    assert_eq!(
        told(&read),
        (INVALID, "sweep-status.json is not a JSON object".to_owned())
    );
}

#[test]
fn judged_as_restores_the_view_of_its_caller_behind_a_nested_call_and_an_unwind() {
    let run = Run::new("r-one");
    let record = run.record();
    run.write("sweep-status.json", b"[]");
    let mut evidence = run.opened(&record);
    let (outer, inner) = (
        object(r#"{"view": "outer"}"#),
        object(r#"{"view": "inner"}"#),
    );
    let control = object(r#"{"mode": "control"}"#);
    let seen = evidence.judged_as(control.clone(), Some(outer.clone()), |held| {
        let kept = held.judged_as(record.clone(), None, |held| (held.live(), held.status()));
        let between = (held.live(), held.status());
        let given = held.judged_as(record.clone(), Some(inner.clone()), |held| {
            (held.live(), held.status())
        });
        [kept, between, given, (held.live(), held.status())]
    });
    let (outer, inner) = (Ok(outer), Ok(inner));
    let expected = [
        (true, outer.clone()),
        (false, outer.clone()),
        (true, inner.clone()),
        (false, outer.clone()),
    ];
    assert_eq!(seen, expected);
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        evidence.judged_as(control, Some(object("{}")), |_| panic!("the body unwinds"))
    }));
    assert!(unwound.is_err());
    assert_eq!(*evidence.full_run().unwrap(), record);
    let read = evidence.status().expect_err("the copy on file is a list");
    assert_eq!(
        told(&read),
        (INVALID, "sweep-status.json is not a JSON object".to_owned())
    );
}

/// Under Python 3.9.25, each frozen judge read a member planted in the top object of
/// `sweep-status.json`, of `findings.json`, of a line of `history.jsonl` and of a line of
/// `suspects.jsonl` through the array depth listed for that judge and file (including the top
/// object), and gave
/// `<file> is unreadable: ValueError: the document nests deeper than the parser reads` one array
/// deeper. Each judge accepted one fewer nesting level for objects than for arrays.
#[test]
fn each_family_reads_each_file_as_deep_as_its_script_reads_it() {
    use crate::chaos_judges::core::{Family, Invariant, Validity};
    use crate::chaos_judges::{ordering, reach};
    let families: [(&str, Box<dyn Family>, [usize; 4]); 6] = [
        ("core/validity.py", Box::new(Validity), [987, 987, 986, 986]),
        (
            "core/invariant.py",
            Box::new(Invariant),
            [988, 988, 987, 987],
        ),
        (
            "ordering/validity.py",
            Box::new(ordering::Validity),
            [987, 987, 986, 986],
        ),
        (
            "ordering/figure.py",
            Box::new(ordering::Figure::default()),
            [990, 989, 987, 988],
        ),
        (
            "reach/validity.py",
            Box::new(reach::Validity),
            [989, 987, 986, 988],
        ),
        (
            "reach/reach.py",
            Box::new(reach::Reach),
            [989, 987, 986, 988],
        ),
    ];
    let files = [
        "sweep-status.json",
        "findings.json",
        "history.jsonl",
        "suspects.jsonl",
    ];
    let arrays = |levels: usize| format!("{}{}", "[".repeat(levels), "]".repeat(levels));
    let objects = |levels: usize| {
        let open = r#"{"a":"#.repeat(levels - 1);
        format!("{open}{{}}{}", "}".repeat(levels - 1))
    };
    let reason = Text::from("absent");
    for (script, family, deepest) in families {
        for (file, deepest) in files.into_iter().zip(deepest) {
            let plants = [
                (arrays(deepest - 1), true),
                (arrays(deepest), false),
                (objects(deepest - 2), true),
                (objects(deepest - 1), false),
            ];
            for (member, reads) in plants {
                let run = Run::new("r-one");
                run.write(file, format!("{{\"zz\":{member}}}\n").as_bytes());
                let mut evidence = run.opened(&object("{}"));
                evidence.frames = family.frames();
                let read = if file.ends_with(".json") {
                    evidence.json(file, INVALID, &reason).map(drop)
                } else {
                    evidence.lines(file).map(drop)
                };
                let deep = format!(
                    "{file} is unreadable: ValueError: the document nests deeper than the parser \
                     reads"
                );
                let expected = if reads { Ok(()) } else { Err((INVALID, deep)) };
                let at = member.len();
                assert_eq!(
                    read.map_err(|verdict| told(&verdict)),
                    expected,
                    "{script} {file} {at}"
                );
            }
        }
    }
}
