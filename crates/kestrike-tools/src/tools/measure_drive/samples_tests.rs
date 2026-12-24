//! Given the values of the form's fixture rows, the samples writer writes those lines byte for
//! byte, and a header's `patches` as its caller states them.

use std::collections::BTreeMap;
use std::io;

use super::samples::{Op, Outcome, Pair, Patches, Phase, Row, Samples};
use super::{Counters, Poll, Port};

/// The fixture rows of the form, with 64 digits in the place of the workload's digest. The run's
/// fifth admitted call is the read-back of the steady fill, which writes no row, so the rows'
/// `order` passes over 4. The load's two lines state the answer of a client that reads no port
/// and keeps no counter, written by a driver that has no count of the poll's turns there. The
/// later lines state a port whose third count is missing by itself and whose fourth falls over
/// the steady phase, two counters of the client's own, and the count of the poll's turns.
const FIXTURE: &str = r#"{"form":2,"kind":"io2-served","seed":1,"workload_sha256":"0000000000000000000000000000000000000000000000000000000000000000","run":"fixture","members":{},"zero_unix_us":0,"patches":null,"caller":"polling","debug_assertions":false}
{"phase":"load","begin_us":0,"counters":[null,null,null,null,null,null],"handle_counters":{}}
[0,0,40,"fill",0,8192,"acked",null,0,0,0,1,null]
{"phase":"load","end_us":50,"counters":[null,null,null,null,null,null],"handle_counters":{}}
{"phase":"steady","begin_us":100,"counters":[0,10,null,3,0,0],"handle_counters":{"fetch.get_retries":1,"fetch.outcomes.complete":1},"poll_turns":7}
[100,100,160,"get",0,8192,"hit",8240,100,0,1,1,130]
[1766,1770,1800,"get",1,8192,"miss",null,1768,0,2,1,null]
[1766,1800,1900,"fill",1,8192,"acked",null,1800,0,3,1,1850]
{"phase":"steady","end_us":2000,"counters":[0,25,null,2,0,1],"handle_counters":{"fetch.get_retries":4,"fetch.outcomes.complete":3},"poll_turns":26}
{"phase":"read_back","begin_us":2000,"counters":[0,25,null,2,0,1],"handle_counters":{"fetch.get_retries":4,"fetch.outcomes.complete":3},"poll_turns":26}
{"phase":"read_back","end_us":2000,"counters":[0,26,null,2,0,1],"handle_counters":{"fetch.get_retries":4,"fetch.outcomes.complete":4},"poll_turns":27}
{"phase":"saturation","begin_us":2000,"counters":[0,26,null,2,0,1],"handle_counters":{"fetch.get_retries":4,"fetch.outcomes.complete":4},"poll_turns":27}
[2000,2000,2050,"get",0,8192,"hit",8240,2000,0,5,1,null]
{"phase":"saturation","end_us":2100,"counters":[0,27,null,2,0,1],"handle_counters":{"fetch.get_retries":4,"fetch.outcomes.complete":5},"poll_turns":29}
{"closed":{"hits":2,"compared_bytes":16480,"fills":2,"read_back":1}}
"#;

#[test]
fn the_samples_writer_writes_the_fixture_lines_byte_for_byte() {
    let row = |stamps: [u64; 4], op, key, outcome, compared, owner| Row {
        intended_us: stamps[0],
        start_us: stamps[1],
        end_us: stamps[2],
        op,
        key,
        bytes: 8192,
        outcome,
        compared,
        attempted_us: stamps[3],
        owner,
        order: 0,
        in_flight: 1,
        engine_us: None,
    };
    // A row of the fixture with its place among the run's admitted calls and the instant of the
    // engine's admission, where the client reported one.
    let admitted = |row: Row, order, engine_us| Row {
        order,
        engine_us,
        ..row
    };
    let hit = |stamps| row(stamps, Op::Get, 0, Outcome::Hit, Some(8240), Some(0));
    let acked = |stamps, key| row(stamps, Op::Fill, key, Outcome::Acked, None, Some(0));
    let missed = row(
        [1766, 1770, 1800, 1768],
        Op::Get,
        1,
        Outcome::Miss,
        None,
        Some(0),
    );
    let mut out = Vec::new();
    let mut samples = Samples::new(&mut out, false, None);
    let digest = "0".repeat(64);
    // What the client counted at a bound: the port's second count and the second of its own
    // two counters move from bound to bound, and the port's fourth count falls once. The writer
    // takes the count of the poll's turns from the driver and reads none off the answer, so the
    // thread the answer names moves no byte.
    let counted = |second, fourth, last, [retries, complete]: [u64; 2]| Counters {
        port: Port {
            bw_in_allowance_exceeded: Some(0),
            bw_out_allowance_exceeded: Some(second),
            pps_allowance_exceeded: None,
            conntrack_allowance_exceeded: Some(fourth),
            linklocal_allowance_exceeded: Some(0),
            rx_missed_frames: Some(last),
        },
        handle: BTreeMap::from([
            ("fetch.get_retries".to_owned(), retries),
            ("fetch.outcomes.complete".to_owned(), complete),
        ]),
        poll: Poll::Runtime(Some(1)),
    };
    let none = Counters {
        port: Port::default(),
        handle: BTreeMap::new(),
        poll: Poll::Driver,
    };
    let lines = [
        samples.header("io2-served", 1, &digest, "fixture", &BTreeMap::new(), 0),
        samples.begin(Phase::Load, 0, &none, None),
        samples.row(&acked([0, 0, 40, 0], 0)),
        samples.end(Phase::Load, 50, &none, None),
        samples.begin(Phase::Steady, 100, &counted(10, 3, 0, [1, 1]), Some(7)),
        samples.row(&admitted(hit([100, 100, 160, 100]), 1, Some(130))),
        samples.row(&admitted(missed, 2, None)),
        samples.row(&admitted(acked([1766, 1800, 1900, 1800], 1), 3, Some(1850))),
        samples.end(Phase::Steady, 2000, &counted(25, 2, 1, [4, 3]), Some(26)),
        samples.begin(Phase::ReadBack, 2000, &counted(25, 2, 1, [4, 3]), Some(26)),
        samples.end(Phase::ReadBack, 2000, &counted(26, 2, 1, [4, 4]), Some(27)),
        samples.begin(
            Phase::Saturation,
            2000,
            &counted(26, 2, 1, [4, 4]),
            Some(27),
        ),
        samples.row(&admitted(hit([2000, 2000, 2050, 2000]), 5, None)),
        samples.end(
            Phase::Saturation,
            2100,
            &counted(27, 2, 1, [4, 5]),
            Some(29),
        ),
        samples.closed(1),
    ];
    assert!(lines.iter().all(Result::is_ok), "{lines:?}");
    assert_eq!(String::from_utf8(out).expect("UTF-8"), FIXTURE);
    // A header with members, written by a driver built with debug assertions whose caller
    // states both pairs of the patch set, and a row that no owner answered, admitted beside two
    // others, which the fixture leaves out. Under either word on the build the header states
    // the caller's form, `polling`, ahead of it.
    let (install, commit) = ("1a".repeat(32), "2b".repeat(32));
    let client = Pair::new(Some(&install), &commit).expect("two digests");
    let owner = Pair::new(None, &commit).expect("a commit's digest");
    let patches = Patches {
        client: client.clone(),
        owner: Some(owner),
    };
    let mut out = Vec::new();
    let mut samples = Samples::new(&mut out, true, Some(&patches));
    let members = BTreeMap::from([("window".to_owned(), 8), ("a \"b\"".to_owned(), 7)]);
    let refused = Row {
        in_flight: 3,
        ..admitted(
            row([5, 6, 7, 5], Op::Get, 3, Outcome::Refused, None, None),
            9,
            Some(6),
        )
    };
    let lines = [
        samples.header(
            "io2-served",
            2,
            &digest,
            "r-1",
            &members,
            1_797_300_000_000_000,
        ),
        samples.row(&refused),
    ];
    assert!(lines.iter().all(Result::is_ok), "{lines:?}");
    let text = String::from_utf8(out).expect("UTF-8");
    let (header, row) = text.split_once('\n').expect("two lines");
    let members = format!(
        r#""run":"r-1","members":{{"a \"b\"":7,"window":8}},"zero_unix_us":1797300000000000,"patches":{{"client":{{"install":"{install}","commit":"{commit}"}},"owner":{{"install":null,"commit":"{commit}"}}}},"caller":"polling","debug_assertions":true}}"#
    );
    assert!(header.ends_with(&members), "{header}");
    assert_eq!(
        row,
        "[5,6,7,\"get\",3,8192,\"refused\",null,5,null,9,3,6]\n"
    );
    // A caller whose run's order states no pair for the owner.
    let unstated = Patches {
        client,
        owner: None,
    };
    let mut out = Vec::new();
    let mut samples = Samples::new(&mut out, false, Some(&unstated));
    let written = samples.header("io2", 2, &digest, "r-1", &BTreeMap::new(), 0);
    assert!(written.is_ok(), "{written:?}");
    let header = String::from_utf8(out).expect("UTF-8");
    let patches = format!(
        r#""patches":{{"client":{{"install":"{install}","commit":"{commit}"}},"owner":null}},"caller":"polling","debug_assertions":false}}"#
    );
    assert!(header.trim_end().ends_with(&patches), "{header}");
}

/// A phase line states the port's six counts each at its own place: the five allowance counts
/// in the order of inbound bandwidth, outbound bandwidth, packets a second, tracked connections
/// and link-local traffic, and then the receiving port's missed frames. With six counts that
/// differ, each named by its field, the line holds each at that place, so a writer that set two
/// counts in each other's places states another line; and each count alone missing is `null`
/// at its place and moves no other.
#[test]
fn a_phase_line_states_each_of_the_port_s_six_counts_at_its_own_place() {
    let port = Port {
        bw_in_allowance_exceeded: Some(11),
        bw_out_allowance_exceeded: Some(22),
        pps_allowance_exceeded: Some(33),
        conntrack_allowance_exceeded: Some(44),
        linklocal_allowance_exceeded: Some(55),
        rx_missed_frames: Some(66),
    };
    let line = |port: Port| {
        let counters = Counters {
            port,
            handle: BTreeMap::new(),
            poll: Poll::Driver,
        };
        let mut out = Vec::new();
        let mut samples = Samples::new(&mut out, false, None);
        let written = samples.end(Phase::Saturation, 7, &counters, None);
        assert!(written.is_ok(), "{written:?}");
        String::from_utf8(out).expect("UTF-8")
    };
    let stated = |counts: &str| {
        format!(
            "{{\"phase\":\"saturation\",\"end_us\":7,\"counters\":[{counts}],\"handle_counters\":{{}}}}\n"
        )
    };
    assert_eq!(line(port), stated("11,22,33,44,55,66"));
    let missing = [
        (
            Port {
                bw_in_allowance_exceeded: None,
                ..port
            },
            "null,22,33,44,55,66",
        ),
        (
            Port {
                bw_out_allowance_exceeded: None,
                ..port
            },
            "11,null,33,44,55,66",
        ),
        (
            Port {
                pps_allowance_exceeded: None,
                ..port
            },
            "11,22,null,44,55,66",
        ),
        (
            Port {
                conntrack_allowance_exceeded: None,
                ..port
            },
            "11,22,33,null,55,66",
        ),
        (
            Port {
                linklocal_allowance_exceeded: None,
                ..port
            },
            "11,22,33,44,null,66",
        ),
        (
            Port {
                rx_missed_frames: None,
                ..port
            },
            "11,22,33,44,55,null",
        ),
    ];
    for (port, counts) in missing {
        assert_eq!(line(port), stated(counts));
    }
    // A counter's name reaches the line as JSON text: a quote and a backslash each behind a
    // backslash, and a control character as its escape.
    let counters = Counters {
        port: Port::default(),
        handle: BTreeMap::from([("a \"b\"\\\u{1}".to_owned(), 7)]),
        poll: Poll::Driver,
    };
    let mut out = Vec::new();
    let mut samples = Samples::new(&mut out, false, None);
    let written = samples.end(Phase::Saturation, 7, &counters, None);
    assert!(written.is_ok(), "{written:?}");
    let escaped = r#"{"phase":"saturation","end_us":7,"counters":[null,null,null,null,null,null],"handle_counters":{"a \"b\"\\\u0001":7}}"#;
    let line = String::from_utf8(out).expect("UTF-8");
    assert_eq!(line, format!("{escaped}\n"));
}

/// A pair holds each digest in the one form the header writes, 64 lowercase hexadecimal digits:
/// a text of another length, an upper-case digit and a letter past `f` are each refused, with
/// the name of the digest, so no caller's text stands in a header in a digest's place.
#[test]
fn a_pair_takes_a_digest_of_64_lowercase_hexadecimal_digits_alone() {
    let digest = "0f".repeat(32);
    assert!(Pair::new(Some(&digest), &digest).is_ok());
    assert!(Pair::new(None, &digest).is_ok());
    let others = [
        digest[1..].to_owned(),
        format!("{digest}0"),
        digest.to_uppercase(),
        digest.replacen('f', "g", 1),
        String::new(),
    ];
    let unformed = |name: &str| format!("{name} is not 64 lowercase hexadecimal digits");
    for other in &others {
        let install = Pair::new(Some(other), &digest);
        assert_eq!(install, Err(unformed("install")), "{other:?}");
        let commit = Pair::new(Some(&digest), other);
        assert_eq!(commit, Err(unformed("commit")), "{other:?}");
        // The install's digest is named ahead of the commit's.
        let both = Pair::new(Some(other), other);
        assert_eq!(both, Err(unformed("install")), "{other:?}");
    }
}

/// The header and a phase's opening and closing line hold the client's names, and the writer
/// holds each, the whole line ahead of its line feed, to 65,536 bytes, the most the reader of
/// a driver's file takes of such a line. One name fills each line to its length, a member's
/// in the header and a counter's in a phase line, and opens with a quote, which the line
/// states as two bytes, and a letter of two bytes, so the line's encoded bytes are counted
/// and neither its characters nor the name's own bytes: at 65,536 bytes the line is written
/// whole with its line feed, and at 65,537 the writer refuses it by its name and its length
/// and writes no byte of it. The writer flushes the lines ahead of a line it refuses, and a
/// flush that fails is the output's failure: its error stands in the refusal's place.
///
/// The case rejects a writer that bounds a phase's lines and not the header, or one of a
/// phase's two lines alone, one that bounds the client's names and not the whole line, one
/// whose bound stands a byte off, counts the line feed, counts characters or counts a name
/// ahead of its escapes, one that writes part of a line it refuses, and one that drops the
/// error of the flush ahead of its refusal.
#[test]
fn a_line_of_the_client_s_names_is_written_whole_at_65_536_bytes_and_not_at_all_past_them() {
    let digest = "0".repeat(64);
    let header = format!(
        r#"{{"form":2,"kind":"io2-served","seed":1,"workload_sha256":"{digest}","run":"fixture","members":{{"":7}},"zero_unix_us":0,"patches":null,"caller":"polling","debug_assertions":false}}"#
    );
    let opening = r#"{"phase":"steady","begin_us":100,"counters":[null,null,null,null,null,null],"handle_counters":{"":7},"poll_turns":3}"#;
    let closing = r#"{"phase":"read_back","end_us":100,"counters":[null,null,null,null,null,null],"handle_counters":{"":7}}"#;
    // Each line with an empty name in the client's place, and the name its refusal gives it.
    let frames = [
        (header.as_str(), "the header"),
        (opening, "the opening line of steady"),
        (closing, "the closing line of read_back"),
    ];
    for (frame, what) in frames {
        assert_eq!(frame.matches("\"\":7").count(), 1, "{frame}");
        for bytes in [65_536, 65_537] {
            // The name's text in the line: `\"`, the letter's two bytes and the filler.
            let filler = "n".repeat(bytes - frame.len() - 4);
            let name = format!("\"\u{e9}{filler}");
            let line = frame.replace("\"\":7", &format!("\"\\\"\u{e9}{filler}\":7"));
            assert_eq!(line.len(), bytes);
            let named = BTreeMap::from([(name, 7)]);
            // The opening line's count of 3 is a runtime's, and the closing line states none.
            let poll = match what {
                "the opening line of steady" => Poll::Runtime(Some(3)),
                _ => Poll::Unstated,
            };
            let counters = Counters {
                port: Port::default(),
                handle: named.clone(),
                poll,
            };
            let mut out = Vec::new();
            let mut samples = Samples::new(&mut out, false, None);
            let written = match what {
                "the header" => samples.header("io2-served", 1, &digest, "fixture", &named, 0),
                "the opening line of steady" => {
                    samples.begin(Phase::Steady, 100, &counters, Some(3))
                }
                _ => samples.end(Phase::ReadBack, 100, &counters, None),
            };
            if bytes == 65_536 {
                assert!(written.is_ok(), "{what}: {written:?}");
                assert_eq!(out, format!("{line}\n").into_bytes(), "{what}");
                continue;
            }
            let refused = written.expect_err("a line past the bound is refused");
            assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{what}");
            let reason = format!(
                "{what} holds 65537 bytes, and a line that holds the client's names holds at \
                 most 65536"
            );
            assert_eq!(refused.to_string(), reason);
            assert!(out.is_empty(), "{what}: {} bytes are written", out.len());
        }
    }

    /// An output that takes every byte and fails each flush.
    struct Unflushed;
    impl io::Write for Unflushed {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::other("the output does not flush"))
        }
    }
    let long = BTreeMap::from([("n".repeat(65_536), 7)]);
    let mut samples = Samples::new(Unflushed, false, None);
    let failed = samples.header("io2-served", 1, &digest, "fixture", &long, 0);
    let failed = failed.expect_err("the flush ahead of the refusal fails");
    assert_eq!(failed.kind(), io::ErrorKind::Other);
    assert_eq!(failed.to_string(), "the output does not flush");
}
