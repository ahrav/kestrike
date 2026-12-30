use std::collections::HashMap;
use std::ffi::OsString;

use serde_json::{Value, json};

use super::boundary::{Excluded, Last, Probe, Record, Silent, UNMARKED, celled, given, instant};
use super::exercise::{Exercise, GATED_SUCCESSOR};
use super::ops::{Op, Outcome};
use super::rules::{Composition, Event};

/// `PROBED` fixes the expected bytes for a probed takeover.
pub(crate) const PROBED: &str = concat!(
    r#"{"asked":"2026-12-24T09:59:58Z","#,
    r#""at":["2026-12-24T10:05:00Z","2026-12-24T10:10:00Z"],"cycle":4,"#,
    r#""detached":"2026-12-24T10:00:00Z","excluded_by":"listing","#,
    r#""former":{"cell":"i-0123456789abcdef0","session":8589934594},"former_end":null,"#,
    r#""invalidated":[[3,1]],"#,
    r#""last_acknowledged":{"at":"2026-12-24T09:59:30Z","key":7,"seq":31},"last_seq":31,"#,
    r#""ledger":{"bytes":2048,"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"},"#,
    r#""limits":["store-carried","zone-loop-played","one-store-writer","no-invalidation-asked","#,
    r#""no-write-ruled-out","ended-former-unasked"],"#,
    r#""listened":true,"marked":"2026-12-24T10:10:05Z","#,
    r#""replies":[["fill","refused"],["get","miss"]],"run":"made-run-1","store":"carried","#,
    r#""successor":{"cell":"i-0fedcba9876543210","session":12884901890}}"#,
    "\n"
);

pub(crate) fn probed() -> Record {
    Record {
        run: "made-run-1".to_owned(),
        cycle: 4,
        former: ("i-0123456789abcdef0".to_owned(), (2 << 32) + 2),
        successor: ("i-0fedcba9876543210".to_owned(), Some((3 << 32) + 2)),
        last_acknowledged: Some(Last {
            seq: 31,
            key: 7,
            at: "2026-12-24T09:59:30Z".to_owned(),
        }),
        invalidated: vec![(3, 1)],
        excluded: Excluded::Listing {
            asked: "2026-12-24T09:59:58Z".to_owned(),
            detached: "2026-12-24T10:00:00Z".to_owned(),
            at: [
                "2026-12-24T10:05:00Z".to_owned(),
                "2026-12-24T10:10:00Z".to_owned(),
            ],
            marked: "2026-12-24T10:10:05Z".to_owned(),
            listened: true,
            ledger: Some((
                2048,
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_owned(),
            )),
        },
        replies: vec![(Op::Fill, Outcome::Refused), (Op::Get, Outcome::Miss)],
        silent: None,
        former_end: None,
    }
}

/// `ENDED` fixes the expected bytes for a probed takeover whose former owner the product ended on the loss of its device, five seconds behind the detach's ask.
pub(crate) const ENDED: &str = concat!(
    r#"{"asked":"2026-12-24T09:59:58Z","#,
    r#""at":["2026-12-24T10:05:00Z","2026-12-24T10:10:00Z"],"cycle":4,"#,
    r#""detached":"2026-12-24T10:00:00Z","excluded_by":"listing","#,
    r#""former":{"cell":"i-0123456789abcdef0","session":8589934594},"#,
    r#""former_end":{"at":"2026-12-24T10:00:03Z","cause":"Exit::Rerun(ControllerEvent): DeviceRequest"},"#,
    r#""invalidated":[[3,1]],"#,
    r#""last_acknowledged":{"at":"2026-12-24T09:59:30Z","key":7,"seq":31},"last_seq":31,"#,
    r#""ledger":{"bytes":2048,"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"},"#,
    r#""limits":["store-carried","zone-loop-played","one-store-writer","no-invalidation-asked","#,
    r#""no-write-ruled-out","ended-former-unasked"],"#,
    r#""listened":false,"marked":"2026-12-24T10:10:05Z","#,
    r#""replies":[],"run":"made-run-1","silent":"ended","store":"carried","#,
    r#""successor":{"cell":"i-0fedcba9876543210","session":12884901890}}"#,
    "\n"
);

pub(crate) fn ended() -> Record {
    let mut record = Record {
        replies: Vec::new(),
        silent: Some(Silent::Ended),
        former_end: Some((
            Some("Exit::Rerun(ControllerEvent): DeviceRequest".to_owned()),
            "2026-12-24T10:00:03Z".to_owned(),
        )),
        ..probed()
    };
    *record.listened_mut() = false;
    record
}

fn changed(change: impl FnOnce(&mut Value)) -> Result<Record, String> {
    let mut value: Value = serde_json::from_str(PROBED.trim_end()).unwrap();
    change(&mut value);
    Record::parse(&format!("{value}\n"))
}

#[test]
fn the_record_reads_from_its_canonical_line_and_writes_that_line() {
    assert_eq!(Record::parse(PROBED), Ok(probed()));
    assert_eq!(probed().line(), PROBED);
    let mut marked = Record {
        successor: (probed().successor.0, None),
        replies: Vec::new(),
        ..probed()
    };
    *marked.ledger_mut() = None;
    assert_eq!(Record::parse(&marked.line()), Ok(marked.clone()));
    assert!(marked.line().contains(r#""session":null"#));
    for silent in [Silent::Ended, Silent::Unanswered] {
        for replies in [vec![], vec![(Op::Fill, Outcome::Error)]] {
            let silenced = Record {
                replies,
                silent: Some(silent),
                ..probed()
            };
            let line = silenced.line();
            assert!(line.contains(&format!(r#""silent":"{}""#, silent.word())));
            assert_eq!(Record::parse(&line), Ok(silenced));
        }
    }
    let errors = Record {
        replies: vec![(Op::Fill, Outcome::Error), (Op::Get, Outcome::Error)],
        ..probed()
    };
    assert!(
        errors
            .line()
            .contains(r#"[["fill","error"],["get","error"]]"#)
    );
    assert_eq!(Record::parse(&errors.line()), Ok(errors));
    let empty = Record {
        last_acknowledged: None,
        invalidated: Vec::new(),
        ..probed()
    };
    assert!(empty.line().contains(r#""last_seq":null"#));
    assert_eq!(Record::parse(&empty.line()), Ok(empty));
}

#[test]
fn a_line_that_is_not_the_canonical_text_of_the_record_s_members_is_refused() {
    let line = PROBED.trim_end();
    let spaced = line.replacen("\"cycle\":4", "\"cycle\": 4", 1);
    let doubled = line.replacen("\"cycle\":4", "\"cycle\":5,\"cycle\":4", 1);
    let reordered = format!("{{\"run\":\"made-run-1\",{}", &line[1..]).replacen(
        ",\"run\":\"made-run-1\",\"store\"",
        ",\"store\"",
        1,
    );
    assert!(serde_json::from_str::<Value>(&reordered).is_ok());
    for (text, what) in [
        (line.to_owned(), "no line feed"),
        (format!("{line}\n\n"), "two line feeds"),
        (format!("{spaced}\n"), "a space"),
        (format!("{doubled}\n"), "a member stated twice"),
        (format!("{reordered}\n"), "members in another order"),
        (String::new(), "no byte"),
    ] {
        assert_eq!(
            Record::parse(&text),
            Err("the boundary record is no canonical line".to_owned()),
            "{what}"
        );
    }
    let members = Err("the boundary record's members".to_owned());
    let formed = Err("the boundary record's excluded_by, store or limits".to_owned());
    assert_eq!(Record::parse(&format!("[{line}]\n")), members, "an array");
    assert_eq!(changed(|value| value["more"] = json!(1)), members);
    for member in [
        "asked",
        "at",
        "cycle",
        "detached",
        "excluded_by",
        "former",
        "former_end",
        "invalidated",
        "last_acknowledged",
        "last_seq",
        "ledger",
        "limits",
        "listened",
        "marked",
        "replies",
        "run",
        "store",
        "successor",
    ] {
        let without = changed(|value| drop(value.as_object_mut().unwrap().remove(member)));
        let refused = match member {
            "excluded_by" | "store" | "limits" => &formed,
            _ => &members,
        };
        assert_eq!(&without, refused, "{member}");
    }
}

#[test]
fn a_member_outside_its_form_is_refused() {
    let refused = |member: &str, to: Value, what: &str| {
        let read = changed(|value| value[member] = to.clone());
        let named = read.as_ref().is_err_and(|why| why.contains(what));
        assert!(named, "{member} as {to}: {read:?}");
    };
    let fixed = "excluded_by, store or limits";
    refused("excluded_by", json!("reservation"), fixed);
    refused("store", json!("fresh"), fixed);
    refused("limits", json!(["store-carried"]), fixed);
    refused("limits", json!([]), fixed);
    refused("run", json!("a run"), "run or cycle");
    refused("cycle", json!("4"), "run or cycle");
    refused("cycle", json!(-1), "run or cycle");
    let cell = "i-0123456789abcdef0";
    for (member, to) in [
        ("former", json!({"cell": cell, "session": null})),
        (
            "former",
            json!({"cell": "i-0fedcba9876543210", "session": 2}),
        ),
        ("former", json!({"cell": "host-a", "session": 2})),
        ("former", json!({"cell": cell})),
        ("former", json!({"cell": cell, "session": 2, "more": 1})),
        (
            "successor",
            json!({"cell": "I-0FEDCBA9876543210", "session": 4}),
        ),
        (
            "successor",
            json!({"cell": "i-0fedcba9876543210", "session": "4"}),
        ),
        ("successor", json!([cell, 4])),
    ] {
        refused(member, to, member);
    }
    for at in [
        json!(["2026-12-24T10:05:00Z"]),
        json!([
            "2026-12-24T10:05:00Z",
            "2026-12-24T10:10:00Z",
            "2026-12-24T10:15:00Z"
        ]),
        json!(["2026-12-24T10:05:00Z", "2026-12-24 10:10:00"]),
        json!([1_766_570_700, 1_766_571_000]),
    ] {
        refused("at", at, "at");
    }
    refused("detached", json!("24 December"), "detached");
    let rise = "instants";
    refused("detached", json!("2026-12-24T10:05:00Z"), rise);
    refused("detached", json!("2026-12-24T10:06:00Z"), rise);
    refused(
        "at",
        json!(["2026-12-24T10:10:00Z", "2026-12-24T10:10:00Z"]),
        rise,
    );
    refused(
        "at",
        json!(["2026-12-24T10:10:00Z", "2026-12-24T10:05:00Z"]),
        rise,
    );
    refused("marked", json!("the mark"), "marked");
    refused("ledger", json!(null), "ledger");
    refused("ledger", json!({"bytes": 2048, "sha256": "e3b0"}), "ledger");
    refused("ledger", json!({"bytes": "2048"}), "ledger");
    refused("listened", json!("true"), "listened");
    refused("last_seq", json!(30), "last_seq");
    refused("last_seq", json!(null), "last_seq");
    refused("last_seq", json!("31"), "last_seq");
    let last = "last_acknowledged";
    refused(last, json!({"at": "2026-12-24T09:59:30Z", "key": 7}), last);
    refused(last, json!({"at": "noon", "key": 7, "seq": 31}), last);
    refused(
        last,
        json!({"at": "2026-12-24T09:59:30Z", "key": "7", "seq": 31}),
        last,
    );
    refused(last, json!(31), last);
    refused("invalidated", json!([[3]]), "invalidated");
    refused("invalidated", json!([[3, 1, 0]]), "invalidated");
    refused("invalidated", json!([[3, "1"]]), "invalidated");
    refused("invalidated", json!({"3": 1}), "invalidated");
    let unmarked = changed(|value| {
        value["last_seq"] = json!(null);
        value["last_acknowledged"] = json!(null);
    });
    assert_eq!(
        unmarked,
        Err("the boundary record's invalidated".to_owned()),
        "an invalidation of a ledger with no line"
    );
}

#[test]
fn the_replies_are_the_fill_s_and_then_the_get_s_and_a_probed_record_with_fewer_states_why() {
    let ordered = "replies: a reply of the fill, then a reply of the get, and no other";
    for replies in [
        json!([["get", "miss"], ["fill", "refused"]]),
        json!([["get", "miss"]]),
        json!([["fill", "refused"], ["fill", "refused"]]),
        json!([["fill", "refused"], ["get", "miss"], ["get", "miss"]]),
        json!([["invalidate", "acked"]]),
        json!([["fill", "refused"], ["invalidate", "acked"]]),
        json!([["fill", "foreign"], ["get", "miss"]]),
        json!([["fill", "Refused"], ["get", "miss"]]),
        json!([["fill", "refused"], ["get", 0]]),
    ] {
        let read = changed(|value| value["replies"] = replies.clone());
        assert_eq!(
            read,
            Err(format!("the boundary record's {ordered}")),
            "{replies}"
        );
    }
    for replies in [json!(["fill", "refused"]), json!([["fill"]]), json!(null)] {
        let read = changed(|value| value["replies"] = replies.clone());
        assert_eq!(
            read,
            Err("the boundary record's replies".to_owned()),
            "{replies}"
        );
    }
    let worded = Err(
        "the boundary record's silent: it stands where a probed record holds fewer than two replies, \
         and nowhere else"
            .to_owned(),
    );
    for replies in [json!([]), json!([["fill", "refused"]])] {
        let unworded = changed(|value| value["replies"] = replies.clone());
        assert_eq!(
            unworded, worded,
            "{replies}: fewer than two replies and no word"
        );
    }
    let whole = changed(|value| value["silent"] = json!("ended"));
    assert_eq!(whole, worded, "two replies and a word");
    let unprobed = |change: &dyn Fn(&mut Value)| {
        changed(|value| {
            value["successor"]["session"] = json!(null);
            value["ledger"] = json!(null);
            value["replies"] = json!([]);
            change(value);
        })
    };
    assert!(unprobed(&|_| {}).is_ok());
    let replied = unprobed(&|value| value["replies"] = json!([["fill", "refused"]]));
    assert_eq!(replied, worded, "a reply ahead of the probe");
    let silenced = unprobed(&|value| value["silent"] = json!("ended"));
    assert_eq!(silenced, worded, "a word ahead of the probe");
    for word in [json!("quiet"), json!(true), json!(null)] {
        let read = changed(|value| {
            value["replies"] = json!([]);
            value["silent"] = word.clone();
        });
        assert_eq!(
            read,
            Err("the boundary record's silent".to_owned()),
            "{word}"
        );
    }
}

#[test]
fn the_record_states_the_detach_s_ask_and_the_former_s_end_beside_a_silence_of_no_reply_alone() {
    assert_eq!(Record::parse(ENDED), Ok(ended()));
    assert_eq!(ended().line(), ENDED);
    let uncaused = Record {
        former_end: Some((None, "2026-12-24T10:00:03Z".to_owned())),
        ..ended()
    };
    let stated = r#""former_end":{"at":"2026-12-24T10:00:03Z","cause":null}"#;
    assert!(uncaused.line().contains(stated));
    assert_eq!(Record::parse(&uncaused.line()), Ok(uncaused));
    let altered = |change: &dyn Fn(&mut Value)| {
        let mut value: Value = serde_json::from_str(ENDED.trim_end()).unwrap();
        change(&mut value);
        Record::parse(&format!("{value}\n"))
    };
    let at_return = altered(&|value| value["asked"] = json!("2026-12-24T10:00:00Z"));
    assert_eq!(
        at_return.map(|mut record| record.asked_mut().clone()),
        Ok("2026-12-24T10:00:00Z".to_owned()),
        "an ask at the instant of the detach's return"
    );
    let rise = Err(
        "the boundary record's instants: the detach's ask is at or ahead of its return, and the return, \
         the first listing and the second rise"
            .to_owned(),
    );
    let behind = altered(&|value| value["asked"] = json!("2026-12-24T10:00:01Z"));
    assert_eq!(behind, rise, "an ask behind the detach's return");
    for asked in [json!("noon"), json!(1_798_106_398), json!(null)] {
        let read = altered(&|value| value["asked"] = asked.clone());
        assert_eq!(
            read,
            Err("the boundary record's asked".to_owned()),
            "{asked}"
        );
    }
    let end = |cause: Value, at: Value| json!({"at": at, "cause": cause});
    let (lost, at) = (
        json!("Exit::Rerun(ControllerEvent): DeviceRequest"),
        json!("2026-12-24T10:00:03Z"),
    );
    for (what, former_end) in [
        ("a cause that is a number", end(json!(7), at.clone())),
        ("an empty cause", end(json!(""), at.clone())),
        (
            "a cause of 257 bytes",
            end(json!("c".repeat(257)), at.clone()),
        ),
        (
            "an instant in another form",
            end(lost.clone(), json!("noon")),
        ),
        ("no instant", json!({"cause": lost.clone()})),
        ("no cause", json!({"at": at.clone()})),
        (
            "a third member",
            json!({"at": at.clone(), "cause": lost.clone(), "more": 1}),
        ),
        ("a list", json!([lost.clone(), at.clone()])),
        ("a word", lost.clone()),
    ] {
        let read = altered(&|value| value["former_end"] = former_end.clone());
        assert_eq!(
            read,
            Err("the boundary record's former_end".to_owned()),
            "{what}"
        );
    }
    let longest = altered(&|value| value["former_end"]["cause"] = json!("c".repeat(256)));
    assert!(longest.is_ok(), "a cause of 256 bytes: {longest:?}");
    let beside = Err(
        "the boundary record's former_end: it stands beside silent as ended and no reply, and nowhere else"
            .to_owned(),
    );
    let unanswered = altered(&|value| value["silent"] = json!("unanswered"));
    assert_eq!(unanswered, beside, "an owner that still listened");
    let replied = altered(&|value| value["replies"] = json!([["fill", "error"]]));
    assert_eq!(replied, beside, "an owner that gave a reply");
    let answered = changed(|value| value["former_end"] = end(lost.clone(), at.clone()));
    assert_eq!(answered, beside, "an owner that gave both replies");
    let unprobed = altered(&|value| {
        value["successor"]["session"] = json!(null);
        value["ledger"] = json!(null);
        value.as_object_mut().unwrap().remove("silent");
    });
    assert_eq!(unprobed, beside, "a record that no probe has closed");
}

#[test]
fn an_instant_is_whole_seconds_of_utc_in_one_form_and_a_cell_is_an_instance_id() {
    for text in [
        "1970-01-01T00:00:00Z",
        "2026-12-24T10:05:00Z",
        "9999-12-31T23:59:59Z",
    ] {
        assert!(instant(text), "{text}");
    }
    for text in [
        "2026-12-24T10:05:00",
        "2026-12-24T10:05:00+00:00",
        "2026-12-24T10:05:00.5Z",
        "2026-12-24 10:05:00Z",
        "2026-12-24t10:05:00z",
        "2026-13-24T10:05:00Z",
        "2026-00-24T10:05:00Z",
        "2026-12-32T10:05:00Z",
        "2026-12-00T10:05:00Z",
        "2026-12-24T24:05:00Z",
        "2026-12-24T10:60:00Z",
        "2026-12-24T10:05:60Z",
        "26-12-24T10:05:00Z",
        "2026-12-24T10:05:00Z ",
        "",
    ] {
        assert!(!instant(text), "{text}");
    }
    for cell in ["i-0123456789abcdef0", "i-01234567"] {
        assert!(celled(cell), "{cell}");
    }
    for cell in [
        "i-0123456789abcdef",
        "i-0123456789ABCDEF0",
        "0123456789abcdef0",
        "i-",
        "i-0123456789abcdef0 ",
        "a",
    ] {
        assert!(!celled(cell), "{cell}");
    }
}

#[test]
fn fill_and_check_take_a_gated_successor_with_the_peer_and_the_boundary_alone() {
    let gated = [None, Some(false), Some(true)].map(|named| Composition::Cache { named });
    for composition in gated {
        assert_eq!(given(composition, Event::Successor, (true, true)), Ok(()));
        assert_eq!(
            given(composition, Event::Successor, (true, false)),
            Err(UNMARKED.to_owned())
        );
        for given_alone in [(false, false), (false, true)] {
            assert_eq!(
                given(composition, Event::Successor, given_alone),
                Err(GATED_SUCCESSOR.to_owned()),
                "{given_alone:?}"
            );
        }
        for event in [Event::Plain, Event::Replace, Event::Return, Event::Cut] {
            assert_eq!(
                given(composition, event, (false, false)),
                Ok(()),
                "{event:?}"
            );
            for stray in [(true, false), (false, true), (true, true)] {
                assert_eq!(
                    given(composition, event, stray),
                    Err(GATED_SUCCESSOR.to_owned()),
                    "{event:?} {stray:?}"
                );
            }
        }
    }
    for given_any in [(false, false), (true, false), (true, true)] {
        assert_eq!(
            given(Composition::Fixture, Event::Successor, given_any),
            Ok(())
        );
    }
    assert_eq!(
        UNMARKED,
        "KESTRIKE_CELL_BOUNDARY: unset: a successor under the gated owner is judged by its takeover \
         boundary"
    );
}

#[test]
fn the_boundary_s_word_is_read_with_the_event_successor_alone() {
    let words = |more: &[(&str, &str)]| {
        let pairs = [
            ("RUN", "made-run-1"),
            ("CYCLE", "4"),
            ("DEVICE", "/dev/nvme1n1"),
            ("BYTES", "1073741824"),
            ("STATE", "/var/lib/cell"),
            ("LIMIT_S", "160"),
            ("WC_MANIFEST", "/etc/kestrike/wc.json"),
            ("WORKLOAD", "/etc/kestrike/workload.json"),
            ("SEED", "7"),
        ];
        let all: HashMap<String, OsString> = (pairs.iter().chain(more))
            .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), OsString::from(value)))
            .collect();
        Exercise::read(&|name| all.get(name).cloned()).map(|exercise| exercise.boundary)
    };
    let peer = [
        ("EVENT", "successor"),
        ("PEER_OPEN", "/var/lib/peer/open"),
        ("PEER_LEDGER", "/var/lib/peer/ledger"),
    ];
    assert_eq!(words(&peer), Ok(None));
    let mut marked = peer.to_vec();
    marked.push(("BOUNDARY", "/var/lib/peer/boundary"));
    assert_eq!(words(&marked), Ok(Some("/var/lib/peer/boundary".into())));
    let alone = [("EVENT", "successor"), marked[3]];
    assert_eq!(
        words(&alone),
        Ok(Some("/var/lib/peer/boundary".into())),
        "a successor with the boundary and no peer"
    );
    let unpeered =
        "KESTRIKE_CELL_PEER_OPEN is not set: the event successor takes the peer's open record";
    let unpeered = Err(unpeered.to_owned());
    assert_eq!(words(&[("EVENT", "successor")]), unpeered);
    let half = [alone[0], alone[1], peer[2]];
    assert_eq!(
        words(&half),
        unpeered,
        "a peer's ledger with no open record"
    );
    let name = Err("KESTRIKE_CELL_BOUNDARY".to_owned());
    marked[3] = ("BOUNDARY", "peer/boundary");
    let relative = "KESTRIKE_CELL_BOUNDARY: peer/boundary: an absolute path";
    assert_eq!(words(&marked), Err(relative.to_owned()), "a relative path");
    assert_eq!(words(&[("BOUNDARY", "/var/lib/peer/boundary")]), name);
    let replaced = [("EVENT", "replace"), ("BOUNDARY", "/var/lib/peer/boundary")];
    assert_eq!(words(&replaced), name, "an event that takes no boundary");
}

/// `REFUSED` fixes the expected bytes for a refused successor's record behind its probe.
pub(crate) const REFUSED: &str = concat!(
    r#"{"cycle":4,"excluded_by":"refused","#,
    r#""former":{"cell":"i-0123456789abcdef0","session":8589934594},"#,
    r#""last_acknowledged":{"at":"2026-12-24T09:59:30Z","key":7,"seq":31},"last_seq":31,"#,
    r#""limits":["store-copied","provider-answer-stated","volume-record-laid"],"#,
    r#""probe":{"key":5,"seq":32,"version":1},"#,
    r#""refusals":{"product":"SingleReach","provider":{"at":"2026-12-24T10:00:00Z","#,
    r#""code":"VolumeInUse","volume":"vol-0123456789abcdef0"}},"#,
    r#""replies":[["fill","acked"],["get","hit"]],"run":"made-run-1","store":"one-host","#,
    r#""successor":{"cell":"i-0fedcba9876543210","session":null}}"#,
    "\n"
);

pub(crate) fn refused() -> Record {
    Record {
        successor: (probed().successor.0, None),
        invalidated: Vec::new(),
        excluded: Excluded::Refused {
            asked: "2026-12-24T10:00:00Z".to_owned(),
            volume: "vol-0123456789abcdef0".to_owned(),
            laid: true,
            probe: Probe {
                key: 5,
                version: 1,
                seq: Some(32),
            },
        },
        replies: vec![(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Hit)],
        ..probed()
    }
}

/// `unfilled` is `record` with no line of the probe's fill, as ahead of the fill's acknowledgment.
fn unfilled(mut record: Record) -> Record {
    if let Excluded::Refused { probe, .. } = &mut record.excluded {
        probe.seq = None;
    }
    record
}

fn refused_with(change: impl FnOnce(&mut Value)) -> Result<Record, String> {
    let mut value: Value = serde_json::from_str(REFUSED.trim_end()).unwrap();
    change(&mut value);
    Record::parse(&format!("{value}\n"))
}

#[test]
fn a_refused_successor_s_record_reads_from_its_canonical_line_and_writes_that_line() {
    assert_eq!(Record::parse(REFUSED), Ok(refused()));
    assert_eq!(refused().line(), REFUSED);
    assert!(!REFUSED.contains("invalidated"));
    assert!(!refused().taken_over());
    assert!(probed().taken_over());
    let lodged = unfilled(Record {
        replies: Vec::new(),
        ..refused()
    });
    assert!(
        lodged
            .line()
            .contains(r#""probe":{"key":5,"seq":null,"version":1}"#)
    );
    assert_eq!(Record::parse(&lodged.line()), Ok(lodged.clone()));
    let ended = Record {
        silent: Some(Silent::Ended),
        ..lodged
    };
    assert_eq!(Record::parse(&ended.line()), Ok(ended));
    let stalled = Record {
        replies: vec![(Op::Fill, Outcome::Acked)],
        silent: Some(Silent::Unanswered),
        ..refused()
    };
    assert_eq!(Record::parse(&stalled.line()), Ok(stalled));
    let mut unlaid = refused();
    if let Excluded::Refused { laid, .. } = &mut unlaid.excluded {
        *laid = false;
    }
    let two = r#""limits":["store-copied","provider-answer-stated"],"#;
    assert!(unlaid.line().contains(two), "{}", unlaid.line());
    assert_eq!(Record::parse(&unlaid.line()), Ok(unlaid));
}

#[test]
fn a_refused_successor_s_record_holds_both_refusals_its_volume_its_probe_and_no_successor_session()
{
    let refusals = "refusals: the provider's code VolumeInUse with its instant and its volume, and the product's variant SingleReach";
    let named = |read: Result<Record, String>, what: &str, case: &str| {
        assert_eq!(read, Err(format!("the boundary record's {what}")), "{case}");
    };
    for (code, case) in [
        (json!("InvalidVolume.NotFound"), "another code"),
        (json!("volumeinuse"), "the code in another case"),
        (json!(""), "an empty code"),
        (json!(null), "no code"),
    ] {
        let read = refused_with(|value| value["refusals"]["provider"]["code"] = code);
        named(read, refusals, case);
    }
    for (variant, case) in [
        (json!("Conflict"), "another variant"),
        (json!("Store(Absent)"), "a store error"),
        (json!(""), "an empty variant"),
    ] {
        let read = refused_with(|value| value["refusals"]["product"] = variant);
        named(read, refusals, case);
    }
    for (volume, case) in [
        (json!("vol-XYZ"), "a volume outside its form"),
        (
            json!("i-0123456789abcdef0"),
            "an instance in the volume's place",
        ),
        (json!(null), "no volume"),
    ] {
        let read = refused_with(|value| value["refusals"]["provider"]["volume"] = volume);
        named(read, refusals, case);
    }
    let unprovided = refused_with(|value| {
        drop(
            value["refusals"]
                .as_object_mut()
                .unwrap()
                .remove("provider"),
        );
    });
    named(unprovided, refusals, "no provider's refusal");
    let unproduced = refused_with(|value| {
        drop(value["refusals"].as_object_mut().unwrap().remove("product"));
    });
    named(unproduced, refusals, "no product's refusal");
    let third = refused_with(|value| value["refusals"]["zone"] = json!("Refused"));
    named(third, refusals, "a third refusal");
    let more = refused_with(|value| value["refusals"]["provider"]["message"] = json!("in use"));
    named(more, refusals, "a member more of the provider's answer");
    let undated = refused_with(|value| value["refusals"]["provider"]["at"] = json!("noon"));
    named(undated, "refusals", "an instant in another form");

    let sessioned = refused_with(|value| value["successor"]["session"] = json!(12_884_901_890_u64));
    named(
        sessioned,
        "successor: a refused successor opened under no session",
        "a session of a successor",
    );
    let members = "members";
    let detached = refused_with(|value| value["detached"] = json!("2026-12-24T10:00:00Z"));
    named(detached, members, "a detach beside the refusals");
    let invalidated = refused_with(|value| value["invalidated"] = json!([[3, 1]]));
    named(
        invalidated,
        members,
        "the invalidations of a takeover's record",
    );
    let unrefused = refused_with(|value| {
        drop(value.as_object_mut().unwrap().remove("refusals"));
    });
    named(unrefused, members, "no refusals");
    let fixed = "excluded_by, store or limits";
    let carried = refused_with(|value| value["store"] = json!("carried"));
    named(carried, fixed, "a carried store beside a refusal");
    let listed = refused_with(|value| value["excluded_by"] = json!("listing"));
    named(listed, fixed, "a listing beside one host's store");
    let one = refused_with(|value| value["limits"] = json!(["store-copied"]));
    named(one, fixed, "one limit");
    let limits = refused_with(|value| {
        value["limits"] = json!([
            "store-carried",
            "zone-loop-played",
            "one-store-writer",
            "no-invalidation-asked",
            "no-write-ruled-out"
        ]);
    });
    named(limits, fixed, "a takeover's limits");
    let relisted = changed(|value| {
        value["limits"] = json!([
            "store-copied",
            "provider-answer-stated",
            "volume-record-laid"
        ]);
    });
    named(relisted, fixed, "a refusal's limits on a takeover's record");

    let placed = "probe: its seq is the line behind last_seq where the fill was acknowledged, and null elsewhere";
    let far = refused_with(|value| value["probe"]["seq"] = json!(40));
    named(far, placed, "a line that is not the one behind last_seq");
    let at = refused_with(|value| value["probe"]["seq"] = json!(31));
    named(at, placed, "the marked line itself");
    let unplaced = refused_with(|value| value["probe"]["seq"] = json!(null));
    named(unplaced, placed, "an acknowledged fill with no line");
    let unfilled =
        refused_with(|value| value["replies"] = json!([["fill", "error"], ["get", "hit"]]));
    named(unfilled, placed, "a line with no acknowledged fill");
    let unmarked = refused_with(|value| {
        value["last_seq"] = json!(null);
        value["last_acknowledged"] = json!(null);
        value["probe"]["seq"] = json!(null);
        value["replies"] = json!([]);
    });
    named(unmarked, placed, "a record that marks no line");
    let worded = refused_with(|value| value["probe"]["key"] = json!("5"));
    named(worded, "probe", "a key that is no number");
    let short = refused_with(|value| {
        drop(value["probe"].as_object_mut().unwrap().remove("version"));
    });
    named(short, "probe", "no version");

    let silent =
        "silent: it stands where a probed record holds fewer than two replies, and nowhere else";
    let one = refused_with(|value| value["replies"] = json!([["fill", "acked"]]));
    named(one, silent, "one reply and no word");
    let both = refused_with(|value| value["silent"] = json!("ended"));
    named(both, silent, "two replies and a word");
}

pub(crate) const PREEMPTED: &str = concat!(
    r#"{"cycle":4,"excluded_by":"preempt","#,
    r#""former":{"cell":"i-0123456789abcdef0","session":8589934594},"#,
    r#""former_end":{"at":"2026-12-24T10:00:03Z","#,
    r#""cause":"Exit::Retire(Target { generation: ShardGeneration(1), owner: Host(1), attempts: 1 })"},"#,
    r#""invalidated":[[3,1]],"#,
    r#""last_acknowledged":{"at":"2026-12-24T09:59:30Z","key":7,"seq":31},"last_seq":31,"#,
    r#""ledger":{"bytes":2048,"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"},"#,
    r#""limits":["store-carried","one-store-writer","no-invalidation-asked","no-write-ruled-out","#,
    r#""ended-former-unasked","mark-made","no-detach","no-common-clock"],"#,
    r#""listened":false,"#,
    r#""pending":{"bytes":1024,"sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"},"#,
    r#""replies":[],"run":"made-run-1","silent":"ended","store":"carried","#,
    r#""successor":{"cell":"i-0fedcba9876543210","session":12884901890}}"#,
    "\n"
);

pub(crate) fn preempted() -> Record {
    let digest = |text: &str| text.to_owned();
    Record {
        excluded: Excluded::Preempt {
            listened: false,
            pending: (
                1024,
                digest("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
            ),
            ledger: (
                2048,
                digest("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
            ),
        },
        replies: Vec::new(),
        silent: Some(Silent::Ended),
        former_end: Some((
            Some(super::boundary::DEPOSED.to_owned()),
            "2026-12-24T10:00:03Z".to_owned(),
        )),
        ..probed()
    }
}

fn preempted_with(change: impl FnOnce(&mut Value)) -> Result<Record, String> {
    let mut value: Value = serde_json::from_str(PREEMPTED.trim_end()).unwrap();
    change(&mut value);
    Record::parse(&format!("{value}\n"))
}

#[test]
fn a_record_of_a_preempt_reads_from_its_canonical_line_and_writes_that_line() {
    assert_eq!(Record::parse(PREEMPTED), Ok(preempted()));
    assert_eq!(preempted().line(), PREEMPTED);
    let marked = Record {
        successor: (probed().successor.0, None),
        silent: None,
        former_end: None,
        ..preempted()
    };
    assert!(marked.line().contains(r#""former_end":null"#));
    assert_eq!(Record::parse(&marked.line()), Ok(marked));
    let answered = Record {
        replies: vec![(Op::Fill, Outcome::Refused), (Op::Get, Outcome::Miss)],
        silent: None,
        former_end: None,
        ..preempted()
    };
    assert_eq!(Record::parse(&answered.line()), Ok(answered));
    for member in [
        "cycle",
        "former",
        "former_end",
        "invalidated",
        "last_acknowledged",
        "last_seq",
        "ledger",
        "listened",
        "pending",
        "replies",
        "run",
        "successor",
    ] {
        let without = preempted_with(|value| drop(value.as_object_mut().unwrap().remove(member)));
        let members = Err("the boundary record's members".to_owned());
        assert_eq!(without, members, "{member}");
    }
    assert_eq!(
        preempted_with(|value| value["more"] = json!(1)),
        Err("the boundary record's members".to_owned())
    );
    for member in ["pending", "ledger"] {
        for stated in [
            json!(null),
            json!({"bytes": 1024}),
            json!({"bytes": "1024", "sha256": "e3b0"}),
            json!({"bytes": 1024, "sha256": "e3b0"}),
            json!([1024, "e3b0"]),
        ] {
            let read = preempted_with(|value| value[member] = stated.clone());
            let refused = Err(format!("the boundary record's {member}"));
            assert_eq!(read, refused, "{member} as {stated}");
        }
    }
    let unheard = preempted_with(|value| value["listened"] = json!("no"));
    assert_eq!(unheard, Err("the boundary record's listened".to_owned()));
    assert_eq!(Record::parse(PROBED), Ok(probed()));
    assert_eq!(
        (probed().line(), ended().line()),
        (PROBED.to_owned(), ENDED.to_owned())
    );
}

#[test]
fn a_member_or_a_limit_of_one_takeover_form_in_the_other_is_refused_by_its_name() {
    let listing: Value = serde_json::from_str(PROBED.trim_end()).unwrap();
    let preempt: Value = serde_json::from_str(PREEMPTED.trim_end()).unwrap();
    let crossed = |what: &str, of: &str, own: &str| {
        Err(format!(
            "the boundary record's {what}: it belongs to a record of the form {of}, and this one states {own}"
        ))
    };
    for member in ["asked", "at", "detached", "marked"] {
        let read = preempted_with(|value| value[member] = listing[member].clone());
        assert_eq!(read, crossed(member, "listing", "preempt"), "{member}");
    }
    let read = changed(|value| value["pending"] = preempt["pending"].clone());
    assert_eq!(read, crossed("pending", "preempt", "listing"));
    let read = preempted_with(|value| value["limits"] = listing["limits"].clone());
    let word = "limits: zone-loop-played";
    assert_eq!(read, crossed(word, "listing", "preempt"));
    for (at, word) in ["mark-made", "no-detach", "no-common-clock"]
        .into_iter()
        .enumerate()
    {
        let read = changed(|value| {
            let limits = value["limits"].as_array_mut().unwrap();
            limits.push(json!(word));
        });
        let named = format!("limits: {word}");
        assert_eq!(read, crossed(&named, "preempt", "listing"), "word {at}");
    }
    let read = changed(|value| value["excluded_by"] = json!("preempt"));
    assert_eq!(read, crossed("asked", "listing", "preempt"));
    let read = preempted_with(|value| value["excluded_by"] = json!("listing"));
    assert_eq!(read, crossed("pending", "preempt", "listing"));
    let formed = Err("the boundary record's excluded_by, store or limits".to_owned());
    let read = preempted_with(|value| value["store"] = json!("one-host"));
    assert_eq!(read, formed);
    let read = preempted_with(|value| drop(value["limits"].as_array_mut().unwrap().pop()));
    assert_eq!(read, formed);
    let read = preempted_with(|value| value["excluded_by"] = json!("refused"));
    assert_eq!(read, formed);
}
