use std::cell::Cell;
use std::collections::BTreeMap;
use std::net::UdpSocket;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::judge::{Cut, Evidence, Judged, Verdict, judge, most_lost};
use super::load::Line;
use super::ring::{At, ENTRIES, Held, Kind, LEN, Named, Ring, Stated, UNSET};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::net::owner_tests::packet_arena;
use crate::net::{Datagrams, MAX_PAYLOAD_SLICES, Outgoing, PacketPool, Payload, PeerId, Received};
use crate::storage::{CommandToken, Completion, DeviceStatus, PoolKind};

const DONE: DeviceStatus = DeviceStatus::Nvme(0);
const PREEMPTED: DeviceStatus = DeviceStatus::Nvme(0x4000 | (0x1b << 1));
/// More keys than a cut can take fills: [`most_lost`] is 332.
const KEYS: u64 = 344;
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

fn counting(fulls: u64) -> (At, Rc<Cell<u32>>) {
    let calls = Rc::new(Cell::new(0));
    let counted = Rc::clone(&calls);
    let hook = Box::new(move || counted.set(counted.get() + 1));
    (At { fulls, hook }, calls)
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

/// Only full polls count toward the hook thresholds: the first triggers tell and the second triggers end.
#[test]
fn an_armed_end_fires_at_its_full_poll_and_states_that_poll() {
    let ((tell, told), (end, ends)) = (counting(1), counting(2));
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
    let ((tell, told), (end, ends)) = (counting(1), counting(1));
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

/// The writer keeps the last `ENTRIES` polls. Behind `ENTRIES + 4` polls the first kept index is 4, the
/// word's entry 4,095 is overwritten, and the judge reads the word from the header.
#[test]
fn a_wrapped_ring_keeps_its_last_polls_and_is_judged_by_their_indices() {
    let (tell, _told) = counting(ENTRIES as u64);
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
        (
            Some((ENTRIES as u64 - 1, 4_195, full())),
            Some((last, 0x4036))
        )
    );
    let mut scene = Scene::taken();
    scene.ring = Ok(stated);
    let (verdict, judged) = scene.judged();
    assert_eq!(verdict, Verdict::Pass);
    let times = (judged.told_to_shut_ns, judged.ahead_to_shut_ns);
    assert_eq!(times, (Some(5_000 - 4_195), Some(5_000 - 4_198)));
}

/// The expected counts are those `docs/sizing.md` states under a stated rate for queues of 192 and of 48.
#[test]
fn the_cut_s_shape_is_the_plan_s_rule_under_the_granted_queue() {
    let table = |queue| {
        let plan = super::derived(queue, 16_000, 4_194_304_000).unwrap();
        let shape = plan.shape;
        let reads = (shape.read_commands, plan.gets);
        (
            shape.table_depth,
            reads,
            plan.open_writes,
            shape.metadata_commands,
        )
    };
    assert_eq!(table(192), (192, (128, 128), 32, 1));
    assert_eq!(table(48), (48, (34, 34), 11, 1));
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
    assert_eq!((stated.full, super::full_of(&text)), (derived, Ok(derived)));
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
    Line::Sent {
        seq,
        op: op.to_owned(),
        key,
        version,
        at_ns: seq,
    }
}

fn told(seq: u64, op: &str, (key, version): (u64, u64), out: &str, at_ns: u64) -> Line {
    Line::Ended {
        seq,
        op: op.to_owned(),
        key,
        version,
        out: out.to_owned(),
        at_ns,
    }
}

/// A log of `rows` under the profile of `named` and `seed`, with the boundary `end` where that is not empty.
fn log((named, seed): &(Named, u64), verify: Option<u64>, rows: &[Line], end: &str) -> String {
    let profile = Line::Profile {
        run: named.0.clone(),
        cycle: named.1,
        seed: *seed,
        keys: KEYS,
        class: (48, 8192),
        verify,
        at_ns: 0,
    };
    let boundary = Line::Boundary {
        word: end.to_owned(),
        at_ns: 0,
    };
    let lines = [&profile].into_iter().chain(rows);
    let lines = lines.chain((!end.is_empty()).then_some(&boundary));
    let text: Vec<String> = lines
        .map(|line| serde_json::to_string(line).unwrap())
        .collect();
    text.join("\n")
}

struct Scene {
    load: Vec<Line>,
    /// Each key's answer of the next owner, and the run and seed its log states.
    answers: BTreeMap<u64, (&'static str, u64)>,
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
        let mut answers: BTreeMap<_, _> = (0..KEYS).map(|key| (key, ("hit", 1))).collect();
        answers.extend([(2, ("hit", 2)), (3, ("miss", 0)), (7, ("miss", 0))]);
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
            verifier: (named(), 1),
            ends: ("silent", "verified"),
            ring: Ok(ring),
            cut: Cut::Kill { signal: 9 },
            open: Some((named(), "warm")),
        }
    }

    /// A takeover: the former owner's word at entry 0, and its shut-out at entry 2 by a preempt abort.
    fn taken() -> Self {
        let mut scene = Self::killed();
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
        let answer = |(at, (key, (out, version))): (usize, (&u64, &(&str, u64)))| {
            let seq = at as u64;
            [
                sent(seq, "get", *key, 0),
                told(seq, "get", (*key, *version), out, 9_000),
            ]
        };
        let verify: Vec<Line> = self.answers.iter().enumerate().flat_map(answer).collect();
        let load = log(&(named(), 1), None, &self.load, self.ends.0);
        (load, log(&self.verifier, Some(64), &verify, self.ends.1))
    }

    fn judged(&self) -> (Verdict, Judged) {
        let (load, verify) = self.logs();
        judge(&Evidence {
            load: &load,
            verify: &verify,
            ring: self.ring.clone(),
            full: full(),
            cut: self.cut.clone(),
            open: self.open.clone(),
        })
    }
}

/// 8 blocks of 3,980 payload bytes hold 331 whole records of 96 bytes, and one record more ends in the first.
#[test]
fn a_cut_whose_records_and_answers_agree_with_what_the_client_was_told_passes() {
    assert_eq!((crate::storage::delta_room(), most_lost()), (3_980, 332));
    let (verdict, judged) = Scene::killed().judged();
    assert_eq!(verdict, Verdict::Pass);
    assert_eq!(
        (judged.open, judged.look_to_signal_ns),
        (Some(full()), Some(500))
    );
    let counts = |counts: super::judge::Counts| (counts.fills, counts.invalidations, counts.hits);
    assert_eq!(
        (counts(judged.acked), counts(judged.burst)),
        ((KEYS + 1, 2, 2), (1, 1, 1))
    );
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
        killed |s| { let at = burst(&s); s.load.drain(at + 5..at + 7); s.answers.insert(7, ("hit", 1)) }
            => "the load holds no burst";
        killed |s| { s.load.drain(2 * 331..2 * 344); s.answers.extend((331..344).map(|key| (key, ("miss", 0)))) }
            => "no more than the 332";
        killed |s| s.answers.retain(|key, _| *key != 9) => "key 9: the next owner's answer reads None";
        killed |s| s.answers.insert(1, ("error", 0)) => "key 1: the next owner's answer reads";
        killed |s| s.open = None => "the next owner left no open record";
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
        killed |s| s.answers.insert(1, ("miss", 0)) => "a fill sent behind its acknowledgment is kept";
        killed |s| s.answers.insert(3, ("hit", 1)) => "at or below its acknowledged invalidation";
        killed |s| s.open = Some((named(), "cold")) => "open reads cold";
        killed |s| s.load.extend([sent(9_000, "get", 3, 0), told(9_000, "get", (3, 1), "hit", 7_500)])
            => "an invalidation acknowledged ahead of the GET";
        killed |s| { s.load.push(told(KEYS + 6, "fill", (4, 2), "acked", 8_000)); s.answers.extend([(2, ("hit", 1)), (4, ("hit", 2))]) }
            => "a fill sent behind its acknowledgment is kept";
        killed |s| s.answers.values_mut().for_each(|answer| *answer = ("miss", 0))
            => "343 acknowledged fills are missing, more than the 332";
        killed |s| { s.ring().end = None; s.answers.insert(3, ("hit", 1)) }
            => "also void: the ring states no end of the owner";
    }
    planted! { "fail:5":
        killed |s| s.answers.insert(2, ("mismatched", 0)) => "bytes of no whole version";
        killed |s| s.answers.insert(2, ("hit", 9)) => "key 2 answers version 9, which no fill sent";
        killed |s| { s.load.push(sent(9_000, "fill", 9, 3)); s.answers.insert(9, ("hit", 2)) }
            => "key 9 answers version 2, which no fill sent";
        killed |s| { s.load.extend([sent(9_000, "fill", 5, 2), told(9_000, "fill", (5, 2), "refused", 7_500)]); s.answers.insert(5, ("hit", 2)) }
            => "key 5 answers version 2, which no fill sent";
        killed |s| s.load.extend([sent(9_000, "get", 6, 0), told(9_000, "get", (6, 5), "hit", 7_500)])
            => "the former owner served key 6 at version 5, which no fill sent";
        killed |s| s.load.extend([sent(9_000, "get", 6, 0), told(9_000, "get", (6, 0), "mismatched", 7_500)])
            => "the former owner served key 6 with bytes of no whole version";
    }
}

/// Version 2 of key 2 is the last fill acknowledged. Its loss passes while no fill sent behind its
/// acknowledgment is kept, and an invalidation that the client sent excuses a miss of its key.
#[test]
fn the_last_acknowledged_fills_may_be_missing_and_are_counted_with_their_time() {
    let mut scene = Scene::killed();
    scene.answers.insert(4, ("hit", 2));
    assert_eq!(
        scene.judged(),
        (Verdict::Pass, Scene::killed().judged().1),
        "a fill in flight landed"
    );
    scene.answers.extend([(2, ("hit", 1)), (4, ("hit", 1))]);
    let (verdict, judged) = scene.judged();
    assert_eq!((verdict, judged.lost), (Verdict::Pass, vec![(2, 2, 2_000)]));
    scene.answers.insert(2, ("miss", 0));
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
    assert!(setup.state.join("cell-cut-held.1").exists());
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
