use std::cell::Cell;
use std::collections::BTreeMap;
use std::net::UdpSocket;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::super::super::cell::binding::granted;
use super::super::super::cell::ops::{Class, Op, Outcome, Request, content};
use super::super::super::cell::shape::{Record, Values};
use super::super::super::cell::tools::sha256_of;
use super::super::ops::{Stage, limits};
use super::super::relay::Sampled;
use super::super::sizing::CUT_BOUNDS;
use super::judge::{Cut, Evidence, Judged, Verdict, judge, most_lost};
use super::load::{Ended, FORM, Line, Profile, Sent, read_as};
use super::ring::{At, ENTRIES, Held, Kind, LEN, Named, Ring, Stated, UNSET};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::failover::evidence::{Pair, Registrant, Report, ReservationType};
use crate::failover::identity::{Epoch, Exhid, Incarnation, Key};
use crate::host::plan::SUFFIX;
use crate::net::owner_tests::packet_arena;
use crate::net::{
    Datagrams, MAX_PAYLOAD_SLICES, Outcome as Fetched, Outgoing, PacketPool, Payload, PeerId,
    Received, Status,
};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::device::sim::{
    Mode, SCRIPT, SimConfig, SimControl, SimDisk, StatusForm, Unwind, sim,
};
use crate::storage::{
    CommandToken, Completion, CompletionSink, DeviceRange, DeviceStatus, Disk, DmaRange,
    LineagePreempt, PoolKind, ReservationCommand, ReservationLimits, gate_fixture,
};

const DONE: DeviceStatus = DeviceStatus::Nvme(0);
const PREEMPTED: DeviceStatus = DeviceStatus::Nvme(0x4000 | (0x1b << 1));
/// More keys than a cut can take fills: [`most_lost`] is 1,319.
const KEYS: u64 = 1_333;
const RATED: &str = r#"{"queue":48,"operations":16000,"bytes":4194304000,"gets":160,"puts":32}"#;

fn full() -> Held {
    Held {
        reads: 2,
        writes: 1,
        ..Held::default()
    }
}

fn named() -> Named {
    ("r".to_owned(), 3)
}

fn ring(full: Held, tell: Option<At>, end: Option<At>) -> (Ring, std::path::PathBuf, Setup) {
    let setup = owner_setup();
    let path = setup.state.join("cell-cut-ring.1");
    let file = super::created(&path).unwrap();
    let ring = Ring::mapped(&file, (full, &named()), (tell, end)).unwrap();
    (ring, path, setup)
}

fn counting(due: u64) -> (At, Rc<Cell<u32>>) {
    let calls = Rc::new(Cell::new(0));
    let counted = Rc::clone(&calls);
    let hook = Box::new(move || counted.set(counted.get() + 1));
    (At { due, hook }, calls)
}

fn ended(token: u64, status: DeviceStatus) -> Completion {
    Completion {
        token: CommandToken::from_raw(token),
        status,
    }
}

fn stated(path: &std::path::Path) -> Stated {
    Stated::read(&std::fs::read(path).unwrap()).unwrap()
}

/// A read and a write below the prefix are metadata commands; at or beyond it each keeps its kind.
#[test]
fn a_ring_states_the_open_commands_of_each_poll_by_kind() {
    let (ring, path, _setup) = ring(full(), None, None);
    ring.lay(4096);
    for token in 1..=3 {
        ring.submitted(token, ring.at(4096, Kind::Read));
    }
    ring.submitted(4, ring.at(8192, Kind::Write));
    ring.submitted(5, ring.at(0, Kind::Write));
    ring.submitted(6, ring.at(4095, Kind::Read));
    ring.looked(10, &[ended(1, DONE)], false);
    ring.looked(20, &[ended(6, DONE)], false);
    ring.looked(30, &[ended(5, DONE)], false);
    let stated = stated(&path);
    let held = |metadata| Held { metadata, ..full() };
    let entries = [(10, held(2)), (20, held(1)), (30, held(0))];
    assert_eq!((stated.entries.as_slice(), stated.first), (&entries[..], 0));
    assert_eq!((stated.full, stated.named), (full(), named()));
    assert_eq!((stated.shut, stated.end, stated.told), (None, None, None));
}

/// The first full poll begins a stretch of 0 ns, which is due for tell, and the second full poll triggers end.
#[test]
fn an_armed_end_fires_at_its_full_poll_and_states_that_poll() {
    let ((tell, told), (end, ends)) = (counting(0), counting(2));
    let (ring, path, _setup) = ring(full(), Some(tell), Some(end));
    ring.submitted(1, Kind::Read);
    ring.submitted(2, Kind::Write);
    ring.looked(10, &[], false);
    assert_eq!(
        (told.get(), ends.get()),
        (0, 0),
        "one read is below the full load"
    );
    ring.submitted(3, Kind::Read);
    ring.looked(20, &[], false);
    assert_eq!((told.get(), ends.get()), (1, 0));
    ring.looked(30, &[], false);
    assert_eq!((told.get(), ends.get()), (1, 1));
    let stated = stated(&path);
    let (look, held, signal) = stated.end.expect("the end's words");
    assert_eq!(
        (look, held, stated.told),
        (30, full(), Some((1, 20, full())))
    );
    assert!(signal != UNSET, "the time read ahead of the end hook");
    assert_eq!(
        stated.entries.last(),
        Some(&(30, full())),
        "the end names the last entry"
    );
}

/// The poll that returns the first deposing completion still reads the full load here, since four commands
/// were open ahead of it. A ring that ran its hooks in that poll would count 1 call each.
#[test]
fn the_first_deposing_completion_stops_the_ring_at_its_entry_and_fires_no_hook() {
    let ((tell, told), (end, ends)) = (counting(0), counting(1));
    let (ring, path, _setup) = ring(full(), Some(tell), Some(end));
    ring.looked(5, &[], false);
    for token in 1..=3 {
        ring.submitted(token, Kind::Read);
    }
    ring.submitted(4, Kind::Write);
    ring.looked(20, &[ended(1, PREEMPTED)], false);
    ring.looked(30, &[ended(2, PREEMPTED)], false);
    ring.looked(40, &[], true);
    let stated = stated(&path);
    assert_eq!(stated.shut, Some((1, 0x4000 | (0x1b << 1))));
    assert_eq!((stated.entries.len(), stated.entries[1].1), (2, full()));
    assert_eq!(
        (told.get(), ends.get(), stated.told, stated.end),
        (0, 0, None, None)
    );
}

#[test]
fn a_lost_device_stops_the_ring_as_a_shut_out() {
    let (ring, path, _setup) = ring(full(), None, None);
    ring.looked(10, &[], false);
    ring.looked(20, &[], true);
    assert_eq!(stated(&path).shut, Some((1, 2 << 32)));
}

#[test]
fn a_ring_file_of_another_length_or_form_or_with_partial_words_is_refused() {
    let (ring, path, _setup) = ring(full(), None, None);
    ring.looked(10, &[], false);
    drop(ring);
    let whole = std::fs::read(path).unwrap();
    assert_eq!(whole.len(), LEN);
    assert!(Stated::read(&whole).is_ok());
    let short = Stated::read(&whole[..LEN - 8]);
    assert!(short.unwrap_err().contains("bytes"));
    let set = |word: usize, value: u64| {
        let mut changed = whole.clone();
        changed[word * 8..word * 8 + 8].copy_from_slice(&value.to_le_bytes());
        Stated::read(&changed).unwrap_err()
    };
    assert!(set(0, 7).contains("form"));
    assert!(set(5, 7).contains("the end's words are partial"));
    assert!(set(3, 0).contains("the shut-out's words are partial"));
    assert!(set(4, 0x4036).contains("the shut-out's words are partial"));
    assert!(set(8, 0).contains("the word's words are partial"));
}

/// The word is due 300 us into a stretch, and a poll below the full load ends a stretch only where no full poll
/// follows within 80 us of the first such poll. The stretch from 1,000 goes on over the 80,000 ns behind 2,000 and
/// ends over the 80,001 behind 160,000, whose second poll stands 10,001 ns ahead of the next full one. The stretch
/// from 240,001 goes on over the gap behind 300,000 and is due at 540,001.
#[test]
fn the_word_goes_out_at_a_full_poll_behind_a_stretch_whose_gaps_are_short() {
    let (tell, told) = counting(300_000);
    let (ring, path, _setup) = ring(full(), Some(tell), None);
    ring.submitted(1, Kind::Read);
    ring.submitted(2, Kind::Read);
    let mut token = 2;
    let polls = [
        (1_000, true),
        (2_000, false),
        (82_000, true),
        (160_000, false),
        (230_000, false),
        (240_001, true),
        (300_000, false),
        (370_000, true),
        (540_000, true),
    ];
    for (at_ns, holds) in polls {
        let ends = [ended(token, DONE)];
        let picked: &[Completion] = if holds { &[] } else { &ends };
        if holds {
            token += 1;
            ring.submitted(token, Kind::Write);
        }
        ring.looked(at_ns, picked, false);
        assert_eq!(told.get(), 0, "told at {at_ns}");
    }
    ring.looked(540_001, &[], false);
    assert_eq!(told.get(), 1);
    let (index, at_ns, held) = stated(&path).told.expect("the word's words");
    assert_eq!((index, at_ns), (9, 540_001));
    assert!(held.holds(full()));
}

/// The writer keeps the last `ENTRIES` polls. Behind `ENTRIES + 4` polls the first kept index is 4, the
/// word's entry 1 is overwritten, and the judge reads the word from the header: a judge that read the word's
/// time at its entry would take the time of entry 4,097.
#[test]
fn a_wrapped_ring_keeps_its_last_polls_and_is_judged_by_their_indices() {
    let (tell, _told) = counting(1);
    let (ring, path, _setup) = ring(full(), Some(tell), None);
    for token in 1..=3 {
        ring.submitted(
            token,
            [Kind::Read, Kind::Read, Kind::Write][token as usize - 1],
        );
    }
    for poll in 0..ENTRIES as u64 + 3 {
        ring.looked(100 + poll, &[], false);
    }
    ring.looked(5_000, &[ended(1, PREEMPTED)], false);
    let stated = stated(&path);
    let last = ENTRIES as u64 + 3;
    assert_eq!((stated.first, stated.entries.len()), (4, ENTRIES));
    assert_eq!(
        (stated.entries[0].0, stated.entries[ENTRIES - 1].0),
        (104, 5_000)
    );
    assert_eq!(
        (stated.told, stated.shut),
        (Some((1, 101, full())), Some((last, 0x4036)))
    );
    let mut scene = Scene::taken();
    scene.ring = Ok(stated);
    let (verdict, judged) = scene.judged();
    assert_eq!(verdict, Verdict::Pass);
    let times = (judged.told_to_shut_ns, judged.ahead_to_shut_ns);
    assert_eq!(times, (Some(5_000 - 101), Some(5_000 - 4_198)));
}

/// The expected counts are those `docs/sizing.md` states under a stated rate for queues of 192 and of 48.
#[test]
fn the_cut_s_shape_is_the_plan_s_rule_under_the_granted_queue() {
    let table = |queue, operations| {
        let plan = super::derived(queue, operations, 4_194_304_000).unwrap();
        let shape = plan.shape;
        let reads = (shape.read_commands, plan.gets);
        (
            shape.table_depth,
            reads,
            plan.open_writes,
            shape.metadata_commands,
        )
    };
    assert_eq!(table(192, 64_000), (192, (128, 128), 62, 1));
    assert_eq!(table(192, 16_000), (96, (70, 70), 23, 1));
    for (operations, open) in [(16_000, 11), (64_000, 12)] {
        assert_eq!(table(48, operations), (48, (34, 34), open, 1));
    }
}

/// A record that leaves out `hold_full` gives an owner whose newest joined write stays in memory beside two writes at
/// the device, so the driver never holds the derived open writes and no poll reads the full load.
#[test]
fn the_cut_s_record_holds_every_member_of_the_plan_s_ebs_shape() {
    let setup = owner_setup();
    let limits = ReservationLimits::new(2, 2, 100_000, 100_000).unwrap();
    for operations in [16_000, 64_000] {
        let text = format!(
            r#"{{"listen":"127.0.0.1:0","peer":"127.0.0.1:9","rated":{{"queue":192,"operations":{operations},"bytes":4194304000,"gets":2,"puts":2}}}}"#
        );
        std::fs::write(setup.state.join(super::ARMING), text).unwrap();
        let shape = super::super::owner_tests::shape();
        let record = super::shaped(&setup.state, shape).unwrap().0.record;
        let rated = granted("ebs", Some((operations, 4_194_304_000)), limits).unwrap();
        let plan = Record::selected("ebs", rated.as_ref()).unwrap().unwrap();
        let plan = Values {
            read_buffers: None,
            write_buffers: None,
            read_buffer_bytes: None,
            kept_tails: false,
            shared_tails: false,
            short_removals: false,
            kept_bytes: crate::storage::KeptBytes::NONE,
            ..plan.values()
        };
        assert!(plan.best_fit && plan.hold_full, "{plan:?}");
        assert_eq!(record.expect("a record").values(), plan);
    }
}

/// A second read of the record on the armed thread would take the changed text and fail.
#[test]
fn an_arming_gives_the_tenure_the_derived_shape_its_bound_and_its_ring_from_one_read() {
    let setup = owner_setup();
    assert!(
        super::armed_in(&setup.state, 1, &named())
            .unwrap()
            .is_none()
    );
    let text = format!(
        r#"{{"listen":"127.0.0.1:0","peer":"127.0.0.1:9","fills":7,"rated":{RATED},"ring":{{"end_fulls":null,"tell":null}}}}"#
    );
    std::fs::write(setup.state.join(super::ARMING), &text).unwrap();
    let shape = super::super::owner_tests::shape;
    let (shaped, cut) = super::shaped(&setup.state, shape()).unwrap();
    let values = shaped.record.expect("a record").values();
    let members = (values.read_ops, values.read_commands, values.table_depth);
    assert_eq!((members, cut), ((160, 34, 48), Some((32, 7))));
    let armed = super::armed_in(&setup.state, 3, &named()).unwrap();
    let here = super::armed_here().expect("the thread's arming");
    assert_eq!((here.fills, here.open_writes, super::peers()), (7, 11, 2));
    assert!(here.ring.is_some() && here.hold.is_none());
    let stated = stated(&setup.state.join("cell-cut-ring.3"));
    let derived = Held {
        reads: 34,
        writes: 11,
        ..Held::default()
    };
    let derives = super::shape_of(&text);
    assert_eq!((stated.full, derives), (derived, Ok((derived, 48, 48))));
    std::fs::write(setup.state.join(super::ARMING), "{\"listen\":1}").unwrap();
    let again = super::shaped(&setup.state, shape()).unwrap().1;
    assert_eq!(again, Some((32, 7)), "the armed thread reads its arming");
    drop(armed);
    assert!(super::armed_here().is_none());
    assert!(super::armed_in(&setup.state, 4, &named()).is_err());
}

/// A stray datagram and the word of another run are dropped; the receiver's own word alone is taken.
#[test]
fn a_hold_and_a_control_socket_take_the_word_of_their_own_run_alone() {
    let bind = || UdpSocket::bind("127.0.0.1:0").unwrap();
    let (near, far) = (bind(), bind());
    let (to, own) = (near.local_addr().unwrap(), super::word("full", &named()));
    assert_eq!(own, b"full r 3");
    let soon = || Some(Instant::now() + Duration::from_millis(200));
    for other in [&b"full"[..], b"full r 4", b"full s 3", b"held r 3"] {
        far.send_to(other, to).unwrap();
    }
    assert!(
        !super::heard(&near, &own, soon()),
        "no word of this run arrived"
    );
    far.send_to(b"stray", to).unwrap();
    far.send_to(&own, to).unwrap();
    assert!(super::heard(&near, &own, soon()));
}

/// An exact-fit datagram is whole, and a longer one is cut at the lease and marked.
#[test]
fn a_udp_transport_carries_a_datagram_whole_and_names_its_peer_by_address() {
    let bind = || UdpSocket::bind("127.0.0.1:0").unwrap();
    let (one, two, stranger) = (bind(), bind(), bind());
    let (to_one, to_two) = (one.local_addr().unwrap(), two.local_addr().unwrap());
    let mut near = super::wire::Udp::over(one, to_two, PeerId(1)).unwrap();
    let mut far = super::wire::Udp::over(two, to_one, PeerId(3)).unwrap();
    let mut payload = [Payload::EMPTY; MAX_PAYLOAD_SLICES];
    payload[0] = Payload::Inline(b"body");
    let datagram = |peer| Outgoing {
        peer: PeerId(peer),
        header: b"head",
        payload,
    };
    assert_eq!(
        far.send(&[datagram(3), datagram(4)]),
        Ok(1),
        "the prefix ahead of an unknown peer"
    );
    assert!(far.send(&[datagram(4)]).is_err());
    let arena = packet_arena(16, 16_384);
    let pool = PacketPool::new(&arena, PoolKind::PacketReceive, 8).unwrap();
    let lease = pool
        .acquire(crate::net::PacketUse::Control)
        .unwrap()
        .capacity();
    stranger.send_to(&vec![7; lease], to_one).unwrap();
    stranger.send_to(&vec![7; lease + 1], to_one).unwrap();
    let (mut into, mut meta) = ([None, None, None], [Received::default(); 3]);
    let mut got = 0;
    for _ in 0..200 {
        got += near
            .receive(&pool, &mut into[got..], &mut meta[got..])
            .unwrap();
        if got == 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut read: Vec<_> = (into.iter().flatten().zip(&meta))
        .map(|(lease, meta)| (lease.bytes().len(), meta.peer, meta.truncated))
        .collect();
    read.sort();
    assert_eq!(
        read,
        [
            (8, Some(PeerId(1)), false),
            (lease, None, false),
            (lease, None, true)
        ]
    );
    assert_eq!(near.rx_drawn(), 3);
}

fn sent(seq: u64, op: &str, key: u64, version: u64) -> Line {
    let op = op.to_owned();
    Line::Sent(Sent {
        seq,
        op,
        key,
        version,
    })
}

/// `NOTHING` is the SHA-256 digest of the empty byte string.
const NOTHING: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn part(key: u64, version: u64, len: usize) -> Option<(u64, String)> {
    let bytes = content(1, key, version, 8_240);
    Some((len as u64, sha256_of(&bytes[..len])))
}

fn whole(key: u64, version: u64) -> Option<(u64, String)> {
    part(key, version, 8_240)
}

/// `refused:<status>` encodes a refusal with status `<status>`.
fn told(seq: u64, op: &str, (key, version): (u64, u64), out: &str, at_ns: u64) -> Line {
    let (out, status) = out
        .split_once(':')
        .map_or((out, None), |(out, status)| (out, Some(status)));
    let took = match (op, out) {
        ("get", "hit") => whole(key, version),
        ("get", _) => Some((0, NOTHING.to_owned())),
        _ => None,
    };
    Line::Ended(Ended {
        seq,
        op: op.to_owned(),
        key,
        version,
        out: out.to_owned(),
        refused_as: status.map(str::to_owned),
        took,
        at_ns,
    })
}

fn stating(line: Line, took: Option<(u64, String)>) -> Line {
    match line {
        Line::Ended(end) => Line::Ended(Ended { took, ..end }),
        line => line,
    }
}

/// A log of `rows` under the profile of `named` and `seed`, with the boundary `end` where that is not empty.
fn log((named, seed): &(Named, u64), rows: &[Line], end: &str) -> String {
    let profile = Line::Profile(Profile {
        form: FORM,
        run: named.0.clone(),
        cycle: named.1,
        seed: *seed,
        keys: KEYS,
        class: (48, 8192),
    });
    let boundary = Line::Boundary {
        word: end.to_owned(),
    };
    let lines = [&profile].into_iter().chain(rows);
    let lines = lines.chain((!end.is_empty()).then_some(&boundary));
    let text: Vec<String> = lines
        .map(|line| serde_json::to_string(line).unwrap())
        .collect();
    text.join("\n")
}

/// One key's rows of the next owner: operation, outcome and version.
type Row = (&'static str, &'static str, u64);
type Rows = Vec<Row>;

fn hit(version: u64) -> Rows {
    vec![("get", "hit", version)]
}

fn missed() -> Rows {
    vec![("get", "miss", 0)]
}

const COVERED: &str = "refused:Covered";

fn probed(top: u64, put: &'static str, after: &'static str) -> Rows {
    vec![("get", "miss", 0), ("fill", put, top), ("get", after, 0)]
}

struct Scene {
    load: Vec<Line>,
    /// Each key's rows of the next owner, and the run and seed its log states.
    answers: BTreeMap<u64, Rows>,
    /// `took[key]` replaces the `took` member of the key's first row of the next owner.
    took: BTreeMap<u64, Option<(u64, String)>>,
    verifier: (Named, u64),
    ends: (&'static str, &'static str),
    ring: Result<Stated, String>,
    cut: Cut,
    open: Option<(Named, &'static str)>,
}

impl Scene {
    /// A kill whose load seeds every key, invalidates key 3, and from its burst on acknowledges version 2 of
    /// key 2, serves key 1, invalidates key 7 and leaves version 2 of key 4 in flight.
    fn killed() -> Self {
        let seeded = |key| {
            [
                sent(key + 1, "fill", key, 1),
                told(key + 1, "fill", (key, 1), "acked", key),
            ]
        };
        let mut load: Vec<Line> = (0..KEYS).flat_map(seeded).collect();
        let at = KEYS + 1;
        load.extend([
            sent(at, "get", 1, 0),
            told(at, "get", (1, 1), "hit", 2_000),
            sent(at + 1, "invalidate", 3, 1),
            told(at + 1, "invalidate", (3, 1), "acked", 3_000),
            Line::Burst { at_ns: 4_000 },
            sent(at + 2, "fill", 2, 2),
            told(at + 2, "fill", (2, 2), "acked", 5_000),
            sent(at + 3, "get", 1, 0),
            told(at + 3, "get", (1, 1), "hit", 6_000),
            sent(at + 4, "invalidate", 7, 1),
            told(at + 4, "invalidate", (7, 1), "acked", 7_000),
            sent(at + 5, "fill", 4, 2),
        ]);
        let mut answers: BTreeMap<_, _> = (0..KEYS).map(|key| (key, hit(1))).collect();
        let fenced = || probed(1, COVERED, "miss");
        answers.extend([(2, hit(2)), (3, fenced()), (7, fenced())]);
        let ring = Stated {
            named: named(),
            full: full(),
            first: 0,
            entries: vec![(10, full()), (20, full())],
            shut: None,
            end: Some((20, full(), 520)),
            told: None,
        };
        Self {
            load,
            answers,
            took: BTreeMap::new(),
            verifier: (named(), 1),
            ends: ("silent", "verified"),
            ring: Ok(ring),
            cut: Cut::Kill { signal: 9 },
            open: Some((named(), "warm")),
        }
    }

    /// A takeover: the former owner's word at entry 0, and its shut-out at entry 2 by a preempt abort. Its
    /// load invalidates no key from the burst on.
    fn taken() -> Self {
        let mut scene = Self::killed();
        let at = burst(&scene);
        scene.load.drain(at + 5..at + 7);
        scene.answers.insert(7, hit(1));
        let ring = scene.ring.as_mut().unwrap();
        (ring.end, ring.told, ring.shut) = (None, Some((0, 10, full())), Some((2, 0x4036)));
        ring.entries.push((30, Held { reads: 1, ..full() }));
        scene.cut = Cut::Takeover {
            went: Some((named(), "signal".to_owned())),
            accepted: true,
        };
        scene
    }

    fn ring(&mut self) -> &mut Stated {
        self.ring.as_mut().unwrap()
    }

    fn logs(&self) -> (String, String) {
        let rows = (self.answers.iter())
            .flat_map(|(key, rows)| rows.iter().enumerate().map(move |row| (key, row)));
        let answer = |(at, (key, (nth, (op, out, version)))): (usize, (&u64, (usize, &Row)))| {
            let (seq, sent_as) = (at as u64, [0, *version][usize::from(*op == "fill")]);
            let told = told(seq, op, (*key, *version), out, 9_000);
            let took = self.took.get(key).filter(|_| nth == 0).cloned();
            let rows = [
                sent(seq, op, *key, sent_as),
                took.map_or(told.clone(), |took| stating(told, took)),
            ];
            rows.into_iter().take(1 + usize::from(*out != "open"))
        };
        let verify: Vec<Line> = rows.enumerate().flat_map(answer).collect();
        let load = log(&(named(), 1), &self.load, self.ends.0);
        (load, log(&self.verifier, &verify, self.ends.1))
    }

    fn judged(&self) -> (Verdict, Judged) {
        let (load, verify) = self.logs();
        self.judged_over(&load, &verify)
    }

    fn judged_over(&self, load: &str, verify: &str) -> (Verdict, Judged) {
        judge(&Evidence {
            load,
            verify,
            ring: self.ring.clone(),
            full: full(),
            cut: self.cut.clone(),
            open: self.open.clone(),
        })
    }
}

/// A block's payload of 3,980 bytes leaves 3,970 behind its head, and a fill's record takes 96 at the least, 16
/// of them the part's header. Packed from one carried body byte on, each of 32 blocks ends 41 records, and the
/// first and each fifth one behind it end 42: the first carries 79 body bytes into the second, the next four carry
/// 61, 43, 25 and 7, and the sixth ends with 11 bytes, too few for a header and a byte. The next four carry 62, 44,
/// 26 and 8, the eleventh ends with 10 bytes, and those five repeat. Together they end 32 x 41 + 7 records.
#[test]
fn a_cut_whose_records_and_answers_agree_with_what_the_client_was_told_passes() {
    let paced = SuffixBounds {
        limits: SuffixLimits {
            flush_ns: 2_000_000,
            queue_blocks: 32,
            uncertified: 2_048,
            rest_ns: 10_000_000,
            ..SUFFIX.limits
        },
        step: 2_048,
        margin: 1_024,
    };
    assert_eq!(CUT_BOUNDS, paced);
    assert_eq!((crate::storage::delta_room(), most_lost()), (3_980, 1_319));
    let (verdict, judged) = Scene::killed().judged();
    assert_eq!(verdict, Verdict::Pass);
    assert_eq!(
        (judged.open, judged.look_to_signal_ns),
        (Some(full()), Some(500))
    );
    assert_eq!((judged.acked, judged.burst), ([KEYS + 1, 2, 2], [1, 1, 1]));
    assert_eq!(judged.lost, vec![]);
    let (verdict, judged) = Scene::taken().judged();
    let times = (judged.told_to_shut_ns, judged.ahead_to_shut_ns);
    assert_eq!((verdict, times), (Verdict::Pass, (Some(20), Some(10))));
}

/// Each line plants one record: the base scene, the change, and the words its reason holds.
macro_rules! planted {
    ($want:literal: $($from:ident |$s:ident| $change:expr => $why:literal;)*) => {$({
        let mut $s = Scene::$from();
        $change;
        let (verdict, why) = match $s.judged().0 {
            Verdict::Pass => ("pass".to_owned(), String::new()),
            Verdict::Void(why) => ("void".to_owned(), why),
            Verdict::Fail(point, why) => (format!("fail:{point}"), why),
        };
        assert_eq!(verdict, $want, "{}: {why}", $why);
        assert!(why.contains($why), "{}: {why}", $why);
    })*};
}

fn below() -> Held {
    Held {
        reads: 1,
        ..Held::default()
    }
}

fn other() -> Named {
    ("r".to_owned(), 4)
}

fn went(named: Named, by: &str, accepted: bool) -> Cut {
    let went = Some((named, by.to_owned()));
    Cut::Takeover { went, accepted }
}

fn burst(scene: &Scene) -> usize {
    let burst = |line: &Line| matches!(line, Line::Burst { .. });
    scene.load.iter().position(burst).unwrap()
}

#[test]
fn a_record_that_cannot_state_the_full_table_at_the_cut_is_void() {
    planted! { "void":
        killed |s| s.ring = Err("ring: 0 bytes".to_owned()) => "ring: 0 bytes";
        killed |s| s.ring().end = None => "no end of the owner";
        killed |s| (s.ring().full, s.ring().entries[1].1, s.ring().end) = (below(), below(), Some((20, below(), 520)))
            => "the declaration derives";
        killed |s| (s.ring().entries[1].1, s.ring().end) = (below(), Some((20, below(), 520))) => "below the full load";
        killed |s| s.ring().end = Some((100, full(), 600)) => "not the ring's last entry";
        killed |s| s.ring().end = Some((20, full(), 5)) => "ahead of the look";
        killed |s| s.ring().end = Some((20, full(), 1_000_021)) => "ns lie between";
        killed |s| s.ring().shut = Some((1, 0x4036)) => "a kill states a shut-out";
        taken |s| s.ring().shut = None => "no shut-out";
        taken |s| s.ring().shut = Some((2, 0x07 << 1)) => "no preempt abort";
        taken |s| s.ring().shut = Some((2, 0x83 << 1)) => "no preempt abort";
        taken |s| s.ring().shut = Some((2, 2 << 32)) => "no preempt abort";
        taken |s| s.ring().entries[2].0 = UNSET => "states no time";
        taken |s| s.ring().shut = Some((0, 0x4036)) => "no entry ahead";
        taken |s| s.ring().entries[1].1 = below() => "below the full load";
        taken |s| s.ring().entries[2].0 = 1_000_021 => "ns ahead of it";
        taken |s| s.ring().told = None => "no word of the former owner";
        taken |s| s.ring().told = Some((2, 30, full())) => "no word of the former owner";
        taken |s| s.ring().told = Some((0, 10, below())) => "the former owner's word stands";
        taken |s| s.ring().told = Some((0, 25, full())) => "behind the word";
        taken |s| s.cut = went(named(), "limit", true) => "left its hold by";
    }
}

#[test]
fn a_record_whose_inputs_disagree_or_leave_a_rule_unread_is_void() {
    planted! { "void":
        killed |s| s.ring().named = ("q".to_owned(), 3) => "the ring states the run";
        killed |s| s.open = Some((other(), "warm")) => "the open record states the run";
        taken |s| s.cut = went(other(), "signal", true) => "the went record states the run";
        killed |s| s.verifier.0 = other() => "the verification's log states";
        killed |s| s.verifier.1 = 2 => "the verification's log states";
        killed |s| s.ends.0 = "" => "not with the boundary silent";
        killed |s| s.ends.0 = "limit" => "not with the boundary silent";
        killed |s| s.ends.1 = "limit" => "not with the boundary verified";
        killed |s| s.load.push(told(9_999, "invalidate", (5, 1), "acked", 8_000)) => "pairs with no row";
        killed |s| s.load.push(told(KEYS + 3, "fill", (2, 2), "acked", 8_000)) => "pairs with no row";
        killed |s| { let burst = s.load.remove(burst(&s)); s.load.push(burst) } => "the load holds no burst";
        killed |s| { let at = burst(&s); s.load.drain(at + 5..at + 7); s.answers.insert(7, hit(1)) }
            => "for a kill, no acknowledged invalidation";
        taken |s| { let at = burst(&s); s.load.insert(at, sent(9_000, "invalidate", 11, 1)) }
            => "not each sent and acknowledged ahead of it";
        taken |s| { s.load.extend([sent(9_000, "invalidate", 11, 1), told(9_000, "invalidate", (11, 1), "acked", 8_000)]); s.answers.insert(11, probed(1, COVERED, "miss")) }
            => "not each sent and acknowledged ahead of it";
        taken |s| { s.load.push(sent(9_000, "invalidate", 11, 1)); s.answers.insert(11, missed()) }
            => "not each sent and acknowledged ahead of it";
        killed |s| { s.load.drain(2 * 1_318..2 * 1_333); s.answers.extend((1_318..1_333).map(|key| (key, missed()))) }
            => "no more than the 1319";
        killed |s| s.load.extend([sent(1, "fill", 0, 1), told(1, "fill", (0, 1), "acked", 8_000)])
            => "pairs with no row";
        killed |s| s.load.push(sent(9_000, "get", KEYS, 0)) => "names a key beyond the profile's";
        killed |s| s.answers.insert(KEYS, hit(1)) => "names a key beyond the profile's";
        killed |s| s.answers.retain(|key, _| *key != 9) => "key 9: the next owner's rows read []";
        killed |s| s.answers.insert(1, vec![("get", "error", 0)]) => "key 1: the next owner's rows read";
        killed |s| s.answers.insert(1, [hit(1), hit(1)].concat()) => "key 1: the next owner's rows read";
        killed |s| s.answers.insert(1, vec![("fill", "hit", 1)]) => "key 1: the next owner's rows read";
        killed |s| s.answers.insert(3, vec![("get", "miss", 0)]) => "key 3: the next owner's rows read";
        killed |s| s.answers.insert(3, probed(1, "unsent", "miss")) => r#"ending ("unsent", "miss")"#;
        killed |s| s.answers.insert(3, probed(1, "error", "miss")) => r#"key 3: the next owner's rows read a miss, with a fill of that version and the GET behind it ending ("error", "miss")"#;
        killed |s| s.answers.insert(3, probed(1, "refused", "miss")) => r#"ending ("refused", "miss")"#;
        killed |s| s.answers.insert(3, probed(1, "refused:RequestPressure", "miss")) => r#"ending ("refused", "miss")"#;
        killed |s| s.answers.insert(3, probed(1, "refused:Contended", "miss")) => r#"ending ("refused", "miss")"#;
        killed |s| s.answers.insert(3, probed(1, "refused:Covered behind the BEGIN", "miss")) => r#"ending ("refused", "miss")"#;
        killed |s| { s.load.extend([sent(9_000, "invalidate", 3, 2), told(9_000, "invalidate", (3, 2), "acked", 7_500)]); }
            => "key 3: the next owner's rows read";
        killed |s| s.answers.insert(6, probed(1, "acked", "hit")) => "key 6: the next owner's rows read";
        killed |s| s.answers.get_mut(&1).unwrap().push(("get", "open", 0)) => "has no end";
        killed |s| s.load.extend([sent(9_000, "get", 6, 0), stating(told(9_000, "get", (6, 0), "error", 7_500), None)])
            => "is a GET's end that states no bytes taken";
        killed |s| { s.load.push(stating(told(KEYS + 6, "fill", (4, 2), "acked", 8_000), whole(4, 2))); s.answers.insert(4, hit(2)) }
            => "or another end that states them";
    }
}

#[test]
fn each_broken_promise_fails_under_its_point() {
    planted! { "fail:2":
        killed |s| s.cut = Cut::Kill { signal: 15 } => "ended by signal 15";
        killed |s| s.cut = Cut::Kill { signal: 0 } => "ended by signal 0";
        taken |s| (s.cut, s.open, s.ends.1) = (went(named(), "signal", false), None, "")
            => "the successor's start was refused";
    }
    planted! { "fail:4":
        killed |s| s.answers.insert(1, missed()) => "a fill sent behind its acknowledgment is kept";
        killed |s| s.answers.insert(3, hit(1)) => "key 3, invalidated through 1, answers version 1";
        killed |s| s.answers.insert(3, probed(1, "acked", "miss")) => r#"key 3, invalidated through 1, answers a miss, with a fill of that version and the GET behind it ending ("acked", "miss")"#;
        killed |s| s.answers.insert(3, probed(1, COVERED, "hit")) => r#"ending ("covered", "hit")"#;
        killed |s| s.open = Some((named(), "cold")) => "open reads cold";
        killed |s| s.load.extend([sent(9_000, "get", 3, 0), told(9_000, "get", (3, 1), "hit", 7_500)])
            => "key 3 at version 1, below what it acknowledged or served ahead of that GET";
        killed |s| s.load.extend([sent(9_000, "get", 2, 0), told(9_000, "get", (2, 1), "hit", 7_500)])
            => "key 2 at version 1, below what it acknowledged or served ahead of that GET";
        killed |s| {
            s.load.extend([sent(9_000, "get", 4, 0), told(9_000, "get", (4, 2), "hit", 7_500), sent(9_001, "get", 4, 0), told(9_001, "get", (4, 1), "hit", 7_600), told(KEYS + 6, "fill", (4, 2), "acked", 8_000)]);
            s.answers.insert(4, hit(2));
        } => "key 4 at version 1, below what it acknowledged or served ahead of that GET";
        killed |s| { s.load.push(told(KEYS + 6, "fill", (4, 2), "acked", 8_000)); s.answers.extend([(2, hit(1)), (4, hit(2))]) }
            => "a fill sent behind its acknowledgment is kept";
        killed |s| { s.load.extend([told(KEYS + 6, "fill", (4, 2), "acked", 8_000), sent(9_000, "invalidate", 2, 2)]); s.answers.extend([(2, hit(1)), (4, hit(2))]) }
            => "a fill sent behind its acknowledgment is kept";
        killed |s| s.answers.iter_mut().for_each(|(key, rows)| if ![3, 7].contains(key) { *rows = missed() })
            => "1334 fills are lost or were sent behind the first lost fill's acknowledgment and acknowledged or served, more than the 1319";
        killed |s| {
            let refill = |seq, key, version| [sent(seq, "fill", key, version), told(seq, "fill", (key, version), "acked", 7_500)];
            s.load.extend(refill(9_000, 5, 2));
            s.load.extend((2..=1_324).flat_map(|version| refill(9_000 + version, 15, version)));
            s.load.extend([sent(11_000, "invalidate", 15, 1_324), told(11_000, "invalidate", (15, 1_324), "acked", 7_600)]);
            s.answers.insert(15, probed(1_324, COVERED, "miss"));
        } => "1324 fills are lost or were sent behind the first lost fill's acknowledgment and acknowledged";
        killed |s| {
            let refill = |seq, key, version| [sent(seq, "fill", key, version), told(seq, "fill", (key, version), "acked", 7_500)];
            s.load.extend(refill(9_000, 5, 2));
            s.load.extend([sent(9_002, "fill", 15, 2), told(9_002, "fill", (15, 2), "error", 7_500), sent(10_900, "get", 15, 0), told(10_900, "get", (15, 2), "hit", 7_500)]);
            s.load.extend((3..=1_320).flat_map(|version| refill(9_000 + version, 15, version)));
            s.load.extend([sent(11_000, "invalidate", 15, 1_320), told(11_000, "invalidate", (15, 1_320), "acked", 7_600)]);
            s.answers.insert(15, probed(1_320, COVERED, "miss"));
        } => "1320 fills are lost or were sent behind the first lost fill's acknowledgment and acknowledged or served";
        killed |s| { s.answers.extend((13..KEYS).map(|key| (key, missed()))); s.answers.insert(2, hit(1)) }
            => "1321 fills are lost or were sent behind the first lost fill's acknowledgment and acknowledged";
        killed |s| { s.ring().end = None; s.answers.insert(3, hit(1)) }
            => "also void: the ring states no end of the owner";
    }
    planted! { "fail:5":
        killed |s| s.answers.insert(2, vec![("get", "mismatched", 0)]) => "bytes of no whole version";
        killed |s| {
            s.load[2 * 6 + 1] = told(7, "fill", (6, 1), "refused", 6);
            s.answers.insert(6, vec![("get", "miss", 0), ("fill", "acked", 1), ("get", "mismatched", 0)]);
        } => "key 6, invalidated through 0, answers bytes of no whole version";
        killed |s| s.answers.insert(3, vec![("get", "miss", 0), ("fill", COVERED, 1), ("get", "mismatched", 0)])
            => "key 3, invalidated through 1, answers bytes of no whole version";
        killed |s| {
            let last = s.load.len() - 1;
            s.load.splice(last..last, [sent(9_000, "get", 4, 0), told(9_000, "get", (4, 2), "hit", 7_500)]);
            s.load.push(told(KEYS + 6, "fill", (4, 2), "acked", 8_000));
            s.answers.insert(4, hit(2));
        } => "the former owner served key 4 at version 2, which no fill sent ahead of that hit";
        killed |s| s.answers.insert(2, hit(9)) => "answers version 9, which no fill sent";
        killed |s| s.answers.insert(9, hit(2)) => "key 9, invalidated through 0, answers version 2, which no fill sent";
        killed |s| { s.load.extend([sent(9_000, "fill", 5, 2), told(9_000, "fill", (5, 2), "refused", 7_500)]); s.answers.insert(5, hit(2)) }
            => "answers version 2, which no fill sent";
        killed |s| s.load.extend([sent(9_000, "get", 4, 0), told(9_000, "get", (4, 2), "hit", 7_500), told(KEYS + 6, "fill", (4, 2), "refused", 8_000)])
            => "the former owner served key 4 at version 2, whose fill it refused or the client never sent";
        killed |s| s.load.extend([sent(9_000, "get", 4, 0), told(9_000, "get", (4, 2), "hit", 7_500), told(KEYS + 6, "fill", (4, 2), "unsent", 8_000)])
            => "the former owner served key 4 at version 2, whose fill it refused or the client never sent";
        killed |s| s.load.extend([sent(9_000, "get", 6, 0), told(9_000, "get", (6, 5), "hit", 7_500)])
            => "the former owner served key 6 at version 5, which no fill sent";
        killed |s| s.load.extend([sent(9_000, "get", 6, 0), told(9_000, "get", (6, 0), "mismatched", 7_500)])
            => "the former owner served key 6 at version 0, with bytes of no whole version";
        killed |s| s.took.insert(2, part(2, 2, 1_024)) => "key 2, invalidated through 0, answers bytes of no whole version";
        killed |s| s.took.insert(3, part(7, 1, 1_024)) => "key 3, invalidated through 1, answers bytes of no whole version";
        killed |s| { s.answers.insert(3, vec![("get", "miss", 1), ("fill", COVERED, 1), ("get", "miss", 0)]); s.took.insert(3, part(7, 1, 1_024)) }
            => "key 3, invalidated through 1, answers bytes of no whole version";
        killed |s| s.load.extend([sent(9_000, "get", 1, 0), stating(told(9_000, "get", (1, 1), "hit", 7_500), whole(5, 1))])
            => "the former owner served key 1 at version 1, with bytes of no whole version";
        killed |s| s.load.extend([sent(9_000, "get", 6, 0), stating(told(9_000, "get", (6, 1), "error", 7_500), part(7, 1, 1_024))])
            => "the former owner served key 6 at version 1, with bytes of no whole version";
        killed |s| s.load.extend([sent(9_000, "get", 6, 0), stating(told(9_000, "get", (6, 2), "error", 7_500), part(6, 2, 1_024))])
            => "the former owner served key 6 at version 2, with bytes of no whole version";
        killed |s| s.load.extend([sent(9_000, "get", 6, 0), stating(told(9_000, "get", (6, 1), "miss", 7_500), Some((8_241, NOTHING.to_owned())))])
            => "the former owner served key 6 at version 1, with bytes of no whole version";
        killed |s| s.load.extend([sent(9_000, "get", 6, 0), stating(told(9_000, "get", (6, 0), "miss", 7_500), Some((0, sha256_of(b"a"))))])
            => "the former owner served key 6 at version 0, with bytes of no whole version";
    }
}

#[test]
fn a_get_short_of_a_hit_passes_with_the_opening_bytes_of_a_sent_version() {
    let mut scene = Scene::killed();
    scene.load.extend([
        sent(9_000, "get", 4, 0),
        stating(
            told(9_000, "get", (4, 2), "error", 7_500),
            part(4, 2, 1_024),
        ),
        sent(9_001, "get", 4, 0),
        stating(told(9_001, "get", (4, 2), "error", 7_600), whole(4, 2)),
    ]);
    let rows = vec![("get", "miss", 1), ("fill", COVERED, 1), ("get", "miss", 0)];
    scene.answers.insert(3, rows);
    scene.took.insert(3, part(3, 1, 1_024));
    assert_eq!(scene.judged().0, Verdict::Pass);
}

#[test]
fn a_log_of_the_first_form_is_void_by_its_form() {
    let scene = Scene::killed();
    let (load, verify) = scene.logs();
    let first = |log: &str| log.replacen(r#""form":2,"#, "", 1);
    let void = |verdict: Verdict, log: &str| {
        let why = format!("the {log} log is of form 1 and the judge reads form 2");
        assert_eq!(verdict, Verdict::Void(why));
    };
    void(scene.judged_over(&first(&load), &verify).0, "load's");
    void(
        scene.judged_over(&load, &first(&verify)).0,
        "verification's",
    );
}

/// A class of 4,294,967,344 bytes admits a GET's end that states 2,147,483,648 bytes of a sent version. That
/// length exceeds the judge's budget of 1,073,741,824 bytes, so the record reads void ahead of any generation.
#[test]
fn a_record_that_states_more_bytes_than_the_judge_generates_is_void() {
    let mut scene = Scene::killed();
    let stated = Some((1 << 31, NOTHING.to_owned()));
    scene.load.extend([
        sent(9_000, "get", 6, 0),
        stating(told(9_000, "get", (6, 1), "error", 7_500), stated),
    ]);
    let (load, verify) = scene.logs();
    let wide = |log: &str| log.replacen("[48,8192]", "[48,4294967296]", 1);
    let verdict = scene.judged_over(&wide(&load), &wide(&verify)).0;
    let why = "the load's log's GETs state more bytes than the 1073741824 that the judge generates";
    assert_eq!(verdict, Verdict::Void(why.to_owned()));
}

/// Version 2 of key 2 is the last fill acknowledged. Its loss passes while no fill sent behind its
/// acknowledgment is kept, and an invalidation that the client sent excuses a miss of its key.
#[test]
fn the_last_acknowledged_fills_may_be_missing_and_are_counted_with_their_time() {
    let mut scene = Scene::killed();
    scene.answers.insert(4, hit(2));
    assert_eq!(
        scene.judged(),
        (Verdict::Pass, Scene::killed().judged().1),
        "a fill in flight landed"
    );
    scene.answers.extend([(2, hit(1)), (4, hit(1))]);
    let (verdict, judged) = scene.judged();
    let lost = vec![(2, 2, 1, 2_000)];
    assert_eq!((verdict, judged.lost), (Verdict::Pass, lost));
    scene.answers.insert(2, missed());
    let missed = scene.judged().0;
    assert!(
        matches!(missed, Verdict::Fail(4, _)),
        "version 1 of key 2 is no tail: {missed:?}"
    );
    scene.load.push(sent(9_000, "invalidate", 2, 2));
    let (verdict, judged) = scene.judged();
    assert_eq!((verdict, judged.lost), (Verdict::Pass, vec![]));
}

/// The hold's went record states the run, the cycle and `signal` to the judge's reader, and `held` goes out
/// ahead of the wait. The word stands in the hold's socket before the park, so the park returns at once.
#[test]
fn a_hold_writes_the_went_record_that_the_judge_reads() {
    let setup = owner_setup();
    let teller = UdpSocket::bind("127.0.0.1:0").unwrap();
    let tell = teller.local_addr().unwrap();
    let text = format!(
        r#"{{"listen":"127.0.0.1:0","peer":"127.0.0.1:9","rated":{RATED},"hold":{{"bind":"127.0.0.1:0","tell":"{tell}","wait_ms":900}}}}"#
    );
    let stated = serde_json::from_str(&text).unwrap();
    let hold = super::hold_of(&setup.state, 1, (&stated, &named()))
        .unwrap()
        .unwrap();
    let to = hold.socket.local_addr().unwrap();
    teller.send_to(&super::word("full", &named()), to).unwrap();
    hold.park();
    let mut taken = [0; 16];
    teller
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let (len, _) = teller.recv_from(&mut taken).unwrap();
    assert_eq!(&taken[..len], b"held r 3");
    let went = std::fs::read_to_string(setup.state.join("cell-cut-went.1")).unwrap();
    let read = super::commands::stated_by(&went, "by");
    assert_eq!(read, Ok((named(), "signal".to_owned())));
}

/// A sampling wrapper over a simulated device, on a thread whose arming holds a ring with `hooks`.
fn sampled(
    hooks: (Option<At>, Option<At>),
    full: Held,
) -> (
    Sampled<SimDisk>,
    SimControl,
    std::path::PathBuf,
    (Setup, super::Arming),
) {
    let (ring, path, setup) = ring(full, hooks.0, hooks.1);
    let text = format!(
        r#"{{"listen":"127.0.0.1:0","peer":"127.0.0.1:9","fills":7,"rated":{RATED},"ring":{{"end_fulls":null,"tell":null}}}}"#
    );
    let stated = serde_json::from_str(&text).unwrap();
    let planned = super::planned(&stated).unwrap();
    let armed = super::arming(super::Armed {
        listen: stated.listen,
        peer: stated.peer,
        shape: planned.0,
        puts: stated.rated.puts,
        fills: stated.fills,
        open_writes: planned.1,
        ring: Some(Rc::new(ring)),
        hold: None,
    });
    super::laid(4096);
    let (disk, control) = sim(SimConfig {
        seed: 7,
        capacity: 1 << 18,
        queue_depth: 8,
        max_transfer: 8192,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    });
    (Sampled::new(disk), control, path, (setup, armed))
}

/// A pick of the driver that unwinds under the full load reaches the ring and ends no cut. Two writes are open, and the
/// driver gives one of them and unwinds, so one is open at that poll, which is the full load. The ring states the poll,
/// and neither hook runs, although the word and, in the first row, the kill are due at the first full poll. The caller
/// holds the write that ended, and the next pick is the cut's. In the second row the kill is due at the second full poll
/// and comes behind two picks that returned: a ring that counted the failed one would kill a poll early. A relay that
/// ran the ring's hooks there would kill its process inside a failed pick, and the check of the cut would read a whole
/// one.
#[test]
fn a_pick_that_unwinds_under_the_full_load_stands_in_the_ring_and_fires_no_hook() {
    let one = Held {
        writes: 1,
        ..Held::default()
    };
    for (due, kills) in [(1, &[1][..]), (2, &[0, 1])] {
        let ((tell, told), (end, ends)) = (counting(0), counting(due));
        let (mut disk, control, path, _armed) = sampled((Some(tell), Some(end)), one);
        let arena = gate_fixture::arena();
        let buffers = [1, 2].map(|_| arena.acquire(PoolKind::ReadResponse).unwrap());
        let tokens = [1, 2].map(CommandToken::from_raw);
        for (token, buffer) in tokens.into_iter().zip(&buffers) {
            let device = DeviceRange::new(4096 * token.raw(), 4096).unwrap();
            // SAFETY: The case holds each buffer past the pick that hands on its write, and gives it to that write alone.
            // The simulated device reads it during driver and control calls on this thread.
            unsafe { disk.submit_write(token, device, buffer.range(4096).unwrap()) }.unwrap();
        }
        let mut sink = Vec::with_capacity(8);
        let mut picked = |disk: &mut Sampled<SimDisk>| {
            let pick = || disk.pick_completions(&mut CompletionSink::new(&mut sink, 8));
            let returned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(pick)).is_ok();
            let tokens: Vec<u64> = sink.iter().map(|done| done.token.raw()).collect();
            (returned, tokens)
        };
        control.post(tokens[0]);
        control.unwind_next(Some(Unwind::Pushed));
        assert_eq!(picked(&mut disk), (false, vec![1]));
        let failed = stated(&path);
        let entries: Vec<Held> = failed.entries.iter().map(|(_, held)| *held).collect();
        assert_eq!((entries, told.get(), ends.get()), (vec![one], 0, 0));
        assert_eq!((failed.told, failed.end), (None, None));
        for killed in kills {
            assert_eq!(picked(&mut disk), (true, vec![1]));
            assert_eq!((told.get(), ends.get()), (1, *killed), "due at {due}");
        }
        assert_eq!(stated(&path).end.map(|(_, held, _)| held), Some(one));
        control.post(tokens[1]);
        assert_eq!(picked(&mut disk), (true, vec![1, 2]));
    }
}

/// A pick that unwinds below the full load ends the standing stretch as one that returns does. The load is full at 1 us,
/// one write short at 2 us by a pick that unwound, and full again at 301 us. The 299 us between are more than a stretch
/// passes over, so the word of a 300 us stretch is due at 601 us. A ring that left the time of the failed poll out would
/// send it at 301 us.
#[test]
fn a_failed_pick_below_the_full_load_ends_the_stretch_of_the_word() {
    let (tell, told) = counting(300_000);
    let (ring, path, _setup) = ring(full(), Some(tell), None);
    for (token, kind) in [(1, Kind::Read), (2, Kind::Read), (3, Kind::Write)] {
        ring.submitted(token, kind);
    }
    ring.looked(1_000, &[], false);
    _ = ring.entered(2_000, &[ended(3, DONE)], false);
    ring.submitted(4, Kind::Write);
    ring.looked(301_000, &[], false);
    assert_eq!(told.get(), 0, "a stretch that began at 301 us");
    ring.looked(601_000, &[], false);
    assert_eq!(told.get(), 1);
    assert_eq!(stated(&path).told, Some((3, 601_000, full())));
}

/// A write list that the driver took is one open command of the ring, whatever its pieces: a payload write at or beyond
/// the prefix, and a metadata command below it. One that the driver refuses counts as none.
#[test]
fn a_write_list_stands_in_the_ring_as_one_command_of_its_kind() {
    let (mut disk, control, path, _armed) = sampled((None, None), full());
    let arena = gate_fixture::arena();
    let buffers = [0; 3].map(|_| arena.acquire(PoolKind::ReadResponse).unwrap());
    let ranges = buffers.each_ref().map(|buffer| buffer.range(4096).unwrap());
    let mut listed = |token: u64, start: u64, pieces: &[DmaRange]| {
        let bytes = 4096 * u32::try_from(pieces.len()).unwrap();
        let device = DeviceRange::new(start, bytes).unwrap();
        // SAFETY: The case holds the buffers of `pieces` past the pick that hands on the write, and gives each to one
        // accepted write alone. The simulated device reads them during driver and control calls on this thread, and keeps
        // none of a write that it refuses.
        unsafe { disk.submit_write_list(CommandToken::from_raw(token), device, pieces) }
    };
    assert!(
        listed(1, 16384, &ranges).is_err(),
        "past the device's transfer"
    );
    assert_eq!(listed(2, 8192, &ranges[..2]), Ok(()));
    assert_eq!(listed(3, 0, &ranges[2..]), Ok(()));
    let mut sink = Vec::with_capacity(8);
    disk.pick_completions(&mut CompletionSink::new(&mut sink, 8));
    control.tick(64);
    disk.pick_completions(&mut CompletionSink::new(&mut sink, 8));
    assert_eq!(sink.len(), 2, "both lists end ahead of their buffers' drop");
    let entries: Vec<Held> = (stated(&path).entries.iter())
        .map(|(_, held)| *held)
        .collect();
    let open = Held {
        writes: 1,
        metadata: 1,
        ..Held::default()
    };
    assert_eq!(entries, [open, Held::default()]);
}

/// A successor held behind its Register stands in the former owner's next Report, which retires that owner ahead of
/// its full table. The Report that a takeover takes first is held by nothing.
#[test]
fn a_hold_parks_at_the_register_and_a_preempt_behind_it_parks_no_second_time() {
    let setup = owner_setup();
    let teller = UdpSocket::bind("127.0.0.1:0").unwrap();
    teller.set_nonblocking(true).unwrap();
    let tell = teller.local_addr().unwrap();
    let text = format!(
        r#"{{"listen":"127.0.0.1:0","peer":"127.0.0.1:9","rated":{RATED},"hold":{{"bind":"127.0.0.1:0","tell":"{tell}","wait_ms":1}}}}"#
    );
    std::fs::write(setup.state.join(super::ARMING), text).unwrap();
    let _armed = super::armed_in(&setup.state, 1, &named()).unwrap();
    let arena = gate_fixture::arena();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let memory = buffer.range(4096).unwrap();
    let config = SimConfig {
        seed: 7,
        capacity: 1 << 18,
        queue_depth: 4,
        max_transfer: 4096,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let mut disk = Sampled::new(sim(config).0);
    let mut held = |command| {
        // SAFETY: The simulated driver takes no reservation command, so it keeps neither `memory` nor the token.
        let submitted =
            unsafe { disk.submit_reservation(CommandToken::from_raw(1), command, memory) };
        assert!(submitted.is_err(), "{submitted:?}");
        let mut taken = [0; 16];
        let heard = teller.recv_from(&mut taken).ok();
        heard.map(|(len, _)| taken[..len].to_vec())
    };
    let own = gate_fixture::own();
    let former = Pair {
        exhid: Exhid::new([2; 16]).unwrap(),
        key: Key::new(Epoch::new(1).unwrap(), Incarnation::new(2).unwrap()),
    };
    let entries = [(1, true, former), (2, false, own)].map(|(cntlid, holder, pair)| Registrant {
        cntlid,
        holder,
        pair,
    });
    let report = Report {
        submitted_at: 0,
        rtype: ReservationType::ExclusiveAccess,
        regctl: 2,
        entries: &entries,
    };
    let bounds = gate_fixture::bounds_of(gate_fixture::limits());
    let preempt = LineagePreempt::resolve(&report, &[former], &[former], own, &bounds).unwrap();
    assert_eq!(held(ReservationCommand::Report { not_before: 0 }), None);
    let register = ReservationCommand::Register { new: own.key };
    assert_eq!(held(register), Some(b"held r 3".to_vec()));
    assert_eq!(held(ReservationCommand::PreemptLineage(preempt)), None);
}

/// `cut_check` over the files of one kill: 0 for a pass, 1 for a failure, 3 for a void record and 2 for an
/// input it lacks. A refused successor needs no open record and no verification and fails under point 2.
#[test]
fn cut_check_exits_by_its_verdict() {
    let derived = Held {
        reads: 34,
        writes: 11,
        ..Held::default()
    };
    let (ring, path, setup) = ring(derived, None, Some(counting(1).0));
    for token in 0..45 {
        ring.submitted(token, [Kind::Read, Kind::Write][usize::from(token >= 34)]);
    }
    ring.looked(super::ring::now_ns(), &[], false);
    drop(ring);
    let (load, verify) = Scene::killed().logs();
    let write = |name: &str, text: &str| {
        let path = setup.state.join(name);
        std::fs::write(&path, text).unwrap();
        path.into_os_string()
    };
    let record = format!(r#"{{"listen":"127.0.0.1:0","peer":"127.0.0.1:9","rated":{RATED}}}"#);
    let set: BTreeMap<&str, std::ffi::OsString> = [
        ("KIND", "kill".into()),
        ("SIGNAL", "9".into()),
        ("RING", path.into_os_string()),
        ("RECORD", write("record", &record)),
        ("LOG", write("load", &load)),
        ("VERIFIED", write("verify", &verify)),
        (
            "OPEN",
            write("open", r#"{"run":"r","cycle":3,"open":"warm","ordinal":2}"#),
        ),
    ]
    .into();
    let exit = |changed: &[(&'static str, Option<std::ffi::OsString>)]| {
        let mut set = set.clone();
        for (name, value) in changed {
            match value {
                Some(value) => set.insert(name, value.clone()),
                None => set.remove(name),
            };
        }
        let var = |name: &str| set.get(name.strip_prefix("KESTRIKE_CELL_CUT_")?).cloned();
        super::commands::check_command(&var)
    };
    assert_eq!(exit(&[]), 0);
    let cold = write("cold", r#"{"run":"r","cycle":3,"open":"cold"}"#);
    assert_eq!(exit(&[("OPEN", Some(cold))]), 1);
    let other = write("other", r#"{"run":"r","cycle":4,"open":"warm"}"#);
    assert_eq!(exit(&[("OPEN", Some(other))]), 3);
    assert_eq!(
        exit(&[("SIGNAL", None)]),
        2,
        "an unstated signal is no wrong signal"
    );
    assert_eq!(exit(&[("RECORD", None)]), 2);
    let refused = [
        ("KIND", Some("takeover".into())),
        ("ACCEPTED", Some("0".into())),
        ("OPEN", None),
        ("VERIFIED", None),
    ];
    assert_eq!(exit(&refused), 1);
}

fn client_read(fragment: &[u8], fetched: Fetched) -> (Outcome, u64, (u64, String)) {
    let classes = [Class {
        metadata: 48,
        body: 8_192,
    }];
    let request = Request {
        op: Op::Get,
        key: 6,
        version: 0,
        class: 0,
    };
    let shape = (&classes[..], limits(&classes));
    let late = super::super::instants::given_late();
    let mut stage = Stage::of(request, shape, 1, 0, late).expect("a GET's stage");
    let Stage::Get(getting) = &mut stage else {
        panic!("a GET's stage");
    };
    getting.took((48, 8_192), 0, fragment);
    let step = getting.ended(fetched, None);
    let outcome = step.outcome.expect("an end");
    read_as((1, 8_240, 2), 6, &stage, (outcome, &step))
}

/// The client's own steps over a GET of key 6 whose first fragment holds key 7's bytes: an end by a fetch error
/// or by a missing reply reads `mismatched`. A client that hands its taken bytes on at every end reads `error`
/// there, since the empty remainder is a prefix of every version.
#[test]
fn a_get_that_took_bytes_of_no_version_reads_mismatched_at_every_end() {
    let whole = content(1, 6, 2, 8_240);
    let other = content(1, 7, 2, 8_240);
    let failed = Fetched::Incomplete(Status::DeviceError);
    let took = |bytes: &[u8]| (bytes.len() as u64, sha256_of(bytes));
    let torn = (Outcome::Mismatched, 0, took(&other[..1_024]));
    assert_eq!(client_read(&other[..1_024], failed), torn);
    assert_eq!(client_read(&other[..1_024], Fetched::Missing), torn);
    let part = (Outcome::Error, 2, took(&whole[..1_024]));
    assert_eq!(client_read(&whole[..1_024], failed), part);
    let hit = (Outcome::Hit, 2, took(&whole));
    assert_eq!(client_read(&whole, Fetched::Complete), hit);
    let wrong = (Outcome::Mismatched, 0, took(&other));
    assert_eq!(client_read(&other, Fetched::Complete), wrong);
    let nothing = (Outcome::Miss, 0, (0, NOTHING.to_owned()));
    assert_eq!(client_read(&[], Fetched::Missing), nothing);
}

#[test]
fn the_judge_reads_the_lines_the_client_writes_for_a_get() {
    let whole = content(1, 6, 2, 8_240);
    let other = content(1, 7, 2, 8_240);
    let judged = |ends: Vec<(Outcome, u64, (u64, String))>| {
        let mut scene = Scene::killed();
        scene.load.push(sent(9_000, "fill", 6, 2));
        scene.answers.insert(6, hit(2));
        for (seq, (outcome, version, took)) in (9_001..).zip(ends) {
            let end = told(seq, "get", (6, version), outcome.word(), 7_500);
            scene
                .load
                .extend([sent(seq, "get", 6, 0), stating(end, Some(took))]);
        }
        scene.judged().0
    };
    let hit = client_read(&whole, Fetched::Complete);
    let cut = client_read(&whole[..1_024], Fetched::Incomplete(Status::DeviceError));
    assert_eq!(judged(vec![hit, cut]), Verdict::Pass);
    let (word, _, took) = client_read(&other, Fetched::Complete);
    assert_eq!(word, Outcome::Mismatched);
    let relabeled = judged(vec![(Outcome::Hit, 2, took)]);
    let why = "the former owner served key 6 at version 2, with bytes of no whole version";
    assert!(
        matches!(&relabeled, Verdict::Fail(5, reason) if reason.contains(why)),
        "{relabeled:?}"
    );
}

/// The readback ends ahead of its first datagram over a load log cut behind its last row, and goes on to its
/// session over the whole log, where its limit of 0 seconds ends it.
#[test]
fn a_readback_refuses_a_load_log_with_no_closing_line() {
    let setup = owner_setup();
    let whole = log(&(named(), 1), &Scene::killed().load, "silent");
    let cut = whole.rsplit_once('\n').unwrap().0;
    let ran = |name: &str, text: &str| {
        let verify = setup.state.join(format!("{name}.load"));
        std::fs::write(&verify, text).unwrap();
        super::load::run(&super::load::Given {
            named: named(),
            bind: "127.0.0.1:0".parse().unwrap(),
            owner: "127.0.0.1:9".parse().unwrap(),
            log: setup.state.join(name),
            seed: 1,
            keys: KEYS,
            class: Class {
                metadata: 48,
                body: 8_192,
            },
            gets: 8,
            puts: 4,
            fills: 0,
            control: None,
            steady_ms: 0,
            limit_s: 0,
            verify: Some(verify),
        })
    };
    let unclosed = Err("the load's log ends with no boundary line".to_owned());
    assert_eq!(ran("cut", cut), unclosed);
    let first = whole.replacen(r#""form":2,"#, "", 1);
    assert_ne!(first, whole);
    let other_form = Err("the load's log is of form 1 and the readback reads form 2".to_owned());
    assert_eq!(ran("first", &first), other_form);
    assert_eq!(
        ran("whole", &whole),
        Err("the client ended by limit".to_owned())
    );
}

#[test]
fn a_hit_is_credited_by_the_bytes_its_line_states() {
    let read = |took: Option<(u64, String)>| {
        let mut scene = Scene::killed();
        scene.took.insert(2, took);
        scene.judged().0
    };
    let read = [read(whole(3, 2)), read(whole(2, 1)), read(None)];
    let wrong = "key 2, invalidated through 0, answers bytes of no whole version";
    let failed =
        |verdict: &Verdict| matches!(verdict, Verdict::Fail(5, why) if why.contains(wrong));
    assert!(failed(&read[0]), "the bytes of key 3: {read:?}");
    assert!(failed(&read[1]), "the bytes of version 1: {read:?}");
    assert!(
        matches!(&read[2], Verdict::Void(why) if why.contains("states no bytes taken")),
        "no bytes stated: {read:?}"
    );
}
