use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::process::Command;

use super::super::evidence_support::{Run, object, told};
use super::super::{INCOMPLETE, INVALID};
use super::Evidence;
use crate::json::{Text, Value};
use crate::paths::pure_os;
use crate::python::hexdigest;

const NO_RECORD: &str = "the run wrote no run.json, so it stopped before campaign started";

fn refused(run: &Run) -> (super::super::Code, String) {
    told(&run.open().expect_err("the opening is refused"))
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
    assert_eq!(*evidence.run(), object(r#"{"k": 1}"#));
    assert!(evidence.problem().is_none());
    fs::create_dir(run.directory().join("sub")).expect("a directory");
    let folded = Evidence::open(&run.directory().join("sub").join("..")).expect("it opens");
    assert_eq!(*folded.name(), "r-one");
    assert!(folded.problem().is_some());
}

#[test]
fn the_run_s_name_reads_the_working_directory_for_a_relative_path_alone() {
    let gone = || Err(io::Error::from(io::ErrorKind::NotFound));
    let here = || Ok(PathBuf::from("/roots/r-one"));
    let named = |path: &str, here: fn() -> io::Result<PathBuf>| {
        let name = super::run_name(&pure_os(path.as_bytes()), here);
        name.map(|name| name.to_string()).map_err(|v| told(&v))
    };
    for absolute in ["/roots/r-two", "/roots/r-two/", "/roots/r-two/sub/..", "//r-two"] {
        assert_eq!(named(absolute, gone), Ok("r-two".to_owned()), "{absolute}");
    }
    for relative in ["", ".", "sub/..", "../r-one/", "./sub/../."] {
        assert_eq!(named(relative, here), Ok("r-one".to_owned()), "{relative}");
        let (code, detail) = named(relative, gone).expect_err("no working directory");
        assert_eq!(code, INVALID, "{relative}");
        let head = "judge fault: the working directory does not resolve: ";
        assert!(detail.starts_with(head), "{detail}");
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
    let name = "n".repeat(200);
    run.write(
        "run.json",
        format!(r#"{{"{name}": 1, "{name}": 2}}"#).as_bytes(),
    );
    let (_, detail) = refused(&run);
    let head = "run.json is unreadable: ValueError: ";
    let words = format!("the member '{}' stands twice in one object", "n".repeat(80));
    assert_eq!(detail, format!("{head}{}", &words[..120]));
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
    let mut evidence = run.opened(&object("{}"));
    let made = Command::new("/usr/bin/truncate")
        .arg("-s")
        .arg((super::EVIDENCE_BYTES + 1).to_string())
        .arg(run.directory().join("run.json"))
        .status()
        .expect("truncate starts");
    assert!(made.success());
    evidence.objects.clear();
    let large = evidence
        .json("run.json", INCOMPLETE, &Text::new())
        .expect_err("large");
    let sentence = "run.json is unreadable: OSError: run.json holds more than 268435456 bytes";
    assert_eq!(told(&large), (INVALID, sentence.to_owned()));
}

#[test]
fn a_second_ask_after_a_failed_parse_reads_again_and_keeps_the_first_digest() {
    let run = Run::new("r-one");
    run.write("status.json", b"[1]");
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
    let kept = Value::String(Text::from(hexdigest(b"[1]")));
    assert_eq!(digests.get("status.json"), Some(&kept));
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
fn the_digest_pass_ends_at_the_first_failed_read_and_leaves_a_refused_name_out() {
    let run = Run::new("r-one");
    for name in ["a.json", "b.json", "c.json"] {
        run.write(name, name.as_bytes());
    }
    let mut evidence = run.opened(&object("{}"));
    fs::remove_file(run.directory().join("b.json")).expect("the file leaves");
    symlink("a.json", run.directory().join("b.json")).expect("a link");
    assert!(evidence.digests().is_err());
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
    assert_eq!(*evidence.run(), record);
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
    let (outer, inner) = (object(r#"{"view": "outer"}"#), object(r#"{"view": "inner"}"#));
    let control = object(r#"{"mode": "control"}"#);
    let seen = evidence.judged_as(control.clone(), Some(outer.clone()), |held| {
        let kept = held.judged_as(record.clone(), None, |held| (held.live(), held.status()));
        let between = (held.live(), held.status());
        let given = held.judged_as(record.clone(), Some(inner.clone()), |held| held.status());
        [kept, between, (true, given), (held.live(), held.status())]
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
    assert_eq!(*evidence.run(), record);
    let read = evidence.status().expect_err("the copy on file is a list");
    assert_eq!(
        told(&read),
        (INVALID, "sweep-status.json is not a JSON object".to_owned())
    );
}
