//! The ordinary-lane cases of the raw wire cases: the plan and tape readers, the datagram counts, the header's
//! fields, the row writer, and a pinger and a responder run against each other over the in-memory link.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use super::super::super::link::{LinkEnd, link};
use super::super::super::owner_tests::pool;
use super::{
    ACK, DATA, End, FILL, HIT, PLAN, Pinger, Plan, REPLY, Request, SCAN, SLOTS, STRIPE, Stamp,
    Tape, created, datagrams, names_a_commit, part, placed, run, stamp, stamped, totals,
};
use crate::net::datagram::{
    DatagramError, Datagrams, HEADER_LEN, Outgoing, Payload, PeerId, Received,
};
use crate::net::packet::{PacketLease, PacketPool};
use crate::net::{INDEX_AT, KIND_AT, REQUEST_AT};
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
    let spans = PLAN_TEXT.replace("steady_s 1", "steady_s 7");
    let spans = Plan::read(&spans.replace("saturation_s 1", "saturation_s 9")).unwrap();
    assert_eq!((spans.steady_s, spans.saturation_s), (7, 9));
    let unkept = PLAN_TEXT.replace("volume_gib 1", "volume_gib one");
    assert_eq!(
        Plan::read(&unkept.replace("concurrency 2", "concurrency two")).unwrap_err(),
        "the plan's volume_gib holds a value that is no number",
        "the first line of another form, as the volume's reader names it"
    );
    assert_eq!(
        Plan::read(&PLAN_TEXT.replace("raw_flush false", "raw_flush no")).unwrap_err(),
        "the plan's raw_flush is neither true nor false"
    );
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
    let none = Tape::read(TAPE_TEXT, 0).unwrap();
    assert_eq!(
        (none.load.len(), none.open.len(), none.saturation.len()),
        (4, 0, 4),
        "a steady span of no length keeps the other sections whole"
    );
    let trailed = format!("{TAPE_TEXT}[null,\"get\",0,2,1]\n");
    assert_eq!(
        Tape::read(&trailed, 1_000_000).unwrap_err(),
        "a line stands behind the tape's last section"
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

/// PREPARED and FLOW: a header holds its exchange's kind, slot, sequence and object bytes and reads back as
/// stamped, and holds the slot again where the transport reads a wire slot. Its other bytes stay zero, the
/// transport's kind and fragment index among them, so the transport picks a raw datagram's source port by its
/// slot alone. A datagram shorter than a header reads as none.
#[test]
fn a_header_holds_its_exchange_and_leaves_every_other_byte_zero() {
    let mut header = [0; HEADER_LEN];
    stamp(&mut header, FILL, 1023, 0x0102_0304, 241_059);
    assert_eq!(stamped(&header), Some((FILL, 1023, 0x0102_0304, 241_059)));
    assert_eq!(
        header[16..29],
        [0xff, 3, 0, 0, 4, 3, 2, 1, 0xa3, 0xad, 3, 0, FILL]
    );
    assert_eq!(header[56..58], [3, 0xff], "slot 1,023 in the wire's order");
    let rest = header[..16].iter().chain(&header[29..56]);
    assert!(rest.chain(&header[58..]).copied().all(|byte| byte == 0));
    assert_eq!(
        (REQUEST_AT, KIND_AT, INDEX_AT),
        (56, 10, 96),
        "the bytes the transport picks a source port by"
    );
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

/// What a case reads and sets of one end's transport: the length of each datagram the transport took, the
/// datagrams it returned to its end, and the most datagrams each of its next sends takes, all of them once the
/// queue is empty.
#[derive(Clone, Default)]
struct Probe {
    sent: Rc<RefCell<Vec<usize>>>,
    received: Rc<Cell<usize>>,
    caps: Rc<RefCell<VecDeque<usize>>>,
}

/// A transport that keeps a [`Probe`] of the transport under it.
struct Counted<D> {
    under: D,
    probe: Probe,
}

impl<'a, D: Datagrams<'a>> Datagrams<'a> for Counted<D> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let got = self.under.receive(pool, into, meta)?;
        self.probe.received.set(self.probe.received.get() + got);
        Ok(got)
    }

    fn rx_ring(&self) -> u32 {
        self.under.rx_ring()
    }

    fn reclaim(&mut self) {
        self.under.reclaim();
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        let cap = self.probe.caps.borrow_mut().pop_front();
        let offered = batch.len().min(cap.unwrap_or(usize::MAX));
        if offered == 0 {
            return Ok(0);
        }
        let taken = self.under.send(&batch[..offered])?;
        let lengths = batch[..taken].iter().map(Outgoing::len);
        self.probe.sent.borrow_mut().extend(lengths);
        Ok(taken)
    }
}

type Ends = (
    End<'static, 'static, Counted<LinkEnd<'static>>>,
    End<'static, 'static, Counted<LinkEnd<'static>>>,
);

/// A pinger's end and a responder's end over one clean in-memory link of `capacity` datagrams a direction, each
/// with its own receive pool and source buffer, and each end's probe.
fn ends_over(capacity: usize) -> (Ends, [Probe; 2]) {
    let (near, far) = link(capacity, 8384);
    let arena = Box::leak(Box::new(arena_on(TestPlatform::heap(4096), 16, 8)));
    let probes = [Probe::default(), Probe::default()];
    let end = |under, at: usize| {
        let counted = Counted {
            under,
            probe: probes[at].clone(),
        };
        let source = arena.acquire(PoolKind::ReadResponse).unwrap();
        End::new(counted, &*Box::leak(Box::new(pool())), source)
    };
    ((end(near, 0), end(far, 1)), probes)
}

/// The ends over a link that holds 64 datagrams a direction, more than any case queues.
fn ends() -> (Ends, [Probe; 2]) {
    ends_over(64)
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

/// The lengths of each class's DATA datagrams: of the fixture plan, whose objects are 8,240, 15,791, 241,059 and
/// 8,076 bytes, and of the plan whose objects end at a payload's edge, 16,384, 8,193, 241,059 and 8,192 bytes.
fn data_lengths(edged: bool) -> [Vec<usize>; 4] {
    let large = [vec![8384; 29], vec![3683]].concat();
    match edged {
        false => [vec![8384, 240], vec![8384, 7791], large, vec![8268]],
        true => [vec![8384, 8384], vec![8384, 193], large, vec![8384]],
    }
}

/// The lengths of the datagrams the pinger and the responder send for one exchange of an object whose DATA
/// datagrams have the lengths `data`.
fn exchange(fill: bool, data: &[usize]) -> (Vec<usize>, Vec<usize>) {
    match fill {
        true => ([&[HEADER_LEN], data].concat(), vec![HEADER_LEN; 2]),
        false => (vec![HEADER_LEN], data.to_vec()),
    }
}

/// Over the in-memory link, with a responder turn at each clock read, for the fixture plan and for a plan whose
/// objects end at a payload's edge: the header states each class's DATA datagrams; the open part holds the
/// tape's rows at their intended sends, a key of the population as a hit and a key above it as a fill; each rate
/// part holds its section's classes in order for its second; every row is complete; and each end sent exactly
/// the datagrams of the rows' exchanges, at the lengths this file states for each class.
#[test]
fn the_pinger_times_every_part_and_both_ends_send_each_exchange_s_datagrams() {
    let edged = Plan {
        object_bytes: vec![16_336, 8145, 241_011, 8192],
        ..plan()
    };
    // A steady span of another length than the rate parts' second: the tape is read for its own span.
    let longer = Plan {
        steady_s: 3,
        ..plan()
    };
    for (plan, lengths) in [(longer, data_lengths(false)), (edged, data_lengths(true))] {
        let ((mut pinger, responder), probes) = ends();
        let responder = RefCell::new(responder);
        let clock = stepped(|_| responder.borrow_mut().answer());
        let mut out = Vec::new();
        run(&mut pinger, (&plan, &tape(), COMMIT), &clock, &mut out).unwrap();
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
            let lasted = part.end_us - part.begin_us;
            assert!(
                (1_000_000..1_050_000).contains(&lasted),
                "{} lasts saturation_s and the last rows' ends: {lasted}",
                part.name
            );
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
        let (mut pinged, mut answered) = (Vec::new(), Vec::new());
        for row in read.iter().flat_map(|part| &part.rows) {
            let (request, answer) = exchange(row.3 == "fill", &lengths[row.4]);
            pinged.extend(request);
            answered.extend(answer);
        }
        let sorted = |mut lengths: Vec<usize>| {
            lengths.sort_unstable();
            lengths
        };
        assert_eq!(
            sorted(probes[0].sent.borrow().clone()),
            sorted(pinged),
            "the pinger's datagrams"
        );
        assert_eq!(
            sorted(probes[1].sent.borrow().clone()),
            sorted(answered),
            "the responder's datagrams"
        );
    }
}

/// SPAN: with a responder that never takes a turn, each exchange is lost one second behind its send, at the turn
/// that finds it so, the open part ends once its last row is lost, and a rate part holds one lost row for each
/// exchange of its depth. The pinger sent the requests alone.
#[test]
fn an_exchange_without_its_last_datagram_is_a_row_lost_a_second_behind_its_send() {
    let ((mut pinger, responder), probes) = ends();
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
                (1_000_000..1_003_000).contains(&waited),
                "{} {row:?}",
                part.name
            );
        }
    }
    assert_eq!(
        *probes[0].sent.borrow(),
        [HEADER_LEN; 14],
        "eight, one, two, one and two requests"
    );
    assert!(probes[1].sent.borrow().is_empty());
    drop(responder);
}

/// SPAN: an exchange is lost where it is in flight a second behind its send, at the turn that finds it so, and
/// where its last datagram arrives a second or more behind the send, at that datagram; a microsecond short of
/// the second it is complete. One turn's loss scan reads 16 of the taken slots, so 20 exchanges lost together
/// end over two turns.
#[test]
fn an_exchange_ends_lost_at_a_second_and_one_turn_s_scan_reads_sixteen_slots() {
    let ((mut near, mut far), _probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8076], 32).unwrap();
    let now = Cell::new(0);
    let clock = || now.get();
    let mut answer = |sequence: u32| {
        let mut header = [0; HEADER_LEN];
        stamp(&mut header, DATA, 0, sequence, 8076);
        let datagram = Outgoing {
            peer: PeerId(0),
            header: &header,
            payload: [Payload::EMPTY; 2],
        };
        assert_eq!(far.link.send(&[datagram]), Ok(1));
    };
    assert!(pinger.start(false, 0, &clock), "a hit sent at 0");
    answer(1);
    now.set(999_999);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.rows[0].span_us, pinger.rows[0].lost),
        (999_999, false)
    );
    assert!(pinger.start(false, 0, &clock), "a hit sent at 999,999");
    answer(2);
    now.set(2_000_006);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.rows[1].span_us, pinger.rows[1].lost, pinger.live),
        (1_000_007, true, 0),
        "its one datagram arrived more than a second behind the send, and the row ends there"
    );
    for _ in 0..20 {
        assert!(pinger.start(false, 0, &clock));
    }
    assert_eq!((pinger.used, SCAN), (20, 16));
    pinger.expire(3_000_005);
    assert_eq!(pinger.live, 20, "a microsecond short of the second");
    pinger.expire(3_000_006);
    assert_eq!(pinger.live, 4, "one turn reads sixteen slots");
    pinger.expire(3_000_011);
    assert_eq!((pinger.live, pinger.free.len()), (0, SLOTS as usize));
    let spans: Vec<u32> = pinger.rows[2..].iter().map(|row| row.span_us).collect();
    let found = [vec![1_000_000; 12], vec![1_000_005; 4], vec![1_000_000; 4]];
    assert_eq!(
        spans,
        found.concat(),
        "a lost row ends at the turn that found it"
    );
    assert!(pinger.rows[2..].iter().all(|row| row.lost));
}

/// SPAN: a request the transport cannot take waits and keeps its intended send. The transport takes no datagram
/// at the first two sends, so the first row starts at the third and uses its sequence, slot and row once. A
/// start is read before the request is handed over, and an end behind the receive that returned the last
/// datagram.
#[test]
fn a_request_the_transport_cannot_take_waits_and_keeps_its_intended_send() {
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    probes[0].caps.borrow_mut().extend([0, 0]);
    let seen = RefCell::new(Vec::new());
    let clock = stepped(|_| {
        let stood = (probes[0].sent.borrow().len(), probes[0].received.get());
        seen.borrow_mut().push(stood);
        far.borrow_mut().answer();
    });
    let mut pinger = Pinger::new(&mut near, vec![8076], 4).unwrap();
    let rows = [row(0, 0, 0), row(0, 1, 0)];
    let span = pinger.open(4, &rows, &clock);
    let mut out = Vec::new();
    part(&mut out, ("open", 0), span, &pinger.rows, Some(&rows)).unwrap();
    let expected = r#"{"part":"open","depth":0,"begin_us":0}
[0,6000,8000,"hit",0,"ok"]
[0,7000,10000,"hit",0,"ok"]
{"part":"open","end_us":11000}
"#;
    assert_eq!(String::from_utf8(out).unwrap(), expected);
    assert_eq!(
        (pinger.sequence, pinger.used, pinger.free.len()),
        (2, 2, SLOTS as usize),
        "a refused send took no sequence and no slot"
    );
    assert_eq!(*probes[0].sent.borrow(), [HEADER_LEN; 2]);
    let seen = seen.borrow();
    assert_eq!(
        [seen[6], seen[7]],
        [(0, 0), (1, 0)],
        "each start is read before its request is handed over"
    );
    assert_eq!(
        [seen[8], seen[10]],
        [(2, 1), (2, 2)],
        "each end is read behind the receive of the row's datagram"
    );
}

/// EXCHANGE over a link that holds four datagrams a direction, fewer than one turn offers: a hit and a fill of
/// the large object started together move by what the transport takes, each run in order and whole. The pinger
/// sends its two requests and the fill's 30 DATA datagrams, the responder the hit's 30 DATA datagrams, the
/// fill's reply behind them and its acknowledgment.
#[test]
fn a_run_the_transport_takes_in_part_leaves_in_order_and_whole() {
    let ((mut near, far), probes) = ends_over(4);
    let far = RefCell::new(far);
    let clock = stepped(|_| far.borrow_mut().answer());
    let mut pinger = Pinger::new(&mut near, vec![241_059], 4).unwrap();
    let rows = [row(0, 0, 0), row(0, 1, 0)];
    pinger.open(1, &rows, &clock);
    let outcomes: Vec<_> = pinger.rows.iter().map(|row| (row.fill, row.lost)).collect();
    assert_eq!(outcomes, [(false, false), (true, false)]);
    let large = &data_lengths(false)[2];
    assert_eq!(
        *probes[0].sent.borrow(),
        [&[HEADER_LEN; 2], &large[..]].concat()
    );
    assert_eq!(
        *probes[1].sent.borrow(),
        [&large[..], &[HEADER_LEN; 2]].concat()
    );
}

/// A datagram of an earlier sequence, of another kind than the exchange awaits, of another slot or of no slot
/// moves no exchange: a hit of two DATA datagrams stays in flight through all four and ends at the receive that
/// returns its second own datagram.
#[test]
fn a_datagram_of_another_sequence_kind_or_slot_moves_no_exchange() {
    let ((mut near, mut far), _probes) = ends();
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

/// The responder acknowledges a fill once it has received the object's DATA datagrams of the fill's own
/// sequence: DATA datagrams of an earlier sequence on the slot count for nothing.
#[test]
fn the_responder_counts_the_data_datagrams_of_the_fill_s_own_sequence() {
    let ((mut near, mut far), probes) = ends();
    let mut send = |kind: u8, sequence: u32| {
        let mut header = [0; HEADER_LEN];
        stamp(&mut header, kind, 0, sequence, 8240);
        let datagram = Outgoing {
            peer: PeerId(0),
            header: &header,
            payload: [Payload::EMPTY; 2],
        };
        assert_eq!(near.link.send(&[datagram]), Ok(1));
    };
    send(FILL, 2);
    far.answer();
    assert_eq!(*probes[1].sent.borrow(), [HEADER_LEN], "the reply");
    send(DATA, 1);
    send(DATA, 1);
    far.answer();
    assert_eq!(
        probes[1].sent.borrow().len(),
        1,
        "two datagrams of a fill before"
    );
    send(DATA, 2);
    far.answer();
    assert_eq!(probes[1].sent.borrow().len(), 1, "one of its two datagrams");
    send(DATA, 2);
    far.answer();
    assert_eq!(
        *probes[1].sent.borrow(),
        [HEADER_LEN; 2],
        "the acknowledgment"
    );
}

/// The run refuses, before any datagram and any line, a class whose object is empty, above `u32` bytes or
/// longer than one stripe, and a tape with an empty section or a row of no class of the plan.
#[test]
fn the_run_refuses_an_object_of_no_datagram_and_a_tape_of_another_plan() {
    let ((mut pinger, _responder), probes) = ends();
    let sized = |object_bytes: Vec<u64>, metadata_bytes: Vec<u64>| Plan {
        object_bytes,
        metadata_bytes,
        ..plan()
    };
    let unloaded = Tape {
        load: Vec::new(),
        ..tape()
    };
    let class = "the tape holds an empty section or a row of no class of the plan";
    let object = "a class's object is empty or above u32 bytes";
    let stripe = "a class's object takes more than the 64 DATA datagrams of one stripe";
    for (plan, tape, reason) in [
        (sized(vec![524_289, 1, 1, 1], vec![0; 4]), tape(), stripe),
        (
            sized(vec![524_288, 1, 1, 1], vec![1, 0, 0, 0]),
            tape(),
            stripe,
        ),
        (sized(vec![0, 1, 1, 1], vec![0; 4]), tape(), object),
        (
            sized(vec![u64::from(u32::MAX), 1, 1, 1], vec![1; 4]),
            tape(),
            object,
        ),
        (sized(vec![u64::MAX, 1, 1, 1], vec![1; 4]), tape(), object),
        (sized(vec![8192], vec![48]), tape(), class),
        (plan(), unloaded, class),
    ] {
        let mut out = Vec::new();
        let refused = run(
            &mut pinger,
            (&plan, &tape, COMMIT),
            &stepped(|_| {}),
            &mut out,
        );
        assert_eq!(refused.unwrap_err(), reason);
        assert!(out.is_empty() && probes[0].sent.borrow().is_empty());
    }
    let most = sized(vec![524_288 - 48, 1, 1, 1], vec![48, 0, 0, 0]);
    assert_eq!(totals(&most, &tape()), Ok(vec![524_288, 1, 1, 1]));
    assert_eq!((datagrams(524_288), STRIPE), (64, 64), "one stripe whole");
}

/// FLOW: an exchange takes the lowest free slot, so the exchanges in flight stand on the lowest slots whatever
/// the order in which earlier ones ended, and a request carries its slot where the transport reads a wire slot.
#[test]
fn an_exchange_takes_the_lowest_free_slot() {
    let ((mut near, mut far), _probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8076], 16).unwrap();
    let clock = stepped(|_| {});
    for _ in 0..5 {
        assert!(pinger.start(false, 0, &clock));
    }
    let mut answer = |slot: u32| {
        let mut header = [0; HEADER_LEN];
        stamp(&mut header, DATA, slot, slot + 1, 8076);
        let datagram = Outgoing {
            peer: PeerId(0),
            header: &header,
            payload: [Payload::EMPTY; 2],
        };
        assert_eq!(far.link.send(&[datagram]), Ok(1));
    };
    answer(1);
    answer(3);
    pinger.receive(&clock);
    let flying = |pinger: &Pinger<'_, '_, '_, _>| -> Vec<u32> {
        let held = |slot: &u32| pinger.end.slots[*slot as usize].awaits != 0;
        (0..SLOTS).filter(held).collect()
    };
    assert_eq!(
        flying(&pinger),
        [0, 2, 4],
        "the hits of slots 1 and 3 ended"
    );
    assert!(pinger.start(false, 0, &clock));
    assert_eq!(
        flying(&pinger),
        [0, 1, 2, 4],
        "slot 1, though slot 3 ended last"
    );
    assert_eq!(
        pinger.end.slots[1].header[REQUEST_AT..REQUEST_AT + 2],
        [0, 1]
    );
    assert!(pinger.start(false, 0, &clock));
    assert_eq!((flying(&pinger), pinger.used), (vec![0, 1, 2, 3, 4], 5));
}

/// FLOW: each part counts its taken slots anew, so a rate part at depth 1 behind an open part that held five
/// exchanges in flight runs on slot 0 alone, and one at depth 2 on the slots 0 and 1.
#[test]
fn a_rate_part_runs_on_the_slots_below_its_depth_whatever_ran_before() {
    let ((mut near, far), _probes) = ends();
    let far = RefCell::new(far);
    let clock = stepped(|_| far.borrow_mut().answer());
    let mut pinger = Pinger::new(&mut near, vec![8076], 64).unwrap();
    pinger.open(5, &[row(0, 0, 0); 5], &clock);
    assert_eq!(
        (pinger.used, pinger.rows.len()),
        (5, 5),
        "five hits sent together"
    );
    let section = [row(0, 0, 0)];
    for depth in [1, 2] {
        pinger.closed(&section, false, depth, 20_000, &clock);
        assert_eq!(pinger.used as usize, depth, "depth {depth}");
        assert!(pinger.rows.len() > depth && pinger.rows.iter().all(|row| !row.lost));
    }
}

/// The samples path is refused where it is relative, where its directory is one others can write, at that
/// directory, and where it holds an entry; a free name in a private directory is taken.
#[test]
fn the_samples_path_is_absolute_in_a_private_directory_and_holds_no_entry() {
    use std::os::unix::fs::PermissionsExt;
    let relative = placed(std::path::Path::new("wire.samples"));
    assert_eq!(
        relative.unwrap_err(),
        "KESTRIKE_RAW_SAMPLES is no absolute path"
    );
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "raw-wire-placed", 0o700);
    let held = dir.join("held.samples");
    std::fs::write(&held, "kept").unwrap();
    assert!(placed(&held).is_err(), "a path that holds an entry");
    // SAFETY: reads the effective user ID.
    let private = crate::bind::private_state_dir(&dir, unsafe { libc::geteuid() });
    if private.is_ok() {
        // Where the temporary directory is private, the path's own checks are reached.
        assert_eq!(placed(&dir.join("free.samples")), Ok(()));
        let entry = "KESTRIKE_RAW_SAMPLES names a path that holds an entry";
        assert_eq!(placed(&held).unwrap_err(), entry);
    }
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    let refused = placed(&dir.join("wire.samples")).unwrap_err();
    let shared = format!(
        "KESTRIKE_RAW_SAMPLES lies under {dir:?}, which is unread or another user can write"
    );
    assert_eq!(refused, shared);
    std::fs::remove_dir_all(&dir).unwrap();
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

/// The `use` items of `text` that open with `crate` or `super`, at any depth, each with its whitespace dropped.
fn crate_uses(text: &str) -> Vec<String> {
    let (mut items, mut item) = (Vec::new(), String::new());
    for line in text.lines() {
        let begun = line.trim_start();
        let opens = begun.starts_with("use crate::") || begun.starts_with("use super::");
        if item.is_empty() && !opens {
            continue;
        }
        item.extend(line.split_whitespace());
        if line.ends_with(';') {
            items.push(std::mem::take(&mut item).replace(",}", "}"));
        }
    }
    items
}

/// RAW-NO-CACHE: the cases' file reaches the crate through its `use` items alone, which name the port cases'
/// bring-up and teardown with what its macro expands to, the private-directory check, the transport's datagram
/// and packet types, the fragment length, the serving time and the arena's buffer: no type of the cache's
/// volume, storage, owner, client or session and no frame check reads or writes a raw datagram.
#[test]
fn the_cases_file_names_no_type_of_the_cache() {
    let text = include_str!("raw_wire.rs");
    let named = "use super::{over, release, route};
use crate::bind::{Host, private_state_dir};
use crate::native::{ArenaRegistration, DmaPolicy, PacketMempool, attach_port, start_port};
use crate::net::REQUEST_AT;
use crate::net::datagram::{Datagrams, HEADER_LEN, Outgoing, Payload, PeerId, Received};
use crate::net::ena_hardware_tests::{BATCH, CLIENT_PORT, OWNER_PORT, RECEIVE, RESERVE, Unexpected, arena, check_page_edges, check_report, dataplane, environment, finish, mappings, peer, teardown};
use crate::net::geometry::FRAGMENT_LEN;
use crate::net::packet::{PacketLease, PacketPool};
use crate::net::serving::Serving;
use crate::storage::{Buffer, EngineBudget, PoolKind};
";
    assert_eq!(crate_uses(text), crate_uses(named));
    // An item of the file's top level opens its line; an indented `use` is read as code.
    let code = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("//") && !line.starts_with("use "));
    for line in code {
        let reaches = ["crate::", "super::", "::*"];
        assert!(
            !reaches.iter().any(|path| line.contains(path)),
            "raw_wire.rs reaches the crate outside its use items: {line}"
        );
    }
    for word in [
        "Volume", "Storage", "Owner", "Client", "Session", "frame::", "decode",
    ] {
        assert!(!text.contains(word), "raw_wire.rs names {word}");
    }
    assert!(text.contains("link.send") && text.contains("link.receive"));
}
