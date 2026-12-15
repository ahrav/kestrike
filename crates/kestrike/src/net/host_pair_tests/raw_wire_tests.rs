//! The ordinary-lane cases of the raw wire cases: the plan and tape readers, the datagram counts, the header's
//! fields, the row writer, and a pinger and a responder run against each other over the in-memory link.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::super::super::link::{LinkEnd, link};
use super::super::super::owner_tests::pool;
use super::{
    ACK, DATA, End, FILL, HIT, LOST_US, PLAN, Pinger, Plan, REPLY, Request, SLOTS, Stamp, Tape,
    created, datagrams, names_a_commit, part, run, stamp, stamped,
};
use crate::net::datagram::{
    DatagramError, Datagrams, HEADER_LEN, Outgoing, Payload, PeerId, Received,
};
use crate::net::packet::{PacketLease, PacketPool};
use crate::storage::PoolKind;
use crate::storage::owner_fixture::{TestPlatform, arena_on};

/// The plan `measure-raw-pair plan` prints for the fixture workload, byte for byte.
const PLAN_TEXT: &str = "object_bytes 8192 15743 241011 8076
metadata_bytes 48 48 48 0
population_objects 4
volume_gib 1
concurrency 2
steady_s 1
saturation_s 1
raw_flush false
";

/// The tape `measure-tape tape` prints for the fixture workload and its seed 1.
const TAPE_TEXT: &str = r#"{"form":1,"kind":"io2","seed":1,"workload_sha256":"7cd2d8c110261125ac8ec3a340dcc12fca6ec9ec5b0f0d93872228d0a3903759"}
{"section":"load","rows":4}
[null,"fill",0,2,1]
[null,"fill",1,1,1]
[null,"fill",2,1,1]
[null,"fill",3,0,1]
{"section":"open","rows":8,"rate":8}
[0,"get",2,1,1]
[125000,"get",4,3,1]
[250000,"get",2,1,1]
[375000,"get",5,0,1]
[500000,"get",3,0,1]
[625000,"get",3,0,1]
[750000,"get",0,2,1]
[875000,"get",1,1,1]
{"section":"saturation","rows":4}
[null,"get",0,2,1]
[null,"get",3,0,1]
[null,"get",2,1,1]
[null,"get",0,2,1]
"#;

const MEMBERS: &str = r#""kind":"io2","seed":1,"workload_sha256":"7cd2d8c110261125ac8ec3a340dcc12fca6ec9ec5b0f0d93872228d0a3903759""#;
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn plan() -> Plan {
    Plan::read(PLAN_TEXT).unwrap()
}

fn tape() -> Tape {
    Tape::read(TAPE_TEXT, 1_000_000).unwrap()
}

fn row(offset_us: u64, key: u64, class: usize) -> Request {
    Request {
        offset_us,
        key,
        class,
    }
}

/// The wire reads the plan's eight lines and the tape as the volume case does: the same figures, the open rows
/// below the steady span alone, and a refusal of another form, a concurrency above the slots among them.
#[test]
fn the_plan_and_the_tape_read_into_the_wire_s_figures_and_refuse_another_form() {
    let read = plan();
    assert_eq!(read.object_bytes, [8192, 15743, 241_011, 8076]);
    assert_eq!(read.metadata_bytes, [48, 48, 48, 0]);
    assert_eq!((read.population_objects, read.concurrency), (4, 2));
    assert_eq!((read.steady_s, read.saturation_s), (1, 1));
    let lines: Vec<&str> = PLAN_TEXT.lines().collect();
    for (at, name) in PLAN.iter().enumerate() {
        let mut short = lines.clone();
        short.remove(at);
        assert!(Plan::read(&short.join("\n")).is_err(), "without {name}");
    }
    let most = format!("concurrency {SLOTS}");
    assert!(Plan::read(&PLAN_TEXT.replace("concurrency 2", &most)).is_ok());
    for (from, to) in [
        ("volume_gib 1", "volume_gib one"),
        ("concurrency 2", "concurrency 0"),
        ("concurrency 2", "concurrency 1025"),
        ("steady_s 1", "steady_s 1 1"),
        ("raw_flush false", "raw_flush no"),
        ("raw_flush false\n", "raw_flush false\nseeds 1\n"),
        ("metadata_bytes 48 48 48 0", "metadata_bytes 48 48 48"),
    ] {
        assert!(PLAN_TEXT.contains(from), "{from}");
        assert!(Plan::read(&PLAN_TEXT.replace(from, to)).is_err(), "{to:?}");
    }
    let rows = tape();
    assert_eq!(rows.members, MEMBERS);
    assert_eq!(
        rows.load,
        [row(0, 0, 2), row(0, 1, 1), row(0, 2, 1), row(0, 3, 0)]
    );
    assert_eq!((rows.open.len(), rows.open[1]), (8, row(125_000, 4, 3)));
    assert_eq!(
        rows.saturation,
        [row(0, 0, 2), row(0, 3, 0), row(0, 2, 1), row(0, 0, 2)]
    );
    let half = Tape::read(TAPE_TEXT, 500_000).unwrap();
    assert_eq!(half.open.last(), Some(&row(375_000, 5, 0)));
    assert_eq!(
        (half.open.len(), half.load.len(), half.saturation.len()),
        (4, 4, 4)
    );
    for (from, to) in [
        ("{\"form\":1,", "{\"form\":2,"),
        ("{\"section\":\"open\",", "{\"section\":\"steady\","),
        ("[125000,\"get\",4,3,1]", "[125000,\"get\",4]"),
        ("[null,\"get\",2,1,1]\n", ""),
    ] {
        assert!(TAPE_TEXT.contains(from), "{from}");
        let changed = TAPE_TEXT.replacen(from, to, 1);
        assert!(Tape::read(&changed, 1_000_000).is_err(), "{to:?}");
    }
}

/// EXCHANGE: an object is the DATA datagrams of its body and metadata bytes in payloads of 8,192 bytes, the last
/// one the rest: 2, 2, 30 and 1 for the workload's classes.
#[test]
fn an_object_is_the_data_datagrams_of_its_bytes_in_payloads_of_8192() {
    let read = plan();
    let sizes = read.object_bytes.iter().zip(&read.metadata_bytes);
    let counts: Vec<u32> = sizes
        .map(|(body, metadata)| datagrams((body + metadata) as u32))
        .collect();
    assert_eq!(
        counts,
        [2, 2, 30, 1],
        "8,240, 15,791, 241,059 and 8,076 bytes"
    );
    assert_eq!(
        [1, 8191, 8192, 8193, 16_384, 16_385].map(datagrams),
        [1, 1, 1, 2, 2, 3]
    );
}

/// PREPARED: a header holds its exchange's kind, slot, sequence and object bytes and reads back as stamped; its
/// other bytes stay zero, the transport's request slot and fragment index among them, so every raw datagram
/// leaves the base port; and a datagram shorter than a header reads as none.
#[test]
fn a_header_holds_its_exchange_and_leaves_every_other_byte_zero() {
    let mut header = [0; HEADER_LEN];
    stamp(&mut header, FILL, 1023, 0x0102_0304, 241_059);
    assert_eq!(stamped(&header), Some((FILL, 1023, 0x0102_0304, 241_059)));
    assert_eq!(
        header[16..29],
        [0xff, 3, 0, 0, 4, 3, 2, 1, 0xa3, 0xad, 3, 0, FILL]
    );
    let rest = header[..16].iter().chain(&header[29..]);
    assert!(rest.copied().all(|byte| byte == 0));
    assert_eq!(
        (HEADER_LEN, [HIT, FILL, REPLY, DATA, ACK]),
        (192, [1, 2, 3, 4, 5])
    );
    let mut longer = header.to_vec();
    longer.extend([7; 100]);
    assert_eq!(stamped(&longer), Some((FILL, 1023, 0x0102_0304, 241_059)));
    assert_eq!(stamped(&header[..HEADER_LEN - 1]), None);
    assert_eq!(stamped(&[]), None);
}

/// The row writer prints a part in the raw samples form byte for byte: an open row is intended at the part's
/// begin plus its tape offset, a rate row at its start, and a lost row reads `lost`.
#[test]
fn a_part_is_written_in_the_raw_samples_form_byte_for_byte() {
    let stamped = |start_us, span_us, class, fill, lost| Stamp {
        start_us,
        span_us,
        class,
        fill,
        lost,
    };
    let rows = [
        stamped(103, 337, 1, false, false),
        stamped(125_100, 1_000_900, 3, true, true),
    ];
    let mut out = Vec::new();
    let open = tape().open;
    part(&mut out, ("open", 0), (100, 1_126_050), &rows, Some(&open)).unwrap();
    part(
        &mut out,
        ("hit", 2),
        (1_126_060, 1_126_300),
        &rows[..1],
        None,
    )
    .unwrap();
    let expected = r#"{"part":"open","depth":0,"begin_us":100}
[100,103,440,"hit",1,"ok"]
[125100,125100,1126000,"fill",3,"lost"]
{"part":"open","end_us":1126050}
{"part":"hit","depth":2,"begin_us":1126060}
[103,103,440,"hit",1,"ok"]
{"part":"hit","end_us":1126300}
"#;
    assert_eq!(String::from_utf8(out).unwrap(), expected);
}

/// A transport that records the length of each datagram the transport under it took.
struct Counted<D> {
    under: D,
    sent: Rc<RefCell<Vec<usize>>>,
}

impl<'a, D: Datagrams<'a>> Datagrams<'a> for Counted<D> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        self.under.receive(pool, into, meta)
    }

    fn rx_ring(&self) -> u32 {
        self.under.rx_ring()
    }

    fn reclaim(&mut self) {
        self.under.reclaim();
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        let taken = self.under.send(batch)?;
        let lengths = batch[..taken].iter().map(Outgoing::len);
        self.sent.borrow_mut().extend(lengths);
        Ok(taken)
    }
}

type Ends = (
    End<'static, 'static, Counted<LinkEnd<'static>>>,
    End<'static, 'static, Counted<LinkEnd<'static>>>,
);

/// A pinger's end and a responder's end over one clean in-memory link, each with its own receive pool and source
/// buffer, and the lengths of the datagrams each end sent.
fn ends() -> (Ends, [Rc<RefCell<Vec<usize>>>; 2]) {
    let (near, far) = link(64, 8384);
    let arena = Box::leak(Box::new(arena_on(TestPlatform::heap(4096), 16, 8)));
    let sent = [Rc::default(), Rc::default()];
    let end = |under, at: usize| {
        let counted = Counted {
            under,
            sent: Rc::clone(&sent[at]),
        };
        let source = arena.acquire(PoolKind::ReadResponse).unwrap();
        End::new(counted, &*Box::leak(Box::new(pool())), source)
    };
    ((end(near, 0), end(far, 1)), sent)
}

/// A clock that reads one millisecond further at each read and runs `turn` ahead of the read.
fn stepped(turn: impl Fn(u64)) -> impl Fn() -> u64 {
    let now = Cell::new(0);
    move || {
        turn(now.get());
        now.replace(now.get() + 1000)
    }
}

/// One part of a samples text: its depth, begin and end, and each row as written.
struct Part {
    name: String,
    depth: u64,
    begin_us: u64,
    end_us: u64,
    rows: Vec<(u64, u64, u64, String, usize, String)>,
}

/// Reads the parts behind the header of `text` and checks each part's and each row's order in time.
fn parts(text: &str) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for line in text.lines().skip(1) {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        let number = |value: &serde_json::Value| value.as_u64().unwrap();
        let word = |value: &serde_json::Value| value.as_str().unwrap().to_owned();
        if let Some(row) = value.as_array() {
            let open = parts.last_mut().unwrap();
            let stamps = (number(&row[0]), number(&row[1]), number(&row[2]));
            assert_eq!(
                (row.len(), open.end_us),
                (6, 0),
                "a row stands inside an open part"
            );
            assert!(open.begin_us <= stamps.0 && stamps.0 <= stamps.1 && stamps.1 < stamps.2);
            let class = number(&row[4]) as usize;
            open.rows.push((
                stamps.0,
                stamps.1,
                stamps.2,
                word(&row[3]),
                class,
                word(&row[5]),
            ));
        } else if value.get("begin_us").is_some() {
            let begin_us = number(&value["begin_us"]);
            assert!(parts.last().is_none_or(|before| before.end_us <= begin_us));
            parts.push(Part {
                name: word(&value["part"]),
                depth: number(&value["depth"]),
                begin_us,
                end_us: 0,
                rows: Vec::new(),
            });
        } else {
            let open = parts.last_mut().unwrap();
            open.end_us = number(&value["end_us"]);
            assert_eq!(word(&value["part"]), open.name);
            assert!(
                open.rows.iter().all(|row| row.2 <= open.end_us),
                "{}",
                open.name
            );
        }
    }
    let named: Vec<_> = parts
        .iter()
        .map(|part| (part.name.as_str(), part.depth))
        .collect();
    let order = [
        ("open", 0),
        ("hit-1", 1),
        ("hit", 2),
        ("fill-1", 1),
        ("fill", 2),
    ];
    assert_eq!(
        named, order,
        "the five parts in the file's order at their depths"
    );
    parts
}

/// The lengths of the datagrams the pinger and the responder send for one exchange of `total` object bytes.
fn exchange(fill: bool, total: u32) -> (Vec<usize>, Vec<usize>) {
    let data = (0..datagrams(total)).map(|at| HEADER_LEN + (total - at * 8192).min(8192) as usize);
    match fill {
        true => (
            std::iter::once(HEADER_LEN).chain(data).collect(),
            vec![HEADER_LEN; 2],
        ),
        false => (vec![HEADER_LEN], data.collect()),
    }
}

/// Over the in-memory link, with a responder turn at each clock read: the header states each class's DATA
/// datagrams; the open part holds the tape's rows at their intended sends, a key of the population as a hit and
/// a key above it as a fill; each rate part holds its section's classes in order for its second; every row is
/// complete; and each end sent exactly the datagrams of the rows' exchanges, at their lengths.
#[test]
fn the_pinger_times_every_part_and_both_ends_send_each_exchange_s_datagrams() {
    let ((mut pinger, responder), sent) = ends();
    let responder = RefCell::new(responder);
    let clock = stepped(|_| responder.borrow_mut().answer());
    let mut out = Vec::new();
    run(&mut pinger, (&plan(), &tape(), COMMIT), &clock, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    let header = format!(
        "{{\"raw\":\"wire\",{MEMBERS},\"built_from\":\"{COMMIT}\",\"facts\":{{\"data_datagrams\":[2,2,30,1]}}}}"
    );
    assert_eq!(text.lines().next(), Some(header.as_str()));
    let read = parts(&text);
    let open = &read[0];
    let rows: Vec<_> = open
        .rows
        .iter()
        .map(|row| (row.0 - open.begin_us, row.3.as_str(), row.4, row.5.as_str()))
        .collect();
    let taped = [
        (0, "hit", 1, "ok"),
        (125_000, "fill", 3, "ok"),
        (250_000, "hit", 1, "ok"),
        (375_000, "fill", 0, "ok"),
        (500_000, "hit", 0, "ok"),
        (625_000, "hit", 0, "ok"),
        (750_000, "hit", 2, "ok"),
        (875_000, "hit", 1, "ok"),
    ];
    assert_eq!(rows, taped);
    let sections = [
        ("hit", [2, 0, 1, 2]),
        ("hit", [2, 0, 1, 2]),
        ("fill", [2, 1, 1, 0]),
        ("fill", [2, 1, 1, 0]),
    ];
    for (part, (op, classes)) in read[1..].iter().zip(sections) {
        assert!(part.end_us - part.begin_us >= 1_000_000, "{}", part.name);
        assert!(
            part.rows.len() > 20,
            "{} holds {} rows",
            part.name,
            part.rows.len()
        );
        for (n, row) in part.rows.iter().enumerate() {
            let written = (row.0, row.3.as_str(), row.4, row.5.as_str());
            assert_eq!(
                written,
                (row.1, op, classes[n % 4], "ok"),
                "{} row {n}",
                part.name
            );
        }
        let together = part.rows[1].1 < part.rows[0].2;
        assert_eq!(
            together,
            part.depth == 2,
            "{} keeps its depth in flight",
            part.name
        );
    }
    let totals = [8240, 15_791, 241_059, 8076];
    let (mut pinged, mut answered) = (Vec::new(), Vec::new());
    for row in read.iter().flat_map(|part| &part.rows) {
        let (request, answer) = exchange(row.3 == "fill", totals[row.4]);
        pinged.extend(request);
        answered.extend(answer);
    }
    let sorted = |mut lengths: Vec<usize>| {
        lengths.sort_unstable();
        lengths
    };
    assert_eq!(
        sorted(sent[0].borrow().clone()),
        sorted(pinged),
        "the pinger's datagrams"
    );
    assert_eq!(
        sorted(sent[1].borrow().clone()),
        sorted(answered),
        "the responder's datagrams"
    );
    assert_eq!(exchange(false, 241_059).1.len(), 30);
    assert_eq!(
        exchange(false, 241_059).1[29],
        192 + 3491,
        "the last datagram holds the rest"
    );
    assert_eq!(exchange(true, 8240), (vec![192, 8384, 240], vec![192, 192]));
}

/// SPAN: with a responder that never takes a turn, each exchange is lost one second behind its send, at the turn
/// that finds it so, the open part ends once its last row is lost, and a rate part holds one lost row for each
/// exchange of its depth. The pinger sent the requests alone.
#[test]
fn an_exchange_without_its_last_datagram_is_a_row_lost_a_second_behind_its_send() {
    let ((mut pinger, responder), sent) = ends();
    let mut out = Vec::new();
    run(
        &mut pinger,
        (&plan(), &tape(), COMMIT),
        &stepped(|_| {}),
        &mut out,
    )
    .unwrap();
    let read = parts(&String::from_utf8(out).unwrap());
    assert_eq!(read[0].rows.len(), 8);
    for part in &read {
        let held = if part.depth == 0 {
            8
        } else {
            part.depth as usize
        };
        assert_eq!(part.rows.len(), held, "{}", part.name);
        for row in &part.rows {
            let waited = row.2 - row.1;
            assert_eq!(row.5, "lost", "{} {row:?}", part.name);
            assert!(
                (LOST_US..LOST_US + 3000).contains(&waited),
                "{} {row:?}",
                part.name
            );
        }
    }
    assert_eq!(
        *sent[0].borrow(),
        [HEADER_LEN; 14],
        "eight, one, two, one and two requests"
    );
    assert!(sent[1].borrow().is_empty());
    drop(responder);
}

/// A datagram of an earlier sequence, of another kind than the exchange awaits, of another slot or of no slot
/// moves no exchange: a hit of two DATA datagrams stays in flight through all four and ends at the receive that
/// returns its second own datagram.
#[test]
fn a_datagram_of_another_sequence_kind_or_slot_moves_no_exchange() {
    let ((mut near, mut far), _sent) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8240], 4).unwrap();
    let clock = stepped(|_| {});
    assert!(
        pinger.start(false, 0, &clock),
        "a hit from slot 0 under sequence 1"
    );
    let mut send = |kind: u8, slot: u32, sequence: u32| {
        let mut header = [0; HEADER_LEN];
        stamp(&mut header, kind, slot, sequence, 8240);
        let datagram = Outgoing {
            peer: PeerId(0),
            header: &header,
            payload: [Payload::EMPTY; 2],
        };
        assert_eq!(far.link.send(&[datagram]), Ok(1));
    };
    for (kind, slot, sequence) in [(DATA, 0, 0), (ACK, 0, 1), (DATA, 1, 1), (DATA, SLOTS, 1)] {
        send(kind, slot, sequence);
    }
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.rows[0].span_us),
        (1, 0),
        "the hit is in flight"
    );
    send(DATA, 0, 1);
    pinger.receive(&clock);
    assert_eq!(pinger.live, 1, "one of its two datagrams");
    send(DATA, 0, 1);
    send(DATA, 0, 1);
    pinger.receive(&clock);
    assert_eq!((pinger.live, pinger.free.len()), (0, SLOTS as usize));
    assert_eq!(
        pinger.rows[0].span_us, 3000,
        "the third clock read behind the send"
    );
    assert!(!pinger.rows[0].lost);
}

/// The samples file is created only where no entry stands: a second creation and a link at the path are refused
/// and the link's target keeps its bytes. A commit is 40 lowercase hexadecimal digits.
#[test]
fn the_samples_file_is_created_new_and_the_commit_is_forty_hexadecimal_digits() {
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "raw-wire-samples", 0o700);
    let path = dir.join("wire.samples");
    drop(created(&path).expect("a path with no entry is created"));
    assert!(created(&path).is_err(), "an existing file is refused");
    let (target, link) = (dir.join("target"), dir.join("link.samples"));
    std::fs::write(&target, "kept").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(created(&link).is_err(), "a link is refused");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "kept");
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(names_a_commit(COMMIT));
    for other in [
        "",
        &COMMIT[1..],
        &COMMIT.to_uppercase(),
        &COMMIT.replace('0', "g"),
    ] {
        assert!(!names_a_commit(other), "{other:?}");
    }
}

/// RAW-NO-CACHE: the cases' file names no type of the cache's volume, storage, owner, client or session and no
/// frame check, so nothing of the cache reads or writes a raw datagram.
#[test]
fn the_cases_file_names_no_type_of_the_cache() {
    let text = include_str!("raw_wire.rs");
    for word in [
        "Volume", "Storage", "Owner", "Client", "Session", "frame::", "decode",
    ] {
        assert!(!text.contains(word), "raw_wire.rs names {word}");
    }
    assert!(text.contains("link.send") && text.contains("link.receive"));
}
