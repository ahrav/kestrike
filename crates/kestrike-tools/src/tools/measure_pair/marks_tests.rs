//! The command on what a driver's file states of its build and of its admissions beside the
//! stamps: the header's `patches`, with one row of a table for each refusal and each mark and
//! for the pairs that give no mark; the printing of a driver's header members last in every
//! line; a row of another count of members than the form's; and a row's `engine_us`, which
//! the command reads for nothing.

use super::super::super::fixtures::{
    Desk, PATCH_SET, driver, gate, held, number, patches, recorded, rows, text, with,
};
use super::super::super::rows::ROWS;
use crate::json::Value;

/// The text of a pair of a header's `patches` whose two members are the JSON texts `install`
/// and `commit`.
fn pair(install: &str, commit: &str) -> String {
    format!("{{\"install\":{install},\"commit\":{commit}}}")
}

/// The text of `patches` with the JSON texts `client` and `owner` as its two members.
fn stated(client: &str, owner: &str) -> String {
    format!("{{\"client\":{client},\"owner\":{owner}}}")
}

/// The driver's fixture with `member` in the place of its header's `"patches":P,`, where the
/// fixture states one digest four times.
fn headed(member: &str) -> Vec<String> {
    let mut lines = driver();
    let fixture = format!("\"patches\":{},", patches());
    assert_eq!(lines[0].matches(&fixture).count(), 1, "{}", lines[0]);
    lines[0] = lines[0].replace(&fixture, member);
    lines
}

/// The lines of `out` with `tail` in the place of each line's closing brace.
fn tailed(out: &str, tail: &str) -> String {
    let lines = out.lines().map(|line| {
        let body = line.strip_suffix('}').expect("a line closes its object");
        format!("{body}{tail}\n")
    });
    lines.collect()
}

/// No line is printed from a driver's file whose header does not vouch for one build of the
/// client and of the owner: a header with no member `patches`, a pair that holds `null` for
/// the install's digest, a pair whose two digests differ, and an owner's pair that differs
/// from the client's are each refused by the file's path with the digests the header states,
/// at exit 1 with standard output empty and no record created; so is a `patches` outside the
/// member's form, one that holds a member beside its two and a pair that lacks its commit's
/// digest among them, and a header whose `members` name one of the command's marks.
///
/// Each line of a file that states no digests carries its mark as a member of the line's
/// `members`, at the number 1, behind the members the header names: `no_install` where the
/// header's `patches` is `null`, `owner_unstated` where its owner's pair is `null`, and
/// `no_digests` from the hit gate's file. The marks move nothing else: each such line is the
/// fixture's line with the mark ahead of its closing brace, and the record names the header's
/// members as the header states them. A file whose two pairs each hold one digest twice, the
/// same in both, prints the fixture's lines, whatever that digest is.
#[test]
fn a_header_s_patches_refuse_the_file_or_mark_each_line_and_equal_pairs_do_neither() {
    let desk = Desk::new();
    let (a, b) = (
        format!("\"{PATCH_SET}\""),
        format!("\"{}\"", "5e".repeat(32)),
    );
    let (plain_a, plain_b) = (a.trim_matches('"'), b.trim_matches('"'));
    let whole = pair(&a, &a);
    let member = |patches: &str| format!("\"patches\":{patches},");
    let unformed = "line 1: is no header of form 2".to_owned();
    let null = |whose: &str| {
        format!(
            "line 1: is a header whose patches state null for the install's digest in the \
             {whose}'s pair, beside the commit's {plain_a}"
        )
    };
    let differ = |whose: &str| {
        format!(
            "line 1: is a header whose patches state two digests that differ in the {whose}'s \
             pair, the install's {plain_a} and the commit's {plain_b}"
        )
    };
    let refusals = [
        (
            String::new(),
            "line 1: is a header that holds no member patches".to_owned(),
        ),
        (member(&stated(&pair("null", &a), &whole)), null("client")),
        (member(&stated(&pair(&a, &b), &whole)), differ("client")),
        // The client's pair is held ahead of an owner's pair that the header does not state.
        (member(&stated(&pair("null", &a), "null")), null("client")),
        (member(&stated(&pair(&a, &b), "null")), differ("client")),
        (member(&stated(&whole, &pair("null", &a))), null("owner")),
        (member(&stated(&whole, &pair(&a, &b))), differ("owner")),
        (
            member(&stated(&whole, &pair(&b, &b))),
            format!(
                "line 1: is a header whose patches state another pair for the owner than for \
                 the client, {plain_b} and {plain_a}"
            ),
        ),
        (member(&format!("{{\"client\":{whole}}}")), unformed.clone()),
        // A member beside the two, and a pair that states one digest and no second.
        (
            member(&format!(
                "{{\"client\":{whole},\"owner\":{whole},\"spare\":0}}"
            )),
            unformed.clone(),
        ),
        (
            member(&stated(&format!("{{\"install\":{a}}}"), &whole)),
            unformed.clone(),
        ),
        (member(&stated(&whole, "7")), unformed.clone()),
        (
            member(&stated(&pair(&a, &a.to_uppercase()), &whole)),
            unformed.clone(),
        ),
        (
            member(&stated(&whole, &whole.replace('}', ",\"spare\":0}"))),
            unformed,
        ),
    ];
    for (member, refusal) in refusals {
        let lines = headed(&member);
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{refusal}");
        let named = format!("measure-pair: {:?}: {refusal}", desk.path("samples.jsonl"));
        assert_eq!(ended.err, [named], "{member}");
        desk.unrecorded(&text(&lines), &ended);
    }
    // Each mark's name, at the number a mark carries and at another.
    let named = ["no_install", "no_digests", "owner_unstated"].map(|mark| (mark, 1));
    for (mark, number) in named.into_iter().chain([("owner_unstated", 0)]) {
        let mut named = driver();
        let members = format!("\"members\":{{\"{mark}\":{number}}}");
        named[0] = named[0].replace("\"members\":{}", &members);
        let ended = desk.lines(&named, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
        let refusal =
            format!("line 1: is a header whose members name {mark}, a mark of this command");
        assert!(ended.err[0].ends_with(&refusal), "{:?}", ended.err);
        desk.unrecorded(&text(&named), &ended);
    }

    let plain = desk.lines(&driver(), &[]);
    assert_eq!(plain.code, 0, "{:?}", plain.err);
    assert_eq!(plain.out.lines().count(), ROWS.len());
    assert!(!plain.out.contains("members"), "{}", plain.out);
    let other = pair(&b, &b);
    for (at, (patches, mark)) in [
        ("null".to_owned(), Some("no_install")),
        (stated(&whole, "null"), Some("owner_unstated")),
        (stated(&other, "null"), Some("owner_unstated")),
        (stated(&whole, &whole), None),
        (stated(&other, &other), None),
    ]
    .into_iter()
    .enumerate()
    {
        let lines = headed(&member(&patches));
        let (ended, record) = recorded(&desk, &lines, &format!("{at}.json"));
        let marked = mark.map_or(plain.out.clone(), |mark| {
            tailed(&plain.out, &format!(", \"members\": {{\"{mark}\": 1}}}}"))
        });
        assert_eq!(ended.out, marked, "{patches}");
        assert_eq!(ended.err, plain.err, "{patches}");
        assert_eq!(held(&record, &["members"]), "{}", "{patches}");
        // The mark stands behind the members the header names.
        let mut lines = lines;
        lines[0] = lines[0].replace("\"members\":{}", "\"members\":{\"window\":8}");
        let ended = desk.lines(&lines, &[]);
        let mark = mark.map_or(String::new(), |mark| format!(", \"{mark}\": 1"));
        let tail = format!(", \"members\": {{\"window\": 8{mark}}}}}");
        assert_eq!(ended.out, tailed(&plain.out, &tail), "{patches}");
    }
    let ended = desk.lines(&gate(), &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(ended.out.lines().count(), 4);
    let mark = ", \"members\": {\"no_digests\": 1}}";
    assert!(
        ended.out.lines().all(|line| line.ends_with(mark)),
        "{}",
        ended.out
    );
    // A member of a mark's name is the command's own word: a `--member` word that names one is
    // a usage fault, ahead of every read.
    for mark in ["no_install", "no_digests", "owner_unstated"] {
        let ended = desk.lines(&gate(), &["--member", &format!("{mark}=1")]);
        assert_eq!((ended.code, ended.out.as_str()), (2, ""), "{mark}");
        let fault = format!("measure-pair: --member names {mark:?}, a mark of this command\n");
        assert!(ended.err[0].starts_with(&fault), "{:?}", ended.err);
    }
}

/// A driver's header members stand last in every line its file prints, all of them under the
/// one name `members`, in the header's order and with the header's numbers. No word of the
/// command selects among them: beside a targets file each line that is printed carries them
/// all.
#[test]
fn every_line_of_a_driver_s_file_ends_with_all_of_its_header_s_members() {
    let desk = Desk::new();
    let mut lines = driver();
    let members = "\"members\":{\"window\":8,\"burst\":64,\"a\":0}";
    lines[0] = lines[0].replace("\"members\":{}", members);
    let tail = ", \"members\": {\"window\": 8, \"burst\": 64, \"a\": 0}}";
    let two = r#"{"kind":"io2-served","targets":[{"id":"io2-served.hit-latency-p99"},{"id":"io2-served.fill-throughput"}]}"#;
    let two = desk.put("two.json", two);
    let words = ["--targets", two.to_str().expect("UTF-8")];
    for (words, rows) in [(&[][..], &ROWS[..]), (&words[..], &[ROWS[2], ROWS[6]][..])] {
        let ended = desk.lines(&lines, words);
        assert_eq!(ended.code, 0, "{:?}", ended.err);
        let printed: Vec<&str> = ended.out.lines().collect();
        assert_eq!(printed.len(), rows.len(), "{}", ended.out);
        for (line, row) in printed.iter().zip(rows) {
            let head = format!("MEASURE {{\"target\": \"io2-served.{row}\", ");
            assert!(line.starts_with(&head) && line.ends_with(tail), "{line}");
            assert_eq!(line.matches("\"members\"").count(), 1, "{line}");
        }
    }
}

/// A row holds the form's thirteen members and no other count: a load row with one member
/// added behind its last, and one with its last member left out, reads as no row of its phase
/// in the form, at exit 1 with standard output empty and no record created.
#[test]
fn a_row_of_one_member_more_or_fewer_than_the_form_s_is_no_row_of_its_phase() {
    let desk = Desk::new();
    let base = driver();
    let at = rows(&base, "load").start + 3;
    let (head, last) = base[at].rsplit_once(',').expect("a row of several members");
    assert_eq!(base[at].matches(',').count(), 12, "{}", base[at]);
    for row in [
        format!("{head},{},0]", last.trim_end_matches(']')),
        format!("{head}]"),
    ] {
        let mut lines = base.clone();
        lines[at] = row;
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{}", lines[at]);
        let refusal = format!("line {}: is no row of the phase load in form 2", at + 1);
        assert!(ended.err[0].ends_with(&refusal), "{:?}", ended.err);
        desk.unrecorded(&text(&lines), &ended);
    }
}

/// A row's `engine_us` moves nothing the command gives. The fixture's rows state `null`
/// there. With an instant in every row, one a few microseconds behind the row's start, one
/// ahead of every start of the file and one behind every end, the command prints the
/// fixture's lines and notes and writes the fixture's record in every member but the digest
/// of the file's bytes: no line, no member of the record and no refusal reads the instant.
#[test]
fn the_instant_of_the_engine_s_admission_moves_no_line_and_no_member_of_the_record() {
    let desk = Desk::new();
    let base = driver();
    let (plain, plain_record) = recorded(&desk, &base, "plain.json");
    let counts = |record: Value| {
        let Value::Object(mut record) = record else {
            panic!("the record is no object");
        };
        assert!(record.remove("samples_sha256").is_some());
        record
    };
    let plain_record = counts(plain_record);
    // The instant every row states, or none for an instant 3 microseconds behind the row's start.
    let instants = [
        ("behind.json", None),
        ("ahead.json", Some(0)),
        ("late.json", Some(u64::MAX)),
    ];
    for (name, instant) in instants {
        let reported = |line: &String| match line.starts_with('[') {
            true => with(line, 12, instant.unwrap_or(number(line, 1) + 3)),
            false => line.clone(),
        };
        let lines: Vec<String> = base.iter().map(reported).collect();
        assert_ne!(lines, base, "{name}");
        let (ended, record) = recorded(&desk, &lines, name);
        assert_eq!(ended, plain, "{name}");
        assert_eq!(counts(record), plain_record, "{name}");
    }
}
