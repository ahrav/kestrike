//! The ordinary-lane cases of the raw wire cases: the plan and tape readers, the datagram counts, the header's
//! fields, the row writer, and a pinger and a responder run against each other over the in-memory link.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use super::super::super::link::{LinkEnd, link};
use super::super::super::owner_tests::pool;
use super::{
    ACK, DATA, End, FILL, HIT, LOST_US, PART_ROWS, PATIENCE_US, PINGER_AT, PLACE, PLAN, Pinger,
    Plan, READY, REPLY, Request, SCAN, SLOTS, STRIPE, Stamp, Stamped, Tape, created, datagrams,
    names_a_commit, observe, part, part_rows, pinger_word, placed, reserved, room, run, stamp,
    stamped, totals, unrecovered, vacant,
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
/// The SHA-256 of [`PLAN_TEXT`].
const PLAN_SHA256: &str = "e2771978a7d91a5909b8013f2eeda99e77858f5bd1736a5f5c7d5076721886b5";
/// The SHA-256 of [`TAPE_TEXT`].
const TAPE_SHA256: &str = "c63a6f01c8f64a43a8226291a541e6acb76567104b5ad7a9e98eda0b44177c3f";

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
    assert_eq!(
        Plan::read(&PLAN_TEXT.replace("concurrency 2", "concurrency 1025")).unwrap_err(),
        "the plan's concurrency is above the 1024 slots of the raw wire"
    );
    for (from, to) in [
        ("volume_gib 1", "volume_gib one"),
        ("concurrency 2", "concurrency 0"),
        ("concurrency 2", "concurrency 1025"),
        ("steady_s 1", "steady_s 1 1"),
        ("steady_s 1", "steady_s 0"),
        ("saturation_s 1", "saturation_s 86401"),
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
    // A duration is 1 to 86,400 seconds, the range of the workload's form, and a plan outside it names its line.
    let day = PLAN_TEXT.replace("steady_s 1", "steady_s 86400");
    let day = Plan::read(&day.replace("saturation_s 1", "saturation_s 86400")).unwrap();
    assert_eq!((day.steady_s, day.saturation_s), (86_400, 86_400));
    for (from, to, name) in [
        ("steady_s 1", "steady_s 0", "steady_s"),
        ("steady_s 1", "steady_s 86401", "steady_s"),
        ("saturation_s 1", "saturation_s 0", "saturation_s"),
        ("saturation_s 1", "saturation_s 86401", "saturation_s"),
        (
            "saturation_s 1",
            "saturation_s 18446744073709551615",
            "saturation_s",
        ),
    ] {
        assert_eq!(
            Plan::read(&PLAN_TEXT.replace(from, to)).unwrap_err(),
            format!("the plan's {name} is outside 1 to 86400 seconds")
        );
    }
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
        // A row of another form than its section's: a member short or over, another last member, another
        // operation, an offset of the other form, and a number in more than digits.
        ("[125000,\"get\",4,3,1]", "[125000,\"get\",4,3]"),
        ("[125000,\"get\",4,3,1]", "[125000,\"get\",4,3,1,1]"),
        ("[125000,\"get\",4,3,1]", "[125000,\"get\",4,3,2]"),
        ("[125000,\"get\",4,3,1]", "[125000,\"fill\",4,3,1]"),
        ("[125000,\"get\",4,3,1]", "[null,\"get\",4,3,1]"),
        ("[125000,\"get\",4,3,1]", "[+125000,\"get\",4,3,1]"),
        ("[125000,\"get\",4,3,1]", "[125000,\"get\",four,3,1]"),
        ("[null,\"fill\",1,1,1]", "[null,\"get\",1,1,1]"),
        ("[null,\"fill\",1,1,1]", "[0,\"fill\",1,1,1]"),
        ("[null,\"get\",3,0,1]", "[null,\"fill\",3,0,1]"),
        ("[null,\"get\",3,0,1]", "[7,\"get\",3,0,1]"),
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
    let read = Stamped {
        kind: FILL,
        slot: 1023,
        sequence: 0x0102_0304,
        total: 241_059,
        place: 0,
        pinger: 0,
    };
    assert_eq!(stamped(&header), Some(read));
    assert_eq!(
        header[16..30],
        [0xff, 3, 0, 0, 4, 3, 2, 1, 0xa3, 0xad, 3, 0, FILL, 0]
    );
    assert_eq!(PLACE, 29, "a DATA datagram's place stands behind the kind");
    header[PLACE] = 63;
    assert_eq!(stamped(&header), Some(Stamped { place: 63, ..read }));
    header[PLACE] = 0;
    // A pinger's header holds its word in the eight bytes at 32, outside the bytes the transport reads.
    let word = [0xd4, 0xc3, 0xb2, 0xa1, 0x08, 0x07, 0x06, 0x05];
    header[PINGER_AT..PINGER_AT + 8].copy_from_slice(&word);
    let named = Stamped {
        pinger: 0x0506_0708_a1b2_c3d4,
        ..read
    };
    assert_eq!((stamped(&header), PINGER_AT), (Some(named), 32));
    stamp(&mut header, FILL, 1023, 0x0102_0304, 241_059);
    assert_eq!(stamped(&header), Some(named), "a stamp keeps the word");
    header[PINGER_AT..PINGER_AT + 8].fill(0);
    assert_eq!(header[56..58], [3, 0xff], "slot 1,023 in the wire's order");
    let rest = header[..16].iter().chain(&header[30..56]);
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
    assert_eq!(stamped(&longer), Some(read));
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

/// What a case reads and sets of one end's transport: the length of each datagram the transport took, with its
/// kind, the wire slot the transport reads and its place; the datagrams it returned to its end; the most
/// datagrams each of its next sends takes, all of them once the queue is empty;
/// and the state of an uncertain post: `1` makes the next send take nothing and leave the transport
/// failing every send (`2`) until its next reclaim.
#[derive(Clone, Default)]
struct Probe {
    sent: Rc<RefCell<Vec<usize>>>,
    stamps: Rc<RefCell<Vec<(u8, u16, u8)>>>,
    received: Rc<Cell<usize>>,
    caps: Rc<RefCell<VecDeque<usize>>>,
    uncertain: Rc<Cell<u8>>,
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
        if self.probe.uncertain.get() == 2 {
            self.probe.uncertain.set(0);
        }
        self.under.reclaim();
    }

    /// FLOW and PREPARED hold for every datagram an end hands over: the wire slot the transport reads is the
    /// raw header's slot, and a payload is one retained range of the arena, which the device reads in place.
    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        match self.probe.uncertain.get() {
            0 => {}
            1 => {
                self.probe.uncertain.set(2);
                return Ok(0);
            }
            _ => return Err(DatagramError::Failed { code: Some(5) }),
        }
        let cap = self.probe.caps.borrow_mut().pop_front();
        let offered = batch.len().min(cap.unwrap_or(usize::MAX));
        if offered == 0 {
            return Ok(0);
        }
        let taken = self.under.send(&batch[..offered])?;
        for datagram in &batch[..taken] {
            let read = stamped(datagram.header).expect("a raw header");
            let wire = [datagram.header[REQUEST_AT], datagram.header[REQUEST_AT + 1]];
            let wire = u16::from_be_bytes(wire);
            assert_eq!(u32::from(wire), read.slot, "the wire slot is the raw slot");
            let retained = matches!(datagram.payload[0], Payload::Retained(_));
            let whole = datagram.len() > HEADER_LEN;
            assert_eq!(retained, whole, "a payload is a retained range");
            assert!(datagram.payload[1].is_empty(), "in one piece");
            self.probe.sent.borrow_mut().push(datagram.len());
            let stamps = (read.kind, wire, read.place);
            self.probe.stamps.borrow_mut().push(stamps);
        }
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

/// Hands `end`'s transport one datagram of `kind` on `slot` under `sequence`, of an object of `total` bytes: a
/// header alone, or as the DATA datagram of `place` the header and its place's payload.
fn bare<'a>(
    end: &mut End<'_, 'a, impl Datagrams<'a>>,
    of: (u8, u32, u32),
    (total, place): (u32, u8),
) {
    let before = u32::from(place) * 8192;
    let payload = match of.0 {
        DATA => total.saturating_sub(before).min(8192) as usize,
        _ => 0,
    };
    sized(end, of, (total, place), payload);
}

/// Hands `end`'s transport one datagram of `kind` on `slot` under `sequence`, of an object of `total` bytes and
/// of `place`, with the first `payload` bytes of the end's source behind its header.
fn sized<'a>(
    end: &mut End<'_, 'a, impl Datagrams<'a>>,
    (kind, slot, sequence): (u8, u32, u32),
    (total, place): (u32, u8),
    payload: usize,
) {
    let mut header = [0; HEADER_LEN];
    stamp(&mut header, kind, slot, sequence, total);
    header[PLACE] = place;
    let mut datagram = Outgoing {
        peer: PeerId(0),
        header: &header,
        payload: [Payload::EMPTY; 2],
    };
    if payload > 0 {
        let range = end.source.source(0..payload);
        datagram.payload[0] = Payload::Retained(range.expect("the source holds the payload"));
    }
    assert_eq!(end.link.send(&[datagram]), Ok(1));
}

/// The storage of `rows` rows of a part, each touched.
fn storage(rows: usize) -> Vec<Stamp> {
    vec![Stamp::default(); rows]
}

/// A clock that reads one millisecond further at each read and runs `turn` ahead of the read.
fn stepped(turn: impl Fn(u64)) -> impl Fn() -> u64 {
    let now = Cell::new(0);
    move || {
        turn(now.get());
        now.replace(now.get() + 1000)
    }
}

/// One part of a samples text: its depth, begin and end, the end `None` until its closing line, and each row as
/// written.
struct Part {
    name: String,
    depth: u64,
    begin_us: u64,
    end_us: Option<u64>,
    rows: Vec<(u64, u64, u64, String, usize, String)>,
}

impl Part {
    /// The part's end.
    fn ended(&self) -> u64 {
        self.end_us.expect("a closed part")
    }
}

/// Reads the parts behind the header of `text` and checks each part's and each row's order in time, and that
/// each part closes once, before the next one opens and before the text ends.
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
                (6, None),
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
            let closed = parts.last().is_none_or(|before| before.ended() <= begin_us);
            assert!(closed, "a part opens behind the close of the one before");
            parts.push(Part {
                name: word(&value["part"]),
                depth: number(&value["depth"]),
                begin_us,
                end_us: None,
                rows: Vec::new(),
            });
        } else {
            let open = parts.last_mut().unwrap();
            let closed = open.end_us.replace(number(&value["end_us"]));
            assert_eq!(closed, None, "{} closes once", open.name);
            assert_eq!(word(&value["part"]), open.name);
            assert!(
                open.rows.iter().all(|row| row.2 <= open.ended()),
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
    assert!(parts[4].end_us.is_some(), "the last part closes");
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
    // The plan whose objects end at a payload's edge, and one with a steady span of another length than the rate
    // parts' second, for which the tape is read for its own span. Each is read from its text and carries that
    // text's digest.
    let sizes = (
        "object_bytes 8192 15743 241011 8076",
        "object_bytes 16336 8145 241011 8192",
    );
    let edged = Plan::read(&PLAN_TEXT.replace(sizes.0, sizes.1)).unwrap();
    let longer = Plan::read(&PLAN_TEXT.replace("steady_s 1", "steady_s 3")).unwrap();
    let digests = (
        "bcab410d88174097379bb17f80ad35c99b85eb23f83dbe03211be6b468860cf5",
        "0496985ecac84e6a8d52b2ab81e83721624c3151e74a03b63500f0c00aeefbd1",
    );
    for (plan, lengths, digest) in [
        (longer, data_lengths(false), digests.0),
        (edged, data_lengths(true), digests.1),
    ] {
        let ((mut pinger, responder), probes) = ends();
        let responder = RefCell::new(responder);
        let clock = stepped(|_| responder.borrow_mut().answer());
        let mut out = Vec::new();
        let rows = reserved(&plan, &tape()).unwrap();
        run(
            &mut pinger,
            (&plan, &tape(), COMMIT),
            rows,
            &clock,
            &mut out,
        )
        .unwrap();
        let text = String::from_utf8(out).unwrap();
        let header = format!(
            "{{\"raw\":\"wire\",{MEMBERS},\"built_from\":\"{COMMIT}\",\"facts\":{{\"data_datagrams\":[2,2,30,1],\"plan_sha256\":\"{digest}\",\"tape_sha256\":\"{TAPE_SHA256}\"}}}}"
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
            let lasted = part.ended() - part.begin_us;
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
            // The loop refills its depth: row `n` starts on the turn behind the end that left fewer than the
            // depth in flight, the end of rank `n - depth` among the rows before it, at most three clock reads
            // behind that end. A loop that waits for its whole depth to end starts later.
            let depth = part.depth as usize;
            for n in depth..part.rows.len() {
                let mut ends: Vec<u64> = part.rows[..n].iter().map(|row| row.2).collect();
                ends.sort_unstable();
                let (freed, start) = (ends[n - depth], part.rows[n].1);
                assert!(
                    freed < start && start <= freed + 3000,
                    "{} row {n} starts at {start}, behind the end at {freed}",
                    part.name
                );
            }
        }
        // FLOW: the responder answers a request of slot 1 under that slot, so each kind of answer leaves from
        // the port of its request's slot.
        for kind in [DATA, REPLY, ACK] {
            let answers = probes[1].stamps.borrow();
            let from_one = answers.iter().any(|sent| (sent.0, sent.1) == (kind, 1));
            assert!(from_one, "an answer of kind {kind} on slot 1");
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
        reserved(&plan(), &tape()).unwrap(),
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
/// the second it is complete, and at the second itself it is lost. One turn's loss scan reads 16 of the taken
/// slots, so 20 exchanges lost together end over two turns.
#[test]
fn an_exchange_ends_lost_at_a_second_and_one_turn_s_scan_reads_sixteen_slots() {
    let ((mut near, mut far), _probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(32));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a hit sent at 0");
    bare(&mut far, (DATA, 0, 1), (8076, 0));
    now.set(999_999);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.rows[0].span_us, pinger.rows[0].lost),
        (999_999, false)
    );
    assert!(pinger.start(false, 0, &clock), "a hit sent at 999,999");
    bare(&mut far, (DATA, 0, 2), (8076, 0));
    now.set(2_000_006);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.rows[1].span_us, pinger.rows[1].lost, pinger.live),
        (1_000_007, true, 0),
        "its one datagram arrived more than a second behind the send, and the row ends there"
    );
    assert!(pinger.start(false, 0, &clock), "a hit sent at 2,000,006");
    bare(&mut far, (DATA, 0, 3), (8076, 0));
    now.set(3_000_006);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.rows[2].span_us, pinger.rows[2].lost, pinger.live),
        (1_000_000, true, 0),
        "its one datagram arrived at the second"
    );
    assert_eq!(LOST_US, 1_000_000);
    for _ in 0..20 {
        assert!(pinger.start(false, 0, &clock));
    }
    assert_eq!((pinger.used, SCAN), (20, 16));
    pinger.expire(4_000_005);
    assert_eq!(pinger.live, 20, "a microsecond short of the second");
    pinger.expire(4_000_006);
    assert_eq!(pinger.live, 4, "one turn reads sixteen slots");
    pinger.expire(4_000_011);
    assert_eq!((pinger.live, pinger.free.len()), (0, SLOTS as usize));
    let spans: Vec<u32> = pinger.rows[3..].iter().map(|row| row.span_us).collect();
    let found = [vec![1_000_000; 12], vec![1_000_005; 4], vec![1_000_000; 4]];
    assert_eq!(
        spans,
        found.concat(),
        "a lost row ends at the turn that found it"
    );
    assert!(pinger.rows[3..].iter().all(|row| row.lost));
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
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(4));
    let rows = [row(0, 0, 0), row(0, 1, 0)];
    let span = pinger.open(4, &rows, &clock).unwrap();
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
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(4));
    let rows = [row(0, 0, 0), row(0, 1, 0)];
    pinger.open(1, &rows, &clock).unwrap();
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
    // A run the transport takes in part goes on at the place of its first datagram not yet taken.
    for probe in &probes {
        let stamps = probe.stamps.borrow();
        let places = stamps.iter().filter(|sent| sent.0 == DATA);
        let places: Vec<u8> = places.map(|sent| sent.2).collect();
        assert_eq!(places, (0..30).collect::<Vec<u8>>());
        assert!(stamps.iter().all(|sent| sent.0 == DATA || sent.2 == 0));
    }
}

/// A datagram of an earlier sequence, of another kind than the exchange awaits, of another slot or of no slot
/// moves no exchange: a hit of two DATA datagrams stays in flight through all four and ends at the receive that
/// returns its second own datagram.
#[test]
fn a_datagram_of_another_sequence_kind_or_slot_moves_no_exchange() {
    let ((mut near, mut far), _probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8240], storage(4));
    let clock = stepped(|_| {});
    assert!(
        pinger.start(false, 0, &clock),
        "a hit from slot 0 under sequence 1"
    );
    for of in [(DATA, 0, 0), (ACK, 0, 1), (DATA, 1, 1), (DATA, SLOTS, 1)] {
        bare(&mut far, of, (8240, 0));
    }
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.rows[0].span_us),
        (1, 0),
        "the hit is in flight"
    );
    bare(&mut far, (DATA, 0, 1), (8240, 0));
    pinger.receive(&clock);
    assert_eq!(pinger.live, 1, "one of its two datagrams");
    bare(&mut far, (DATA, 0, 1), (8240, 1));
    bare(&mut far, (DATA, 0, 1), (8240, 1));
    pinger.receive(&clock);
    assert_eq!((pinger.live, pinger.free.len()), (0, SLOTS as usize));
    assert_eq!(
        pinger.rows[0].span_us, 3000,
        "the third clock read behind the send"
    );
    assert!(!pinger.rows[0].lost);
}

/// EXCHANGE: an end counts each DATA datagram of an object once, by its place. A hit whose first DATA datagram
/// arrives twice, or under a place past its object's, is in flight until its last one arrives, in any order,
/// and without it the row is lost. The responder acknowledges a fill by the same count.
#[test]
fn a_doubled_data_datagram_counts_once_on_both_ends() {
    let ((mut near, mut far), _probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![16_384 + 48], storage(4));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a hit of three datagrams");
    for place in [0, 0, 3, 64, 255] {
        bare(&mut far, (DATA, 0, 1), (16_432, place));
    }
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.end.slots[0].awaited),
        (1, 2),
        "the first datagram twice and three of no place of the object"
    );
    bare(&mut far, (DATA, 0, 1), (16_432, 2));
    bare(&mut far, (DATA, 0, 1), (16_432, 2));
    now.set(700);
    pinger.receive(&clock);
    assert_eq!(pinger.live, 1, "the last datagram ahead of the second one");
    bare(&mut far, (DATA, 0, 1), (16_432, 1));
    now.set(900);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.rows[0].span_us, pinger.rows[0].lost),
        (0, 900, false),
        "whole at the datagram that arrived last"
    );
    assert!(pinger.start(false, 0, &clock), "a second hit");
    for place in [0, 0, 1, 1] {
        bare(&mut far, (DATA, 0, 2), (16_432, place));
    }
    pinger.receive(&clock);
    pinger.expire(900 + LOST_US);
    assert_eq!(
        (pinger.rows[1].span_us, pinger.rows[1].lost),
        (1_000_000, true),
        "four datagrams of a hit of three, and no last one"
    );
    drop(pinger);
    // The responder: the fill's first DATA datagram twice is one of three, and the acknowledgment leaves at
    // the third place.
    let ((mut near, mut far), probes) = ends();
    bare(&mut near, (FILL, 5, 9), (16_432, 0));
    far.answer();
    for place in [0, 0, 2, 2] {
        bare(&mut near, (DATA, 5, 9), (16_432, place));
    }
    far.answer();
    assert_eq!(*probes[1].sent.borrow(), [HEADER_LEN], "the reply alone");
    bare(&mut near, (DATA, 5, 9), (16_432, 1));
    far.answer();
    let answers: Vec<_> = probes[1].stamps.borrow().clone();
    assert_eq!(answers, [(REPLY, 5, 0), (ACK, 5, 0)]);
}

/// EXCHANGE: a datagram counts at its own length alone. A DATA datagram of its header alone, or a byte short of
/// or over its place's payload, and a reply or an acknowledgment longer than a header, move no exchange on
/// either end; the same datagrams at their lengths end the hit, move the fill on and bring it its
/// acknowledgment.
#[test]
fn a_datagram_of_another_length_than_its_place_s_counts_for_nothing() {
    let ((mut near, mut far), _probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![8240], storage(4));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(
        pinger.start(false, 0, &clock),
        "a hit of 8,192 and 48 bytes"
    );
    for (place, payload) in [(0, 0), (0, 8191), (1, 0), (1, 47), (1, 49), (1, 8192)] {
        sized(&mut far, (DATA, 0, 1), (8240, place), payload);
    }
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.end.slots[0].awaited),
        (1, 2),
        "six datagrams of its places at other lengths"
    );
    bare(&mut far, (DATA, 0, 1), (8240, 0));
    bare(&mut far, (DATA, 0, 1), (8240, 1));
    pinger.receive(&clock);
    assert_eq!((pinger.live, pinger.rows[0].lost), (0, false));
    assert!(pinger.start(true, 0, &clock), "a fill");
    sized(&mut far, (REPLY, 0, 2), (8240, 0), 1);
    pinger.receive(&clock);
    assert_eq!(pinger.end.slots[0].awaits, REPLY, "a reply of 193 bytes");
    bare(&mut far, (REPLY, 0, 2), (8240, 0));
    pinger.receive(&clock);
    assert_eq!(pinger.end.slots[0].awaits, ACK);
    sized(&mut far, (ACK, 0, 2), (8240, 0), 1);
    pinger.receive(&clock);
    assert_eq!(pinger.live, 1, "an acknowledgment of 193 bytes");
    bare(&mut far, (ACK, 0, 2), (8240, 0));
    pinger.receive(&clock);
    assert_eq!((pinger.live, pinger.rows[1].lost), (0, false));
    drop(pinger);
    // The responder: a fill's DATA datagrams at other lengths bring no acknowledgment, and at theirs one.
    let ((mut near, mut far), probes) = ends();
    bare(&mut near, (FILL, 5, 9), (8240, 0));
    far.answer();
    for (place, payload) in [(0, 0), (0, 8191), (1, 47), (1, 49)] {
        sized(&mut near, (DATA, 5, 9), (8240, place), payload);
    }
    far.answer();
    assert_eq!(*probes[1].sent.borrow(), [HEADER_LEN], "the reply alone");
    bare(&mut near, (DATA, 5, 9), (8240, 0));
    bare(&mut near, (DATA, 5, 9), (8240, 1));
    far.answer();
    let answers: Vec<_> = probes[1].stamps.borrow().clone();
    assert_eq!(answers, [(REPLY, 5, 0), (ACK, 5, 0)]);
}

/// The responder acknowledges a fill once it has received the object's DATA datagrams of the fill's own
/// sequence: DATA datagrams of an earlier sequence on the slot count for nothing.
#[test]
fn the_responder_counts_the_data_datagrams_of_the_fill_s_own_sequence() {
    let ((mut near, mut far), probes) = ends();
    bare(&mut near, (FILL, 0, 2), (8240, 0));
    far.answer();
    assert_eq!(*probes[1].sent.borrow(), [HEADER_LEN], "the reply");
    bare(&mut near, (DATA, 0, 1), (8240, 0));
    bare(&mut near, (DATA, 0, 1), (8240, 1));
    far.answer();
    assert_eq!(
        probes[1].sent.borrow().len(),
        1,
        "two datagrams of a fill before"
    );
    bare(&mut near, (DATA, 0, 2), (8240, 0));
    far.answer();
    assert_eq!(probes[1].sent.borrow().len(), 1, "one of its two datagrams");
    bare(&mut near, (DATA, 0, 2), (8240, 1));
    far.answer();
    assert_eq!(
        *probes[1].sent.borrow(),
        [HEADER_LEN; 2],
        "the acknowledgment"
    );
}

/// EXCHANGE: the responder holds one exchange a slot. A second copy of the request it serves moves nothing: a
/// fill's request doubled between its DATA datagrams gets one reply and one acknowledgment, and a hit's request
/// doubled while its DATA datagrams leave sends them once. A request of another sequence replaces the slot's
/// run, also one sent in part. A request of no DATA datagram, or of more than one stripe, is dropped.
#[test]
fn the_responder_serves_a_doubled_request_once_and_drops_an_object_outside_one_stripe() {
    let ((mut near, mut far), probes) = ends_over(4);
    let sent = || std::mem::take(&mut *probes[1].stamps.borrow_mut());
    let mut into = [const { None }; 8];
    let mut meta = [Received::default(); 8];
    let mut drain = |near: &mut End<'static, 'static, Counted<_>>| {
        near.link.receive(near.pool, &mut into, &mut meta).unwrap()
    };
    bare(&mut near, (FILL, 0, 5), (8240, 0));
    far.answer();
    bare(&mut near, (DATA, 0, 5), (8240, 0));
    bare(&mut near, (FILL, 0, 5), (8240, 0));
    bare(&mut near, (DATA, 0, 5), (8240, 1));
    far.answer();
    assert_eq!(
        sent(),
        [(REPLY, 0, 0), (ACK, 0, 0)],
        "one reply, one acknowledgment"
    );
    assert_eq!(drain(&mut near), 2);
    // A hit of 30 DATA datagrams over a link that takes four a turn, its request doubled behind the first four.
    bare(&mut near, (HIT, 1, 6), (241_059, 0));
    far.answer();
    bare(&mut near, (HIT, 1, 6), (241_059, 0));
    far.answer();
    assert_eq!(sent().len(), 4, "the link held the first four");
    assert_eq!(drain(&mut near), 4);
    far.answer();
    let places: Vec<u8> = sent().iter().map(|sent| sent.2).collect();
    assert_eq!(places, [4, 5, 6, 7], "the run went on where it stood");
    // A request of another sequence replaces the run that stands at place 8.
    assert_eq!(drain(&mut near), 4);
    bare(&mut near, (HIT, 1, 7), (8240, 0));
    far.answer();
    assert_eq!(sent(), [(DATA, 1, 0), (DATA, 1, 1)]);
    assert!(far.sending.is_empty() && !far.slots[1].queued);
    assert_eq!(drain(&mut near), 2);
    for total in [0, 64 * 8192 + 1, u32::MAX] {
        bare(&mut near, (HIT, 2, 8), (total, 0));
        bare(&mut near, (FILL, 3, 9), (total, 0));
        far.answer();
    }
    assert!(sent().is_empty() && far.sending.is_empty());
    assert_eq!((far.slots[2].sequence, far.slots[3].awaits), (0, 0));
    // A request of no slot and a datagram one byte short of a header get no answer.
    bare(&mut near, (HIT, SLOTS, 9), (8240, 0));
    let short = Outgoing {
        peer: PeerId(0),
        header: &[0; HEADER_LEN - 1],
        payload: [Payload::EMPTY; 2],
    };
    assert_eq!(near.link.under.send(&[short]), Ok(1));
    far.answer();
    assert!(sent().is_empty() && far.sending.is_empty());
    bare(&mut near, (HIT, 2, 8), (64 * 8192, 0));
    far.answer();
    assert_eq!(
        (far.slots[2].out, sent().len()),
        (60, 4),
        "one stripe whole"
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
    let unopened = Tape {
        open: Vec::new(),
        ..tape()
    };
    let unsaturated = Tape {
        saturation: Vec::new(),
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
        (plan(), unopened, class),
        (plan(), unsaturated, class),
    ] {
        let mut out = Vec::new();
        let refused = run(
            &mut pinger,
            (&plan, &tape, COMMIT),
            storage(8),
            &stepped(|_| {}),
            &mut out,
        );
        assert_eq!(refused.unwrap_err(), reason);
        assert_eq!(reserved(&plan, &tape).unwrap_err(), reason);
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
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(16));
    let clock = stepped(|_| {});
    for _ in 0..5 {
        assert!(pinger.start(false, 0, &clock));
    }
    let mut answer = |slot: u32| bare(&mut far, (DATA, slot, slot + 1), (8076, 0));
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
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(64));
    pinger.open(5, &[row(0, 0, 0); 5], &clock).unwrap();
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
/// directory, and where it holds an entry; a free name in a private directory is taken. The directory stands
/// under the home directory, which passes the private-directory check where a shared temporary directory does
/// not; on a host where no directory passes it, the case says so and reaches the path's own checks through
/// [`vacant`] alone.
#[test]
fn the_samples_path_is_absolute_in_a_private_directory_and_holds_no_entry() {
    use std::os::unix::fs::PermissionsExt;
    let relative = placed(std::path::Path::new("wire.samples"));
    assert_eq!(
        relative.unwrap_err(),
        "KESTRIKE_RAW_SAMPLES is no absolute path"
    );
    // SAFETY: reads the effective user ID.
    let own = unsafe { libc::geteuid() };
    let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    let base = home.join(".tmp/kestrike-raw-wire-tests");
    let private = crate::bind::prepare_state_dir(&base, own).is_ok();
    let base = if private { base } else { std::env::temp_dir() };
    let dir = crate::scratch::own_dir(&base, "raw-wire-placed", 0o700);
    let dir = std::fs::canonicalize(dir).unwrap();
    let held = dir.join("held.samples");
    std::fs::write(&held, "kept").unwrap();
    assert!(placed(&held).is_err(), "a path that holds an entry");
    if private {
        assert_eq!(placed(&dir.join("free.samples")), Ok(()));
        let entry = "KESTRIKE_RAW_SAMPLES names a path that holds an entry";
        assert_eq!(placed(&held).unwrap_err(), entry);
    } else {
        eprintln!(
            "no directory of this host is private: the path's checks are reached by `vacant` alone"
        );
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
        &format!("{COMMIT}0"),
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
    // Outside the crate the file names the standard library and the digest of the plan's text alone.
    let outside = text.lines().filter(|line| {
        line.starts_with("use ")
            && !line.starts_with("use crate::")
            && !line.starts_with("use super::")
    });
    for line in outside {
        let named = line.starts_with("use std::") || line == "use sha2::{Digest, Sha256};";
        assert!(named, "raw_wire.rs names another crate: {line}");
    }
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

/// A run whose transport started a recovery of its port is refused, with the count of them.
#[test]
fn a_run_with_a_recovery_of_the_port_is_refused() {
    assert_eq!(unrecovered(0), Ok(()));
    assert_eq!(
        unrecovered(2).unwrap_err(),
        "the transport started 2 recoveries of its port inside the run"
    );
}

/// The environment value that makes [`a_child_writes_the_readiness_line_and_waits`] the child of the case
/// behind it.
const LINE_CHILD: &str = "KESTRIKE_RAW_WIRE_LINE_CHILD";

/// Started by the case behind it, with [`LINE_CHILD`] set: writes the readiness line as the responder does,
/// prints a line through the print macro and waits until its standard input ends. In any other run it does
/// nothing.
#[test]
fn a_child_writes_the_readiness_line_and_waits() {
    if std::env::var_os(LINE_CHILD).is_none() {
        return;
    }
    observe(format_args!("{READY}")).unwrap();
    eprintln!("a line the harness holds back");
    let mut rest = String::new();
    std::io::stdin().read_line(&mut rest).unwrap();
}

/// A case's line reaches standard error past the harness's capture, while the case runs: a harness started with
/// its own options, on a case that writes the readiness line as the responder does and then waits, shows that
/// line alone on its standard error with the case still running, and nothing the case prints through the print
/// macro though the case passes.
#[test]
fn a_case_s_line_reaches_standard_error_while_the_case_runs_under_the_harness_s_capture() {
    use std::io::{BufRead, BufReader, Read};
    use std::process::{Command, Stdio};
    let case = "net::host_pair_tests::raw_wire::tests::a_child_writes_the_readiness_line_and_waits";
    let mut harness = Command::new(std::env::current_exe().unwrap());
    harness.args([case, "--exact", "--test-threads=1"]);
    harness
        .env(LINE_CHILD, "1")
        .env_remove("RUST_TEST_NOCAPTURE");
    harness.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = harness.stderr(Stdio::piped()).spawn().unwrap();
    let mut said = BufReader::new(child.stderr.take().unwrap());
    let (lines, told) = std::sync::mpsc::channel();
    // The reader hands over the first line as it arrives and returns what follows it once the stream ends.
    let reader = std::thread::spawn(move || {
        let (mut first, mut rest) = (String::new(), String::new());
        said.read_line(&mut first).unwrap();
        lines.send(first).unwrap();
        said.read_to_string(&mut rest).unwrap();
        rest
    });
    // A harness that held the line back would show none while its case waits: the bound ends that wait.
    let first = told.recv_timeout(std::time::Duration::from_secs(60));
    let running = child.try_wait().unwrap().is_none();
    drop(child.stdin.take());
    let mut printed = String::new();
    let mut out = child.stdout.take().unwrap();
    out.read_to_string(&mut printed).unwrap();
    let status = child.wait().unwrap();
    let rest = reader.join().unwrap();
    assert_eq!(first, Ok(format!("{READY}\n")), "the first line");
    assert!(running, "the case still ran when its line stood");
    let passed = status.success() && printed.contains("test result: ok. 1 passed; 0 failed");
    assert!(passed, "{status:?}\n{printed}");
    assert_eq!(rest, "", "the harness's standard error behind the line");
}

/// The samples path holds no entry only where its lookup finds nothing: an entry is refused, and so is a
/// lookup that fails otherwise, here under a parent that is a file.
#[test]
fn a_samples_path_that_does_not_read_is_no_free_name() {
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "raw-wire-vacant", 0o700);
    assert_eq!(vacant(&dir.join("free.samples")), Ok(()));
    let held = dir.join("held.samples");
    std::fs::write(&held, "kept").unwrap();
    assert_eq!(
        vacant(&held).unwrap_err(),
        "KESTRIKE_RAW_SAMPLES names a path that holds an entry"
    );
    let under = vacant(&held.join("wire.samples")).unwrap_err();
    let unread = "KESTRIKE_RAW_SAMPLES names a path that does not read: ";
    assert!(under.starts_with(unread), "{under}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A request the transport took nothing of, with its post left uncertain, is followed by the transport's own
/// turn before the next send: the queued DATA datagrams of a fill in flight leave on that turn's flush, the
/// request starts on a later turn and no row is lost.
#[test]
fn a_request_the_transport_left_uncertain_is_followed_by_the_transport_s_turn() {
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    let armed = Cell::new(false);
    let clock = stepped(|_| {
        // The first fill's acknowledgment is the pinger's third datagram: the second fill's DATA datagrams
        // stand queued then, and the next send is the request that takes the freed slot.
        if probes[0].received.get() == 3 && !armed.replace(true) {
            probes[0].uncertain.set(1);
        }
        far.borrow_mut().answer();
    });
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(64));
    pinger.closed(&[row(0, 0, 0)], true, 2, 200_000, &clock);
    assert!(armed.get(), "the post was left uncertain once");
    assert_eq!(probes[0].uncertain.get(), 0, "and settled by a reclaim");
    assert!(pinger.rows.len() > 2 && pinger.rows.iter().all(|row| !row.lost));
    // The refused request opened no row and took no sequence: each request the transport took is one row.
    let sent = probes[0].stamps.borrow();
    let requests = sent.iter().filter(|sent| sent.0 == FILL).count();
    let rows = pinger.rows.len();
    assert_eq!((requests, pinger.sequence as usize), (rows, rows));
}

/// SPAN and EXCHANGE: a fill whose reply arrives a second behind its send is lost at the reply and sends no
/// DATA datagram. A fill lost with part of its DATA datagrams sent leaves the sending order with its slot, and
/// sends no further one.
#[test]
fn a_lost_fill_sends_no_further_data_datagram() {
    let ((mut near, mut far), probes) = ends();
    let mut pinger = Pinger::new(&mut near, vec![241_059], storage(4));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(true, 0, &clock), "a fill sent at 0");
    bare(&mut far, (REPLY, 0, 1), (241_059, 0));
    now.set(LOST_US);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.rows[0].span_us, pinger.rows[0].lost),
        (0, 1_000_000, true),
        "lost at the reply that arrived at the second"
    );
    pinger.end.flush();
    assert_eq!(*probes[0].sent.borrow(), [HEADER_LEN], "the request alone");
    assert!(pinger.start(true, 0, &clock), "a second fill, on slot 0");
    bare(&mut far, (REPLY, 0, 2), (241_059, 0));
    pinger.receive(&clock);
    pinger.end.flush();
    assert_eq!(probes[0].sent.borrow().len(), 10, "eight of its 30");
    pinger.expire(2 * LOST_US);
    assert!(pinger.rows[1].lost && pinger.live == 0);
    assert!(pinger.end.sending.is_empty() && !pinger.end.slots[0].queued);
    pinger.end.flush();
    assert_eq!(probes[0].sent.borrow().len(), 10, "and no further one");
}

/// The rows' storage is reserved ahead of the run, the rows of `saturation_s` at 300,000 a second for the
/// fixture plan. The run refuses, ahead of any line, a storage shorter than the open part, and refuses a rate
/// part that filled its storage.
#[test]
fn the_rows_storage_is_reserved_ahead_of_the_run_and_bounds_each_part() {
    let rows = reserved(&plan(), &tape()).unwrap();
    assert_eq!(rows.len(), 300_000, "each row touched");
    let ((mut pinger, responder), probes) = ends();
    let mut out = Vec::new();
    let inputs = (&plan(), &tape(), COMMIT);
    let short = run(&mut pinger, inputs, storage(7), &stepped(|_| {}), &mut out);
    assert_eq!(
        short.unwrap_err(),
        "the storage of 7 rows is shorter than the open part"
    );
    assert!(out.is_empty() && probes[0].sent.borrow().is_empty());
    let responder = RefCell::new(responder);
    let clock = stepped(|_| responder.borrow_mut().answer());
    let filled = run(&mut pinger, inputs, storage(8), &clock, &mut out);
    assert_eq!(
        filled.unwrap_err(),
        "the part hit-1 filled the storage of its 8 rows"
    );
}

/// The stamps of the datagrams `end`'s transport holds for it, eight at most, each taken off the transport.
fn taken(end: &mut End<'static, 'static, Counted<LinkEnd<'static>>>) -> Vec<Stamped> {
    let mut into = [const { None }; 8];
    let mut meta = [Received::default(); 8];
    let got = end.link.receive(end.pool, &mut into, &mut meta).unwrap();
    let leases = into.iter_mut().take(got);
    leases
        .map(|lease| stamped(lease.take().unwrap().bytes()).unwrap())
        .collect()
}

/// EXCHANGE: the responder takes a request only where it is newer than the last one its slot took. A request
/// the path delivers behind a later one of its slot moves nothing: a hit's run goes on under the later sequence
/// where it stood, and a fill is acknowledged at its own DATA datagrams with one reply. A request of another
/// pinger is newer whatever its sequence, so a pinger started against a responder that served another is
/// answered under its own word, and a datagram under another word moves none of its exchanges.
#[test]
fn the_responder_drops_a_request_older_than_its_slot_s_last_and_serves_a_second_pinger() {
    let ((mut near, mut far), _probes) = ends_over(4);
    let of = |taken: Vec<Stamped>| -> Vec<(u32, u8)> {
        let of = taken.iter().map(|read| (read.sequence, read.place));
        of.collect()
    };
    // A hit of 30 DATA datagrams under sequence 7, over a link that takes four a turn, and a hit under
    // sequence 8 behind it on the same slot: the later one replaces the run.
    bare(&mut near, (HIT, 0, 7), (241_059, 0));
    far.answer();
    assert_eq!(of(taken(&mut near)), [(7, 0), (7, 1), (7, 2), (7, 3)]);
    bare(&mut near, (HIT, 0, 8), (241_059, 0));
    far.answer();
    assert_eq!(of(taken(&mut near)), [(8, 0), (8, 1), (8, 2), (8, 3)]);
    // The request of sequence 7 again, behind the one of sequence 8, and one of sequence 8 again.
    bare(&mut near, (HIT, 0, 7), (241_059, 0));
    bare(&mut near, (HIT, 0, 8), (241_059, 0));
    far.answer();
    assert_eq!(
        of(taken(&mut near)),
        [(8, 4), (8, 5), (8, 6), (8, 7)],
        "the run of sequence 8 goes on where it stood"
    );
    assert_eq!((far.slots[0].sequence, far.slots[0].out), (8, 22));
    // A second pinger, under its own word: its first request on slot 0 is of sequence 1, below the slot's 8.
    assert!(pinger_word().is_ok(), "a pinger's word is drawn");
    near.name_pinger(0x0000_0001_a1b2_c3d4);
    let mut pinger = Pinger::new(&mut near, vec![8240], storage(4));
    let now = Cell::new(0);
    let clock = || now.get();
    assert!(pinger.start(false, 0, &clock), "a hit of two datagrams");
    assert_eq!(
        pinger.end.slots[0].header[PINGER_AT..PINGER_AT + 8],
        [0xd4, 0xc3, 0xb2, 0xa1, 1, 0, 0, 0]
    );
    bare(&mut far, (DATA, 0, 1), (8240, 0));
    bare(&mut far, (DATA, 0, 1), (8240, 1));
    pinger.receive(&clock);
    assert_eq!(
        pinger.live, 1,
        "two datagrams of its sequence under no word"
    );
    far.answer();
    now.set(400);
    pinger.receive(&clock);
    assert_eq!(
        (pinger.live, pinger.rows[0].span_us, pinger.rows[0].lost),
        (0, 400, false),
        "answered under its word"
    );
    assert_eq!(
        (far.slots[0].pinger, far.slots[0].sequence),
        (0x0000_0001_a1b2_c3d4, 1)
    );
    drop(pinger);
    // A third pinger, whose word differs from the second's above its low 32 bits alone, is another pinger: its
    // request of sequence 1 is taken behind the second's of sequence 1.
    near.name_pinger(0x0000_0002_a1b2_c3d4);
    let mut pinger = Pinger::new(&mut near, vec![8240], storage(4));
    assert!(pinger.start(false, 0, &clock));
    far.answer();
    pinger.receive(&clock);
    assert_eq!((pinger.live, pinger.rows[0].lost), (0, false));
    // A fill under sequence 9, and a fill of sequence 3 delivered between its DATA datagrams.
    let ((mut near, mut far), probes) = ends();
    bare(&mut near, (FILL, 1, 9), (8240, 0));
    far.answer();
    bare(&mut near, (DATA, 1, 9), (8240, 0));
    bare(&mut near, (FILL, 1, 3), (8240, 0));
    bare(&mut near, (DATA, 1, 9), (8240, 1));
    far.answer();
    let answers = [(REPLY, 1, 0), (ACK, 1, 0)];
    assert_eq!(*probes[1].stamps.borrow(), answers, "one reply");
    // The request of an exchange the slot ended is no newer either, and is answered once.
    bare(&mut near, (FILL, 1, 9), (8240, 0));
    far.answer();
    assert_eq!(*probes[1].stamps.borrow(), answers);
    assert_eq!((far.slots[1].awaits, far.slots[1].queued), (0, false));
}

/// SPAN: the open part ends the run where a minute passes with no exchange in flight and the due request still
/// not taken. Over a link that holds one datagram, against a responder that takes no turn, the first request is
/// lost a second behind its send and the second is never taken: the part ends with that reason a minute behind
/// the first turn that found nothing in flight, with the one row and no datagram of the second request. A
/// request the transport refuses for less than the minute is taken then and keeps its intended send, and a row
/// that is due more than a minute behind the one before it is no wait.
#[test]
fn the_open_part_ends_where_a_due_request_is_not_taken_for_a_minute_with_none_in_flight() {
    // Each clock read stands a quarter of a second behind the one before, and `turn` runs ahead of it. A part
    // that reads the clock past two minutes fails the case.
    fn quarters(turn: impl Fn()) -> impl Fn() -> u64 {
        let now = Cell::new(0_u64);
        move || {
            turn();
            assert!(now.get() < 120_000_000, "the part goes on past two minutes");
            now.replace(now.get() + 250_000)
        }
    }
    let ((mut near, far), probes) = ends_over(1);
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(4));
    let reads = Cell::new(0_u64);
    let count = || reads.set(reads.get() + 1);
    let refused = pinger.open(4, &[row(0, 0, 0), row(0, 1, 0)], &quarters(count));
    assert_eq!(
        refused.unwrap_err(),
        "the open part's row 1 was not taken for 60 seconds with no exchange in flight"
    );
    assert_eq!(*probes[0].sent.borrow(), [HEADER_LEN], "one request");
    let rows: Vec<_> = pinger
        .rows
        .iter()
        .map(|row| (row.start_us, row.span_us, row.lost))
        .collect();
    assert_eq!(rows, [(500_000, 1_000_000, true)], "the first row alone");
    assert_eq!((pinger.live, pinger.sequence), (0, 1));
    // The first row is found lost on the turn read at 1,500,000, the first with nothing in flight, and each turn
    // reads the clock twice: the turn read at 61,500,000 is the last, and its start reads once more.
    assert_eq!((reads.get() - 1) * 250_000, 61_750_000);
    assert_eq!(PATIENCE_US, 60_000_000);
    drop(far);
    // A transport that takes nothing from the first send on: the part ends a minute behind its first turn, with
    // no row and no datagram.
    let ((mut near, far), probes) = ends();
    probes[0].caps.borrow_mut().extend([0; 200]);
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(4));
    let refused = pinger.open(4, &[row(0, 0, 0)], &quarters(|| {}));
    assert_eq!(
        refused.unwrap_err(),
        "the open part's row 0 was not taken for 60 seconds with no exchange in flight"
    );
    assert!(pinger.rows.is_empty() && probes[0].sent.borrow().is_empty());
    assert_eq!(probes[0].caps.borrow().len(), 200 - 121, "121 turns");
    drop(far);
    // A transport that takes nothing at its first hundred sends, fifty seconds of turns, and takes the request
    // then.
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    probes[0].caps.borrow_mut().extend([0; 100]);
    let answer = || far.borrow_mut().answer();
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(4));
    let rows = [row(0, 0, 0), row(90_000_000, 1, 0)];
    let span = pinger.open(4, &rows, &quarters(answer)).unwrap();
    let mut out = Vec::new();
    part(&mut out, ("open", 0), span, &pinger.rows, Some(&rows)).unwrap();
    let expected = r#"{"part":"open","depth":0,"begin_us":0}
[0,50500000,51000000,"hit",0,"ok"]
[90000000,90250000,90750000,"hit",0,"ok"]
{"part":"open","end_us":91000000}
"#;
    assert_eq!(String::from_utf8(out).unwrap(), expected);
}

/// One storage holds a part's rows: the rows of `saturation_s` at 300,000 a second or the open part's rows,
/// whichever are more, and 33,554,432 rows at most, the most rows the tool reads of a part. A tape whose open
/// part holds more is refused by its count, and a storage of more rows holds a part of that many alone. So a
/// rate part of 112 seconds or more reserves the most rows, a run's five parts take fewer sequences than a
/// `u32` holds, and a part's rows are 512 MiB at 16 bytes a row.
#[test]
fn a_part_holds_at_most_the_rows_the_tool_reads_of_a_part() {
    assert_eq!(PART_ROWS, 1 << 25);
    assert_eq!(part_rows(1, 8), Ok(300_000));
    assert_eq!(part_rows(1, 300_001), Ok(300_001), "the open part's rows");
    assert_eq!(part_rows(111, 8), Ok(33_300_000));
    for saturation_s in [112, 86_400, u64::MAX] {
        assert_eq!(part_rows(saturation_s, 8), Ok(33_554_432));
    }
    assert_eq!(part_rows(1, 33_554_432), Ok(33_554_432));
    assert_eq!(
        part_rows(86_400, 33_554_433).unwrap_err(),
        "the tape's open section holds 33554433 rows inside steady_s, above the 33554432 rows of a part"
    );
    assert_eq!(
        [8, 33_554_432, 33_554_433, usize::MAX].map(room),
        [8, 33_554_432, 33_554_432, 33_554_432]
    );
    assert!(5 * PART_ROWS < u64::from(u32::MAX));
    assert_eq!(PART_ROWS * size_of::<Stamp>() as u64, 512 << 20);
}

/// SPAN: a part runs inside the rows' storage, and a request waits for a free slot. A rate part that fills the
/// storage starts no further exchange, though its second goes on: it holds the storage's rows, which stand
/// where they stood, and ends with every exchange ended. With all 1,024 slots in flight, a start sends nothing
/// and takes no sequence and no row, though the storage and the link hold more, and the request starts once a
/// slot is free.
#[test]
fn a_part_stops_at_its_storage_and_a_request_waits_for_a_free_slot() {
    let ((mut near, far), probes) = ends();
    let far = RefCell::new(far);
    let clock = stepped(|_| far.borrow_mut().answer());
    // A storage of eight touched rows in an allocation of 64: the part runs in the eight.
    let mut wide = Vec::with_capacity(64);
    wide.resize(8, Stamp::default());
    let mut pinger = Pinger::new(&mut near, vec![8076], wide);
    let (room, held, stood) = (pinger.room, pinger.rows.capacity(), pinger.rows.as_ptr());
    assert!(room == 8 && held >= 64, "{room} rows of {held}");
    let (begin_us, end_us) = pinger.closed(&[row(0, 0, 0)], false, 2, 1_000_000, &clock);
    assert!(end_us - begin_us >= 1_000_000, "the part lasts its second");
    assert_eq!(
        (
            pinger.rows.len(),
            pinger.rows.capacity(),
            pinger.rows.as_ptr()
        ),
        (room, held, stood),
        "the storage's rows, where they stood"
    );
    assert_eq!((pinger.live, pinger.free.len()), (0, SLOTS as usize));
    assert!(pinger.rows.iter().all(|row| !row.lost));
    assert!(!pinger.start(false, 0, &clock), "no row is free");
    assert_eq!(*probes[0].sent.borrow(), vec![HEADER_LEN; room]);
    assert_eq!(pinger.sequence as usize, room);
    drop(pinger);
    let ((mut near, mut far), probes) = ends_over(2 * SLOTS as usize);
    let mut pinger = Pinger::new(&mut near, vec![8076], storage(2 * SLOTS as usize));
    let clock = stepped(|_| {});
    for _ in 0..SLOTS {
        assert!(pinger.start(false, 0, &clock));
    }
    assert!(!pinger.start(false, 0, &clock), "no slot is free");
    let stands = |pinger: &Pinger<'_, '_, '_, _>| {
        let sent = probes[0].sent.borrow().len();
        (sent, pinger.sequence, pinger.rows.len(), pinger.live)
    };
    assert_eq!(stands(&pinger), (1024, 1024, 1024, 1024));
    bare(&mut far, (DATA, 7, 8), (8076, 0));
    pinger.receive(&clock);
    assert!(pinger.start(false, 0, &clock), "slot 7 is free");
    assert_eq!(stands(&pinger), (1025, 1025, 1025, 1024));
    let reused = &pinger.end.slots[7];
    assert_eq!((reused.sequence, reused.row), (1025, 1024));
}

/// The oracle of a samples text holds each part to one closing line: a text without the close of its first or
/// of its last part, and one that closes a part twice, are no samples text, and the text they are cut from is.
#[test]
fn the_samples_oracle_holds_each_part_to_one_close() {
    let ((mut pinger, responder), _probes) = ends();
    let responder = RefCell::new(responder);
    let clock = stepped(|_| responder.borrow_mut().answer());
    let mut out = Vec::new();
    let rows = reserved(&plan(), &tape()).unwrap();
    let inputs = (&plan(), &tape(), COMMIT);
    run(&mut pinger, inputs, rows, &clock, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(parts(&text).len(), 5);
    let closes: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("end_us"))
        .collect();
    let unclosed = text.replacen(&format!("{}\n", closes[0]), "", 1);
    let unended = text.replacen(&format!("{}\n", closes[4]), "", 1);
    let twice = format!("{text}{}\n", closes[4]);
    for broken in [unclosed, unended, twice] {
        assert_ne!(broken, text);
        let read = std::panic::catch_unwind(|| parts(&broken).len());
        assert!(read.is_err(), "a part that closes no time or twice");
    }
}

/// The samples header names the plan a run was made under: `facts` holds, as its last member, the SHA-256 of
/// the plan's text as the reader was handed it. The fixture plan and a plan whose classes take the same DATA
/// datagrams give header lines that differ in that member alone, and a text with the same figures that lacks
/// its last line's end is another plan.
#[test]
fn the_header_names_the_plan_by_the_digest_of_its_text() {
    let edged = "0496985ecac84e6a8d52b2ab81e83721624c3151e74a03b63500f0c00aeefbd1";
    let sizes = (
        "object_bytes 8192 15743 241011 8076",
        "object_bytes 16336 8145 241011 8192",
    );
    let plans = [
        (plan(), PLAN_SHA256),
        (
            Plan::read(&PLAN_TEXT.replace(sizes.0, sizes.1)).unwrap(),
            edged,
        ),
    ];
    for (plan, digest) in &plans {
        assert_eq!(plan.sha256, *digest);
        let ((mut pinger, _responder), _probes) = ends();
        let mut out = Vec::new();
        let rows = reserved(plan, &tape()).unwrap();
        let inputs = (plan, &tape(), COMMIT);
        run(&mut pinger, inputs, rows, &stepped(|_| {}), &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        let header = format!(
            "{{\"raw\":\"wire\",{MEMBERS},\"built_from\":\"{COMMIT}\",\"facts\":{{\"data_datagrams\":[2,2,30,1],\"plan_sha256\":\"{digest}\",\"tape_sha256\":\"{TAPE_SHA256}\"}}}}"
        );
        assert_eq!(text.lines().next(), Some(header.as_str()));
    }
    let unended = Plan::read(PLAN_TEXT.trim_end()).unwrap();
    assert_ne!(unended.sha256, PLAN_SHA256);
    let figures = Plan {
        sha256: PLAN_SHA256.to_owned(),
        ..unended
    };
    assert_eq!(figures, plan(), "the same figures");
}

/// The samples header names the tape a run was made under: `facts` holds, as its last member, the SHA-256 of
/// the tape's whole text as the reader was handed it, the fixture tape's a known answer whatever the steady
/// span keeps of its open section. A tape with one key exchanged for another key of its class, with the same
/// operations, classes, offsets and counts, gives the same rows under a header that differs in that member
/// alone.
#[test]
fn the_header_names_the_tape_by_the_digest_of_its_text() {
    let rekeyed = "e89cbdf3bb33b76b5d5d3a9f695f31e55070e0a80556aadff6268796394394e0";
    let keys = ("[0,\"get\",2,1,1]", "[0,\"get\",1,1,1]");
    assert_eq!(TAPE_TEXT.matches(keys.0).count(), 1, "the first open row");
    let other = Tape::read(&TAPE_TEXT.replacen(keys.0, keys.1, 1), 1_000_000).unwrap();
    assert_eq!(
        (tape().sha256.as_str(), other.sha256.as_str()),
        (TAPE_SHA256, rekeyed)
    );
    let half = Tape::read(TAPE_TEXT, 500_000).unwrap();
    assert_eq!((half.open.len(), half.sha256.as_str()), (4, TAPE_SHA256));
    let shape = |tape: &Tape| -> Vec<(u64, usize)> {
        let rows = tape.load.iter().chain(&tape.open).chain(&tape.saturation);
        rows.map(|row| (row.offset_us, row.class)).collect()
    };
    assert_eq!(shape(&other), shape(&tape()), "offsets, classes and counts");
    assert_eq!((tape().open[0].key, other.open[0].key), (2, 1));
    let made = |tape: &Tape| {
        let ((mut pinger, _responder), _probes) = ends();
        let mut out = Vec::new();
        let rows = reserved(&plan(), tape).unwrap();
        let inputs = (&plan(), tape, COMMIT);
        run(&mut pinger, inputs, rows, &stepped(|_| {}), &mut out).unwrap();
        String::from_utf8(out).unwrap()
    };
    let header = |digest: &str| {
        format!(
            "{{\"raw\":\"wire\",{MEMBERS},\"built_from\":\"{COMMIT}\",\"facts\":{{\"data_datagrams\":[2,2,30,1],\"plan_sha256\":\"{PLAN_SHA256}\",\"tape_sha256\":\"{digest}\"}}}}"
        )
    };
    let (fixture, exchanged) = (made(&tape()), made(&other));
    assert_eq!(fixture.lines().next(), Some(header(TAPE_SHA256).as_str()));
    assert_eq!(exchanged.lines().next(), Some(header(rekeyed).as_str()));
    let same = fixture.lines().skip(1).eq(exchanged.lines().skip(1));
    assert!(same, "the same rows under both headers");
}
