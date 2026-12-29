use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

use super::{ACCEPTANCE, READINESS, moved};
use crate::heap::limited;
use crate::hit_gate::Kind;
use crate::hit_gate::test_support::{UNFIT_LIMIT, padded, top};
use crate::json::Value;
use crate::measurement_frame::test_support::members;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::recovery_packages;
use crate::red_green::evidence::tests::mkfifo;
use crate::sizing_worksheet::WORKSHEET;
use crate::sizing_worksheet::spans;
use crate::text::Text;

const WORKSHEET_TEXT: &str = "{\n \"inputs\": {\n  \"shards_per_host\": {\"kind\": \"owner\", \"value\": null},\n  \"mutation_rate\": {\"kind\": \"owner\", \"value\": null}\n }\n}\n";

fn acceptance(sizing: &str) -> String {
    format!(
        "{{\n \"record\": \"acceptance\",\n \"records\": {{\n  \"frame\": {{\"version\": 6}},\n  \"sizing\": \"{sizing}\"\n }},\n \"sizing\": \"kept\"\n}}\n"
    )
}

fn readiness(acceptance_sha256: &str) -> String {
    format!(
        "{{\n \"record\": \"failover-readiness\",\n \"pins\": {{\n  \"acceptance_sha256\": \"{acceptance_sha256}\",\n  \"alarms_sha256\": null\n }}\n}}\n"
    )
}

fn sha(text: &str) -> String {
    hexdigest(text.as_bytes())
}

fn written(top: &Path, path: &str, text: &[u8]) {
    let place = top.join(path);
    fs::create_dir_all(place.parent().expect("a record has a directory"))
        .expect("the record's directory is made");
    fs::write(place, text).expect("the record is written");
}

fn pinned() -> Scratch {
    let scratch = Scratch::new("sizing-pins");
    let held = acceptance(&sha(WORKSHEET_TEXT));
    written(&scratch.0, READINESS, readiness(&sha(&held)).as_bytes());
    written(&scratch.0, ACCEPTANCE, held.as_bytes());
    scratch
}

fn pin(found: &Value) -> (String, String, String) {
    let found = members(found);
    let word = |key: &str| match found.get(key) {
        Some(Value::String(text)) => text.to_string(),
        other => panic!("a pin holds the text {key}, not {other:?}"),
    };
    assert_eq!(found.len(), 3, "{found:?}");
    (word("record"), word("member"), word("sha256"))
}

fn named(top: &Path, worksheet: &str) -> Vec<(String, String, String)> {
    moved(top, &sha(worksheet))
        .unwrap_or_else(|refusal| panic!("the pins read: {refusal}"))
        .iter()
        .map(pin)
        .collect()
}

fn applied(top: &Path, pins: &[(String, String, String)]) {
    for (record, member, sha256) in pins {
        let text = fs::read_to_string(top.join(record)).expect("the record reads");
        let key = member.rsplit('.').next().expect("a member's last name");
        let (ahead, behind) = text
            .split_once(&format!("\"{key}\": \""))
            .expect("the record holds the member once on one line");
        let (_, rest) = behind.split_once('"').expect("the pin's text ends");
        let pinned = format!("{ahead}\"{key}\": \"{sha256}\"{rest}");
        fs::write(top.join(record), pinned).expect("the pin is written");
    }
}

fn expected(worksheet: &str) -> Vec<(String, String, String)> {
    let acceptance_text = acceptance(&sha(worksheet));
    vec![
        (
            ACCEPTANCE.to_owned(),
            "records.sizing".to_owned(),
            sha(worksheet),
        ),
        (
            READINESS.to_owned(),
            "pins.acceptance_sha256".to_owned(),
            sha(&acceptance_text),
        ),
    ]
}

#[test]
fn one_owner_value_moves_both_pins_to_the_digests_named() {
    let tree = pinned();
    assert_eq!(named(&tree.0, WORKSHEET_TEXT), []);
    let one = WORKSHEET_TEXT.replacen("\"value\": null", "\"value\": 4", 1);
    let pins = named(&tree.0, &one);
    assert_eq!(pins, expected(&one));
    applied(&tree.0, &pins);
    assert_eq!(named(&tree.0, &one), []);
}

#[test]
fn two_owners_values_on_different_lines_name_one_digest_for_each_pin() {
    let tree = pinned();
    let two = WORKSHEET_TEXT.replace("\"value\": null", "\"value\": 4");
    assert_eq!(two.matches("\"value\": 4").count(), 2);
    let one = WORKSHEET_TEXT.replacen("\"value\": null", "\"value\": 4", 1);
    let pins = named(&tree.0, &two);
    assert_eq!(pins, expected(&two));
    assert_ne!(pins, expected(&one));
    applied(&tree.0, &pins);
    assert_eq!(named(&tree.0, &two), []);
    assert_eq!(named(&tree.0, &one), expected(&one));
}

#[test]
fn a_stale_readiness_pin_alone_is_named_alone() {
    let tree = pinned();
    written(&tree.0, READINESS, readiness(&"0".repeat(64)).as_bytes());
    let pins = named(&tree.0, WORKSHEET_TEXT);
    assert_eq!(pins, expected(WORKSHEET_TEXT)[1..]);
    written(
        &tree.0,
        READINESS,
        readiness("").replace("\"\"", "null").as_bytes(),
    );
    assert_eq!(
        named(&tree.0, WORKSHEET_TEXT),
        expected(WORKSHEET_TEXT)[1..]
    );
}

#[test]
fn a_tree_without_a_record_names_no_pin_of_it() {
    let bare = Scratch::new("sizing-pins-bare");
    assert_eq!(named(&bare.0, WORKSHEET_TEXT), []);
    let tree = pinned();
    fs::remove_file(tree.0.join(READINESS)).expect("the readiness record is removed");
    let one = WORKSHEET_TEXT.replacen("\"value\": null", "\"value\": 4", 1);
    assert_eq!(named(&tree.0, &one), expected(&one)[..1]);
}

#[test]
fn a_malformed_record_is_refused_by_its_fault_and_a_well_formed_one_by_the_pin_it_holds_other_than_once()
 {
    let held = acceptance(&sha(WORKSHEET_TEXT));
    let twice = held.replacen("\"sizing\":", "\"sizing\": \"\", \"sizing\":", 1);
    let unheld = held.replacen("\"sizing\":", "\"other\":", 1);
    let unclosed = held.trim_end().trim_end_matches('}');
    let unpinned = format!("acceptance record {ACCEPTANCE} holds records.sizing other than once");
    let repeated = "acceptance record repeats an object key".to_owned();
    let malformed =
        |reason: &str, at: usize| format!("acceptance record is not JSON: {reason} at byte {at}");
    let rows: [(&str, Vec<u8>, String); 10] = [
        ("a pin held twice", twice.into_bytes(), repeated.clone()),
        ("no pin", unheld.into_bytes(), unpinned.clone()),
        (
            "a second closing brace behind the object",
            format!("{}}}\n", held.trim_end()).into_bytes(),
            malformed("text after the value", held.trim_end().len()),
        ),
        (
            "a second value behind the object",
            format!("{held}[]").into_bytes(),
            malformed("text after the value", held.len()),
        ),
        (
            "an object that does not close",
            unclosed.as_bytes().to_vec(),
            malformed("expected ',' or '}'", unclosed.len()),
        ),
        (
            "two owners",
            format!("{{\"records\": {{}}, {}", &held[1..]).into_bytes(),
            repeated,
        ),
        (
            "an owner that is no object",
            b"{\"records\": 3}".to_vec(),
            unpinned.clone(),
        ),
        ("no object", b"[]".to_vec(), unpinned),
        ("no text", Vec::new(), malformed("expected a value", 0)),
        (
            "no UTF-8",
            b"{\"records\": {\"sizing\": \"\xff\"}}".to_vec(),
            "acceptance record is not JSON: the bytes are not UTF-8 from byte 24".to_owned(),
        ),
    ];
    for (name, bytes, sentence) in rows {
        let tree = pinned();
        written(&tree.0, ACCEPTANCE, &bytes);
        let refusal = moved(&tree.0, &sha(WORKSHEET_TEXT)).expect_err(name);
        assert_eq!(refusal.kind(), Kind::Refused, "{name}");
        assert_eq!(refusal.sentence().to_string(), sentence, "{name}");
    }
    let tree = pinned();
    written(&tree.0, READINESS, b"{\"pins\": {}}");
    let refusal = moved(&tree.0, &sha(WORKSHEET_TEXT)).expect_err("no readiness pin");
    assert_eq!(
        refusal.sentence().to_string(),
        format!("readiness record {READINESS} holds pins.acceptance_sha256 other than once")
    );
}

#[test]
fn a_record_that_repeats_a_key_outside_its_pin_is_refused_as_its_consuming_reader_refuses_it() {
    let held = acceptance(&sha(WORKSHEET_TEXT));
    let stale = readiness(&"0".repeat(64));
    let rows = [
        (
            "acceptance record",
            ACCEPTANCE,
            "records.sizing",
            held.replacen("{\"version\": 6}", "{\"version\": 6, \"version\": 6}", 1),
        ),
        (
            "readiness record",
            READINESS,
            "pins.acceptance_sha256",
            stale.replacen(
                "\"alarms_sha256\": null",
                "\"alarms_sha256\": null, \"alarms_sha256\": null",
                1,
            ),
        ),
    ];
    for (what, path, pin, text) in rows {
        let consumed = recovery_packages::parse(text.as_bytes(), &Text::from(what))
            .expect_err("the consuming check's reader refuses the record");
        assert_eq!(
            consumed.sentence().to_string(),
            format!("{what} repeats an object key")
        );
        let tree = pinned();
        written(&tree.0, path, text.as_bytes());
        let refusal = moved(&tree.0, &sha(WORKSHEET_TEXT)).expect_err(what);
        assert_eq!(refusal.kind(), Kind::Refused, "{what}");
        assert_eq!(
            refusal.sentence().to_string(),
            format!("{what} repeats an object key"),
            "{path} names {pin} once"
        );
    }
}

#[test]
fn a_malformed_readiness_record_is_refused_where_no_acceptance_record_stands() {
    let tree = pinned();
    fs::remove_file(tree.0.join(ACCEPTANCE)).expect("the acceptance record is removed");
    assert_eq!(named(&tree.0, WORKSHEET_TEXT), []);
    written(&tree.0, READINESS, b"{\"pins\": {}}");
    let refusal = moved(&tree.0, &sha(WORKSHEET_TEXT)).expect_err("a readiness record with no pin");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        refusal.sentence().to_string(),
        format!("readiness record {READINESS} holds pins.acceptance_sha256 other than once")
    );
}

#[test]
fn a_record_whose_value_finds_no_room_is_refused_as_unfit() {
    let held = acceptance(&sha(WORKSHEET_TEXT));
    let stale = readiness(&"0".repeat(64));
    for (name, path, text) in [
        ("the acceptance record", ACCEPTANCE, held.as_str()),
        ("the readiness record", READINESS, stale.as_str()),
    ] {
        let tree = pinned();
        written(&tree.0, READINESS, stale.as_bytes());
        let read = || moved(&tree.0, &sha(WORKSHEET_TEXT));
        let fitting = limited(UNFIT_LIMIT, read).expect(name);
        assert_eq!(fitting.len(), 1, "{name}: the stale readiness pin is named");
        written(&tree.0, path, padded(text, "padding").as_bytes());
        let refusal = limited(UNFIT_LIMIT, read).expect_err(name);
        assert!(refusal.is_unfit(), "{name}: {refusal}");
        assert_eq!(refusal.sentence().to_string(), "", "{name}");
        let passed = read().expect(name);
        assert_eq!(passed.len(), 1, "{name}, the limit lifted");
    }
}

#[test]
fn an_owner_object_whose_pairs_find_no_room_is_refused_as_unfit_behind_a_top_walk_that_fits() {
    const LIMIT: usize = 128 << 10;
    let held = acceptance(&sha(WORKSHEET_TEXT));
    let opening = "\"records\": {";
    assert_eq!(held.matches(opening).count(), 1);
    let repeated = held.replacen(
        opening,
        &format!("{opening}{}", "\"other\": 0, ".repeat(3_000)),
        1,
    );
    let top = limited(LIMIT, || spans::members(&repeated, 0));
    assert!(
        matches!(top, Ok(Some(_))),
        "the top object's walk fits under the limit: {top:?}"
    );
    let walked = || super::span(&repeated, "records", "sizing");
    let refusal = limited(LIMIT, walked).expect_err("the owner object's pairs find no room");
    assert!(refusal.is_unfit(), "{refusal}");
    let found = walked()
        .expect("the limit lifted")
        .expect("the sizing pin is found once");
    assert_eq!(
        &repeated[found],
        format!("\"{}\"", sha(WORKSHEET_TEXT)),
        "the walk counts each occurrence of a name, so the pin stands once among 3,000 others"
    );
    let tree = pinned();
    written(&tree.0, ACCEPTANCE, repeated.as_bytes());
    let refusal = moved(&tree.0, &sha(WORKSHEET_TEXT)).expect_err("a record of equal names");
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
}

#[test]
fn a_top_object_whose_pairs_find_no_room_is_refused_as_unfit_by_the_walk() {
    const LIMIT: usize = 128 << 10;
    let held = acceptance(&sha(WORKSHEET_TEXT));
    assert!(held.starts_with("{\n"));
    let wide = held.replacen(
        "{\n",
        &format!("{{\n{}", " \"other\": 0,\n".repeat(3_000)),
        1,
    );
    let top = limited(LIMIT, || spans::members(&wide, 0));
    assert!(
        matches!(&top, Err(refusal) if refusal.is_unfit()),
        "the top object's walk finds no room under the limit: {top:?}"
    );
    let walked = || super::span(&wide, "records", "sizing");
    let refusal = limited(LIMIT, walked).expect_err("the top object's pairs find no room");
    assert!(refusal.is_unfit(), "{refusal}");
    let found = walked()
        .expect("the limit lifted")
        .expect("the sizing pin is found once");
    assert_eq!(&wide[found], format!("\"{}\"", sha(WORKSHEET_TEXT)));
}

#[test]
fn a_record_that_is_no_regular_file_is_refused() {
    let tree = pinned();
    fs::remove_file(tree.0.join(ACCEPTANCE)).expect("the acceptance record is removed");
    fs::create_dir(tree.0.join(ACCEPTANCE)).expect("a directory takes its place");
    let refusal = moved(&tree.0, &sha(WORKSHEET_TEXT)).expect_err("a directory is no record");
    assert_eq!(refusal.kind(), Kind::Refused);
    let sentence = refusal.sentence().to_string();
    assert!(sentence.starts_with("acceptance record "), "{sentence}");
    assert!(sentence.ends_with(" is not a regular file"), "{sentence}");
}

/// A dangling symlink occupies the record path, so the reader reports that path as unreadable.
#[test]
fn a_dangling_link_at_a_record_s_name_is_refused_by_name_and_a_link_that_resolves_is_read() {
    let rows = [
        (ACCEPTANCE, "acceptance record", false),
        (READINESS, "readiness record", false),
        (READINESS, "readiness record", true),
    ];
    for (record, what, alone) in rows {
        let tree = pinned();
        if alone {
            fs::remove_file(tree.0.join(ACCEPTANCE)).expect("the acceptance record is removed");
        }
        fs::remove_file(tree.0.join(record)).expect("the record is removed");
        symlink("gone.json", tree.0.join(record)).expect("the link is made");
        let refusal = moved(&tree.0, &sha(WORKSHEET_TEXT)).expect_err("the entry stands");
        assert_eq!(refusal.kind(), Kind::Refused, "{record}");
        assert_eq!(
            refusal.sentence().to_string(),
            format!("{what} {record} is unreadable: No such file or directory (os error 2)"),
            "alone: {alone}"
        );
    }
    let tree = pinned();
    for record in [ACCEPTANCE, READINESS] {
        let kept = tree.0.join(record).with_extension("kept");
        fs::rename(tree.0.join(record), &kept).expect("the record moves");
        symlink(&kept, tree.0.join(record)).expect("the link is made");
    }
    let one = WORKSHEET_TEXT.replacen("\"value\": null", "\"value\": 4", 1);
    assert_eq!(named(&tree.0, &one), expected(&one));
}

#[test]
fn a_fifo_at_a_record_s_name_is_refused_with_no_wait_for_a_writer() {
    let tree = pinned();
    let fifo = tree.0.join(READINESS);
    fs::remove_file(&fifo).expect("the readiness record is removed");
    mkfifo(&fifo);
    let (sent, taken) = channel();
    let top = tree.0.clone();
    thread::spawn(move || {
        sent.send(
            moved(&top, &sha(WORKSHEET_TEXT)).map_err(|refusal| refusal.sentence().to_string()),
        )
    });
    let read = taken.recv_timeout(Duration::from_secs(20));
    let _ = fs::OpenOptions::new().read(true).write(true).open(&fifo);
    let refused = read.expect("the read ends with no writer at the FIFO");
    let sentence = refused.expect_err("a FIFO is no record");
    assert!(sentence.starts_with("readiness record "), "{sentence}");
    assert!(sentence.ends_with(" is not a regular file"), "{sentence}");
}

#[test]
fn a_record_with_a_byte_order_mark_reads_as_the_record_behind_it() {
    let tree = pinned();
    let held = format!("\u{feff}{}", acceptance(&sha(WORKSHEET_TEXT)));
    written(&tree.0, ACCEPTANCE, held.as_bytes());
    written(&tree.0, READINESS, readiness(&sha(&held)).as_bytes());
    assert_eq!(named(&tree.0, WORKSHEET_TEXT), []);
}

#[test]
fn pinned_holds_for_the_entry_at_the_tree_s_worksheet_path_alone() {
    let tree = Scratch::new("sizing-pins-own");
    let other = tree.0.join("draft.json");
    fs::write(&other, WORKSHEET_TEXT).expect("the draft is written");
    let is_pinned = |path: &Path| {
        let file = fs::File::open(path).expect("the worksheet opens");
        super::pinned(&file, path, &tree.0).map_err(|refusal| refusal.sentence().to_string())
    };
    assert_eq!(is_pinned(&other), Ok(false), "no entry at the path");
    fs::write(tree.0.join("verification"), b"").expect("a file takes the directory's name");
    assert_eq!(is_pinned(&other), Ok(false), "a file above the path");
    fs::remove_file(tree.0.join("verification")).expect("the file is removed");
    written(&tree.0, WORKSHEET, WORKSHEET_TEXT.as_bytes());
    let own = tree.0.join(WORKSHEET);
    assert_eq!(is_pinned(&own), Ok(true));
    assert_eq!(is_pinned(&other), Ok(false), "a copy of the same bytes");
    let linked = tree.0.join("linked.json");
    std::os::unix::fs::symlink(&own, &linked).expect("the link is made");
    assert_eq!(is_pinned(&linked), Ok(true), "a link to the entry");
    let second = tree.0.join("second.json");
    fs::hard_link(&own, &second).expect("the second name is made");
    assert_eq!(is_pinned(&second), Ok(true), "a second name of the entry");
    let labelled = |opened: &Path, label: &Path| {
        let file = fs::File::open(opened).expect("the worksheet opens");
        super::pinned(&file, label, &tree.0).map_err(|refusal| refusal.sentence().to_string())
    };
    assert_eq!(
        labelled(&own, &other),
        Ok(true),
        "the opened entry under the draft's name"
    );
    assert_eq!(
        labelled(&other, &own),
        Ok(false),
        "the opened draft under the entry's name"
    );
    let held = fs::File::open(&other).expect("the draft opens");
    fs::remove_file(&other).expect("the draft's name is removed");
    fs::hard_link(&own, &other).expect("the draft's name is given to the entry");
    assert_eq!(
        super::pinned(&held, &other, &tree.0).map_err(|refusal| refusal.sentence().to_string()),
        Ok(false),
        "the draft opened ahead of the change of its name"
    );
    assert_eq!(is_pinned(&other), Ok(true), "the name opened behind it");
    fs::remove_file(&own).expect("the entry is removed");
    std::os::unix::fs::symlink("sizing.json", &own).expect("the entry links to itself");
    let refused = is_pinned(&second).expect_err("a path that does not resolve");
    let named = format!(
        "sizing worksheet {} is unreadable: ",
        Text::from_os(own.as_os_str()).repr()
    );
    assert!(refused.starts_with(&named), "{refused}");
}

#[test]
fn the_checkout_s_two_records_hold_the_pins_of_its_worksheet() {
    let worksheet = fs::read(top().join(WORKSHEET)).expect("the committed worksheet reads");
    let pins = moved(&top(), &hexdigest(&worksheet)).expect("the committed records read");
    assert_eq!(pins, Vec::<Value>::new());
}
