//! Cases of the boundary record that names a preempt: its bytes, its members, and what it takes of the record of a listing.

use serde_json::{Value, json};

use super::super::ledger::MAX_LEDGER;
use super::super::ops::{Op, Outcome};
use super::super::owner_tests::Scratch;
use super::preempt::{Beside, Preempt, deposed, opened};
use super::{Excluded, Last, Record, Silent, closed};

/// `MARKED` fixes the bytes of a record as `mark` leaves it behind the former's end.
pub(crate) const MARKED: &str = concat!(
    r#"{"cycle":4,"excluded_by":"preempt","form":"refused","#,
    r#""former":{"cell":"i-0123456789abcdef0","ordinal":3,"session":8589934594,"#,
    r#""started":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","#,
    r#""stream":"fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"},"#,
    r#""former_end":{"at":"2026-12-30T10:00:03Z","cause":"Exit::Retire(Target { generation: ShardGeneration(2), owner: Host(1), attempts: 1 })"},"#,
    r#""invalidated":[[3,1]],"#,
    r#""last_acknowledged":{"at":"2026-12-30T09:59:30Z","key":7,"seq":31},"last_seq":31,"#,
    r#""ledger":null,"#,
    r#""limits":["store-carried","one-store-writer","no-invalidation-asked","no-write-ruled-out","#,
    r#""ended-former-unasked","mark-made","no-detach","no-common-clock"],"#,
    r#""listened":false,"#,
    r#""pending":{"bytes":2048,"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"},"#,
    r#""replies":[],"run":"made-run-1","store":"carried","#,
    r#""successor":{"cell":"i-0fedcba9876543210","session":null}}"#,
    "\n"
);

fn marked() -> Record {
    Record {
        run: "made-run-1".to_owned(),
        cycle: 4,
        former: ("i-0123456789abcdef0".to_owned(), (2 << 32) + 2),
        successor: ("i-0fedcba9876543210".to_owned(), None),
        last_acknowledged: Some(Last {
            seq: 31,
            key: 7,
            at: "2026-12-30T09:59:30Z".to_owned(),
        }),
        invalidated: vec![(3, 1)],
        excluded: Excluded::Preempt(Preempt {
            form: "refused".to_owned(),
            ordinal: 3,
            started: "0123456789abcdef".repeat(4),
            launch: None,
            stream: "fedcba9876543210".repeat(4),
            pending: (
                2048,
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_owned(),
            ),
            listened: false,
            ledger: None,
            beside: Beside::default(),
        }),
        replies: Vec::new(),
        silent: None,
        former_end: Some((
            Some("Exit::Retire(Target { generation: ShardGeneration(2), owner: Host(1), attempts: 1 })".to_owned()),
            "2026-12-30T10:00:03Z".to_owned(),
        )),
        former_end_refused: None,
    }
}

fn changed(change: impl FnOnce(&mut Value)) -> Result<Record, String> {
    let mut value: Value = serde_json::from_str(MARKED.trim_end()).unwrap();
    change(&mut value);
    Record::parse(&format!("{value}\n"))
}

#[test]
fn a_preempt_s_record_reads_from_its_canonical_line_and_writes_that_line() {
    assert_eq!(Record::parse(MARKED), Ok(marked()));
    assert_eq!(marked().line(), MARKED);
    let mut probed = marked();
    probed.successor.1 = Some((3 << 32) + 2);
    *probed.excluded.closed_mut().unwrap() = Some((2100, "0".repeat(64)));
    probed.silent = Some(Silent::Ended);
    assert_eq!(Record::parse(&probed.line()), Ok(probed.clone()));
    // The end is stated once it is known, whoever answered.
    probed.silent = None;
    probed.replies = vec![(Op::Fill, Outcome::Refused), (Op::Get, Outcome::Miss)];
    assert_eq!(Record::parse(&probed.line()), Ok(probed));
    let mut launched = marked();
    if let Excluded::Preempt(preempt) = &mut launched.excluded {
        preempt.launch = Some("0123456789abcdef".repeat(2));
    }
    assert_eq!(Record::parse(&launched.line()), Ok(launched));
    for launch in [json!(null), json!("0123"), json!("A".repeat(32))] {
        let refused = changed(|record| record["former"]["launch"] = launch.clone());
        let why = "the boundary record's former".to_owned();
        assert_eq!(refused, Err(why), "{launch}");
    }
}

/// A member or a limit of the record of a listing is refused by its name, and so is a member or a limit of this form in
/// the record of a listing. A record that lacks a member of its form is refused by that name too, and one with a
/// member of neither by the count.
#[test]
fn a_record_that_mixes_a_member_or_a_limit_of_the_two_forms_is_refused_by_its_name() {
    let named = |refused: Result<Record, String>, name: &str| {
        let why = refused.unwrap_err();
        assert!(
            why.starts_with(&format!("the boundary record's {name}")),
            "{name}: {why}"
        );
    };
    for member in ["asked", "detached", "at", "marked"] {
        named(changed(|record| record[member] = Value::Null), member);
    }
    let played = |record: &mut Value| record["limits"][1] = "zone-loop-played".into();
    named(changed(played), "zone-loop-played");
    let listed = |change: &dyn Fn(&mut Value)| {
        let mut value: Value =
            serde_json::from_str(super::super::boundary_tests::PROBED.trim_end()).unwrap();
        change(&mut value);
        Record::parse(&format!("{value}\n"))
    };
    for member in ["pending", "form"] {
        named(listed(&|record| record[member] = "foreign".into()), member);
    }
    for limit in ["mark-made", "no-detach", "no-common-clock"] {
        named(listed(&|record| record["limits"][5] = limit.into()), limit);
    }
    named(
        listed(&|record| record["excluded_by"] = "preempt".into()),
        "asked",
    );
    named(
        changed(|record| record["excluded_by"] = "listing".into()),
        "pending",
    );
    named(
        changed(|record| record["store"] = "one-host".into()),
        "excluded_by",
    );
    named(
        changed(|record| drop(record["limits"].as_array_mut().unwrap().pop())),
        "excluded_by",
    );
    named(changed(|record| record["other"] = 1.into()), "members");
}

#[test]
fn a_member_of_a_preempt_s_record_outside_its_form_is_refused() {
    let digest = |digit: &str| Value::from(digit.repeat(64));
    let rows: [(&str, Value); 14] = [
        ("/form", json!("self")),
        ("/form", Value::Null),
        ("/former/ordinal", Value::Null),
        ("/former/started", digest("A")),
        ("/former/started", json!("0123")),
        ("/former/stream", Value::Null),
        ("/former/stream", digest("F")),
        ("/former/cell", json!("host-a")),
        ("/pending", Value::Null),
        ("/pending/bytes", json!("2048")),
        ("/pending/sha256", digest("g")),
        ("/ledger", json!({"bytes": 1})),
        ("/listened", Value::Null),
        ("/former_end/at", json!("10:00")),
    ];
    for (at, value) in rows {
        let refused = changed(|record| *record.pointer_mut(at).unwrap() = value.clone());
        let member = at[1..].split('/').next().unwrap();
        let expected = format!("the boundary record's {member}");
        assert_eq!(refused, Err(expected), "{at}: {value}");
    }
    let closed = json!({"bytes": 2100, "sha256": "0".repeat(64)});
    let unprobed = changed(|record| record["ledger"] = closed.clone());
    assert!(
        unprobed.unwrap_err().contains("ledger: "),
        "a closed ledger with no probe"
    );
    let extra = changed(|record| record["former"]["pair"] = Value::Null);
    assert_eq!(extra, Err("the boundary record's former".to_owned()));
}

/// The first cause names the former's own tenure by the numbers of its session: the generation in the upper half and
/// twice the attempts in the lower one. Another tenure's number in either place is none of its ends.
#[test]
fn a_deposed_former_s_cause_holds_the_generation_and_the_attempts_of_its_own_session() {
    let cause = |generation: u64, attempts: u64| {
        format!(
            "Exit::Retire(Target {{ generation: ShardGeneration({generation}), owner: Host(1), attempts: {attempts} }})"
        )
    };
    for (session, own) in [
        (4_294_967_298, (1, 1)),
        (12_884_901_892, (3, 2)),
        (8_589_934_602, (2, 5)),
    ] {
        for (generation, attempts) in [(1, 1), (3, 2), (2, 5), (3, 1), (1, 2), (3, 4)] {
            assert_eq!(
                deposed(&cause(generation, attempts), session),
                (generation, attempts) == own,
                "{session}: {generation} {attempts}"
            );
        }
    }
}

/// The opening bytes are the reading's only by their length, their digest and an end at a row's end.
#[test]
fn the_opening_rows_of_a_ledger_are_counted_only_where_the_bytes_are_the_reading_s() {
    let text = concat!(
        r#"{"form":1,"run":"a-run","cycle":4,"seed":7,"keys":8}"#,
        "\n",
        r#"{"seq":0,"op":"fill","key":3,"version":1,"session":4294967298}"#,
        "\n",
        r#"{"seq":1,"op":"invalidate","key":3,"version":1,"session":4294967298}"#,
        "\n",
    );
    let scratch = Scratch::new();
    let path = scratch.path().join("ledger");
    std::fs::write(&path, text).unwrap();
    let of = |bytes: usize| {
        let digest = super::super::tools::sha256_of(&text.as_bytes()[..bytes]);
        (bytes as u64, digest)
    };
    let rows = |reading: (u64, String)| {
        let (rows, closing) = opened(&path, &reading).unwrap();
        assert_eq!(closing, of(text.len()), "the whole file, by the same read");
        rows
    };
    let ends: Vec<usize> = (text.match_indices('\n').map(|(at, _)| at + 1)).collect();
    let [header, first, whole] = ends[..] else {
        panic!("three rows: {ends:?}");
    };
    assert_eq!(
        [header, first, whole].map(|bytes| rows(of(bytes))),
        [0, 1, 2].map(Some)
    );
    assert_eq!(rows(of(first - 1)), None, "inside a row");
    assert_eq!(rows((whole as u64 + 1, of(whole).1)), None, "past the end");
    assert_eq!(rows((first as u64, of(header).1)), None, "another digest");
    assert_eq!(rows(of(0)), None, "no header");
    let spelled = text.replacen("\"seq\":0", "\"seq\": 0", 1);
    std::fs::write(&path, &spelled).unwrap();
    let (rows, _) = opened(&path, &of(whole)).unwrap();
    assert_eq!(rows, None, "another spelling of one row");
}

/// The open record beside the boundary names another start only where it reads. One that does not leaves the start open.
#[test]
fn an_open_record_that_does_not_read_names_no_other_start() {
    let scratch = Scratch::new();
    let path = scratch.path().join("open");
    assert!(!Beside::of(&path).another(1, 4294967298, None));
    std::fs::write(&path, "{\"ordinal\":1,\"session\":4294967298}\n").unwrap();
    let beside = Beside::of(&path);
    assert!(!beside.another(1, 4294967298, None));
    assert!(beside.another(2, 4294967298, None) && beside.another(1, 4294967300, None));
    assert!(beside.another(1, 4294967298, Some("a")), "no launch");
    std::fs::write(
        &path,
        "{\"launch\":\"a\",\"ordinal\":1,\"session\":4294967298}\n",
    )
    .unwrap();
    let beside = Beside::of(&path);
    let launches = [None, Some("a"), Some("b")];
    let another = launches.map(|launch| beside.another(1, 4294967298, launch));
    assert_eq!(another, [false, false, true]);
    std::fs::write(&path, "{\"ordinal\":1,\"session\":null}\n").unwrap();
    assert!(
        Beside::of(&path).another(1, 4294967298, None),
        "an open with no session"
    );
}

/// A reading of the ledger is one of a regular file inside a ledger's size. A device with no end would hold its reader
/// and a larger file its hashing, so each is refused at once.
#[test]
fn a_reading_of_the_ledger_takes_a_regular_file_inside_a_ledger_s_size() {
    let scratch = Scratch::new();
    let path = |name: &str| scratch.path().join(name);
    std::fs::write(path("whole"), "header\nrow\n").unwrap();
    let digest = super::super::tools::sha256_of(b"header\nrow\n");
    assert_eq!(closed(&path("whole")).ok(), Some((11, digest)));
    let past = std::fs::File::create(path("past")).unwrap();
    past.set_len(MAX_LEDGER + 1).unwrap();
    std::fs::create_dir(path("directory")).unwrap();
    std::os::unix::fs::symlink(path("whole"), path("link")).unwrap();
    for name in ["past", "directory", "link", "absent"] {
        assert!(closed(&path(name)).is_err(), "{name}");
    }
    let endless = std::path::Path::new("/dev/zero");
    assert!(closed(endless).is_err(), "a device with no end");
}
