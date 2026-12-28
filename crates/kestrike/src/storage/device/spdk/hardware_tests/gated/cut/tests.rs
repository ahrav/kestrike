use std::cell::Cell;
use std::net::UdpSocket;
use std::os::unix::fs::OpenOptionsExt;
use std::rc::Rc;

use super::judge::{Cut, Evidence, Verdict, judge};
use super::ring::{At, Held, Kind, LEN, Ring, Stated};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::net::owner_tests::packet_arena;
use crate::net::{Datagrams, MAX_PAYLOAD_SLICES, Outgoing, PacketPool, Payload, PeerId, Received};
use crate::storage::{CommandToken, Completion, DeviceStatus, PoolKind};

const DONE: DeviceStatus = DeviceStatus::Nvme(0);
const PREEMPTED: DeviceStatus = DeviceStatus::Nvme(0x4000 | (0x1b << 1));

fn full() -> Held {
    Held {
        reads: 2,
        writes: 1,
        ..Held::default()
    }
}

fn ring(tell: Option<At>, end: Option<At>) -> (Ring, std::path::PathBuf, Setup) {
    let setup = owner_setup();
    let path = setup.state.join("cell-cut-ring.1");
    let mut options = std::fs::OpenOptions::new();
    let created = options.read(true).write(true).create_new(true).mode(0o600);
    let file = created.open(&path).unwrap();
    let ring = Ring::mapped(&file, full(), (tell, end)).unwrap();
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

/// The ring counts writes inside the journal prefix as metadata commands and writes beyond it as payload writes.
#[test]
fn a_ring_states_the_open_commands_of_each_poll_by_kind() {
    let (ring, path, _setup) = ring(None, None);
    ring.lay(4096);
    for token in 1..=3 {
        ring.submitted(token, Kind::Read);
    }
    ring.submitted(4, ring.write_at(8192));
    ring.submitted(5, ring.write_at(0));
    ring.looked(10, &[ended(1, DONE)], false);
    ring.looked(20, &[], false);
    ring.looked(30, &[ended(5, DONE)], false);
    let stated = Stated::read(&std::fs::read(path).unwrap()).unwrap();
    let held = |metadata| Held {
        reads: 2,
        writes: 1,
        metadata,
        reservations: 0,
    };
    assert_eq!(
        stated.entries,
        [(10, held(1)), (20, held(1)), (30, held(0))]
    );
    assert_eq!((stated.full, stated.first), (full(), 0));
    assert_eq!((stated.shut, stated.end, stated.told), (None, None, None));
}

/// Only full polls count toward the hook thresholds: the first triggers tell and the second triggers end.
#[test]
fn an_armed_end_fires_at_its_full_poll_and_states_that_poll() {
    let ((tell, told), (end, ends)) = (counting(1), counting(2));
    let (ring, path, _setup) = ring(Some(tell), Some(end));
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
    let stated = Stated::read(&std::fs::read(path).unwrap()).unwrap();
    let (look, held, signal) = stated.end.expect("the end's words");
    assert_eq!((look, held, stated.told), (30, full(), Some(1)));
    assert!(signal != u64::MAX, "the time read ahead of the end hook");
}

#[test]
fn the_first_deposing_completion_stops_the_ring_at_its_entry() {
    let (ring, path, _setup) = ring(None, None);
    for token in 1..=3 {
        ring.submitted(token, Kind::Read);
    }
    ring.looked(10, &[], false);
    ring.looked(20, &[ended(1, PREEMPTED)], false);
    ring.looked(30, &[ended(2, PREEMPTED)], false);
    ring.looked(40, &[], true);
    let stated = Stated::read(&std::fs::read(path).unwrap()).unwrap();
    let (at, word, _) = stated.shut.expect("a shut-out");
    assert_eq!((at, word), (1, 0x4000 | (0x1b << 1)));
    assert_eq!(stated.entries.len(), 2);
    assert_eq!(stated.entries[0].1.reads, 3);
}

#[test]
fn a_lost_device_stops_the_ring_as_a_shut_out() {
    let (ring, path, _setup) = ring(None, None);
    ring.looked(10, &[], false);
    ring.looked(20, &[], true);
    let stated = Stated::read(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(
        stated.shut.map(|(at, word, _)| (at, word)),
        Some((1, 2 << 32))
    );
}

#[test]
fn a_ring_file_of_another_length_or_form_or_with_a_partial_end_is_refused() {
    let (ring, path, _setup) = ring(None, None);
    ring.looked(10, &[], false);
    drop(ring);
    let whole = std::fs::read(path).unwrap();
    assert_eq!(whole.len(), LEN);
    assert!(Stated::read(&whole).is_ok());
    assert!(
        Stated::read(&whole[..LEN - 8])
            .unwrap_err()
            .contains("bytes")
    );
    let mut other = whole.clone();
    other[0] ^= 1;
    assert!(Stated::read(&other).unwrap_err().contains("form"));
    let mut partial = whole;
    partial[5 * 8..6 * 8].copy_from_slice(&7_u64.to_le_bytes());
    assert!(Stated::read(&partial).unwrap_err().contains("partial"));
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

#[test]
fn an_arming_gives_the_tenure_the_derived_shape_its_bound_and_its_ring() {
    let setup = owner_setup();
    assert!(super::armed_in(&setup.state, 1).unwrap().is_none());
    let rated = r#"{"queue":48,"operations":16000,"bytes":4194304000,"gets":160,"puts":32}"#;
    let text = format!(
        r#"{{"listen":"127.0.0.1:0","peer":"127.0.0.1:9","fills":7,"rated":{rated},"ring":{{"end_fulls":null,"tell":null}}}}"#
    );
    std::fs::write(setup.state.join(super::ARMING), text).unwrap();
    let shape = super::super::owner_tests::shape();
    let (shaped, puts) = super::shaped(&setup.state, shape).unwrap();
    let values = shaped.record.expect("a record").values();
    let members = (values.read_ops, values.read_commands, values.table_depth);
    assert_eq!((members, puts), ((160, 34, 48), Some(32)));
    let armed = super::armed_in(&setup.state, 3)
        .unwrap()
        .expect("an arming");
    let here = super::armed_here().expect("the thread's arming");
    assert_eq!(
        (here.fills, here.open_writes, super::peers()),
        (7, Some(11), 2)
    );
    assert!(here.ring.is_some() && here.hold.is_none());
    assert!(setup.state.join("cell-cut-ring.3").exists());
    drop(armed);
    assert!(super::armed_here().is_none());
    std::fs::write(setup.state.join(super::ARMING), "{\"listen\":1}").unwrap();
    assert!(super::armed_in(&setup.state, 4).is_err());
}

#[test]
fn a_udp_transport_carries_a_datagram_whole_and_names_its_peer_by_address() {
    let bind = || UdpSocket::bind("127.0.0.1:0").unwrap();
    let (one, two, stranger) = (bind(), bind(), bind());
    let (to_one, to_two) = (one.local_addr().unwrap(), two.local_addr().unwrap());
    let mut near = super::wire::Udp::over(one, &[to_two], 0).unwrap();
    let mut far = super::wire::Udp::over(two, &[to_one], 3).unwrap();
    let mut payload = [Payload::EMPTY; MAX_PAYLOAD_SLICES];
    payload[0] = Payload::Inline(b"body");
    let datagram = Outgoing {
        peer: PeerId(3),
        header: b"head",
        payload,
    };
    assert_eq!(far.send(&[datagram]), Ok(1));
    stranger.send_to(b"stray", to_one).unwrap();
    let arena = packet_arena(16, 16_384);
    let pool = PacketPool::new(&arena, PoolKind::PacketReceive, 8).unwrap();
    let (mut into, mut meta) = ([None, None, None], [Received::default(); 3]);
    let mut got = 0;
    for _ in 0..200 {
        got += near
            .receive(&pool, &mut into[got..], &mut meta[got..])
            .unwrap();
        if got == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let read: Vec<_> = (into.iter().flatten().zip(&meta))
        .map(|(lease, meta)| (lease.bytes().to_vec(), meta.peer))
        .collect();
    assert_eq!(read.len(), 2, "both datagrams arrive");
    assert!(read.contains(&(b"headbody".to_vec(), Some(PeerId(0)))));
    assert!(read.contains(&(b"stray".to_vec(), None)));
    assert_eq!(near.rx_drawn(), 2);
}

fn sent(seq: u64, op: &str, key: u64, version: u64) -> String {
    format!(
        r#"{{"e":"sent","seq":{seq},"op":"{op}","key":{key},"version":{version},"at_ns":{seq}}}"#
    )
}

fn told(seq: u64, op: &str, (key, version): (u64, u64), out: &str, at_ns: u64) -> String {
    format!(
        r#"{{"e":"ended","seq":{seq},"op":"{op}","key":{key},"version":{version},"out":"{out}","at_ns":{at_ns}}}"#
    )
}

struct Scene {
    load: Vec<String>,
    answers: Vec<(u64, &'static str, u64)>,
    ring: Result<Stated, String>,
    cut: Cut,
    open: &'static str,
}

impl Scene {
    fn killed() -> Self {
        let load = vec![
            sent(1, "fill", 1, 1),
            told(1, "fill", (1, 1), "acked", 1_000),
            sent(2, "fill", 2, 1),
            told(2, "fill", (2, 1), "acked", 2_000),
            sent(3, "fill", 3, 1),
            told(3, "fill", (3, 1), "acked", 3_000),
            sent(4, "get", 1, 0),
            told(4, "get", (1, 1), "hit", 4_000),
            sent(5, "invalidate", 3, 1),
            told(5, "invalidate", (3, 1), "acked", 5_000),
            sent(6, "fill", 2, 2),
            told(6, "fill", (2, 2), "acked", 6_000),
            sent(7, "fill", 4, 1),
        ];
        let ring = Stated {
            full: full(),
            first: 0,
            entries: vec![(10, full()), (20, full())],
            shut: None,
            end: Some((100, full(), 600)),
            told: None,
        };
        Self {
            load,
            answers: vec![(1, "hit", 1), (2, "hit", 2), (3, "miss", 0), (4, "miss", 0)],
            ring: Ok(ring),
            cut: Cut::Kill { signal: Some(9) },
            open: "warm",
        }
    }

    fn taken() -> Self {
        let mut scene = Self::killed();
        let ring = scene.ring.as_mut().unwrap();
        (ring.end, ring.told) = (None, Some(0));
        ring.shut = Some((1, 0x4036, 1_000_000));
        scene.cut = Cut::Takeover {
            went_by: Some("signal".to_owned()),
            accepted: true,
        };
        scene
    }

    fn judged(&self) -> (Verdict, super::judge::Judged) {
        let answer = |(key, out, version): &(u64, &str, u64)| {
            told(*key, "get", (*key, *version), out, 9_000)
        };
        let verify: Vec<String> = self.answers.iter().map(answer).collect();
        judge(&Evidence {
            load: &self.load.join("\n"),
            verify: &verify.join("\n"),
            ring: self.ring.clone(),
            cut: self.cut.clone(),
            open: self.open,
            puts: 1,
        })
    }

    fn verdict(change: impl FnOnce(&mut Self), from: fn() -> Self) -> String {
        let mut scene = from();
        change(&mut scene);
        match scene.judged().0 {
            Verdict::Pass => "pass".to_owned(),
            Verdict::Void(_) => "void".to_owned(),
            Verdict::Fail(point, _) => format!("fail:{point}"),
        }
    }
}

#[test]
fn a_cut_whose_records_and_answers_agree_with_what_the_client_was_told_passes() {
    let (verdict, judged) = Scene::killed().judged();
    assert_eq!(verdict, Verdict::Pass);
    assert_eq!(judged.open, Some(full()));
    assert_eq!(judged.look_to_signal_ns, Some(500));
    let counts = (
        judged.acked_fills,
        judged.acked_invalidations,
        judged.hits_ahead,
    );
    assert_eq!((counts, judged.lost), ((4, 1, 1), vec![]));
    let (verdict, judged) = Scene::taken().judged();
    assert_eq!((verdict, judged.told_to_shut_ns), (Verdict::Pass, Some(10)));
}

#[test]
fn a_run_whose_record_states_no_full_table_at_the_cut_is_void() {
    let below = Held {
        reads: 2,
        ..Held::default()
    };
    let killed: [fn(&mut Scene); 5] = [
        |scene| scene.ring = Err("ring: 0 bytes".to_owned()),
        |scene| scene.ring.as_mut().unwrap().end = None,
        |scene| scene.ring.as_mut().unwrap().end = Some((100, Held::default(), 600)),
        |scene| scene.ring.as_mut().unwrap().end = Some((100, full(), 1_000_101)),
        |scene| scene.load.retain(|line| !line.contains("invalidate")),
    ];
    for (at, change) in killed.into_iter().enumerate() {
        assert_eq!(Scene::verdict(change, Scene::killed), "void", "kill {at}");
    }
    let short = |scene: &mut Scene| scene.ring.as_mut().unwrap().end = Some((100, below, 600));
    assert_eq!(
        Scene::verdict(short, Scene::killed),
        "void",
        "a write short of the full load"
    );
    let taken: [fn(&mut Scene); 4] = [
        |scene| scene.ring.as_mut().unwrap().shut = None,
        |scene| scene.ring.as_mut().unwrap().entries[0].1 = Held::default(),
        |scene| scene.ring.as_mut().unwrap().shut = Some((0, 0x4036, 1_000_000)),
        |scene| {
            scene.cut = Cut::Takeover {
                went_by: Some("limit".to_owned()),
                accepted: true,
            }
        },
    ];
    for (at, change) in taken.into_iter().enumerate() {
        assert_eq!(
            Scene::verdict(change, Scene::taken),
            "void",
            "takeover {at}"
        );
    }
    let unread = |scene: &mut Scene| scene.answers[0] = (1, "error", 0);
    assert_eq!(Scene::verdict(unread, Scene::killed), "void");
    let unanswered = |scene: &mut Scene| scene.answers.truncate(1);
    assert_eq!(Scene::verdict(unanswered, Scene::killed), "void");
}

type Planted = (&'static str, fn(&mut Scene), fn() -> Scene);

#[test]
fn each_broken_promise_fails_under_its_point() {
    let cases: [Planted; 9] = [
        (
            "fail:2",
            |scene| scene.cut = Cut::Kill { signal: Some(15) },
            Scene::killed,
        ),
        (
            "fail:2",
            |scene| scene.cut = Cut::Kill { signal: None },
            Scene::killed,
        ),
        (
            "fail:2",
            |scene| {
                scene.cut = Cut::Takeover {
                    went_by: Some("signal".to_owned()),
                    accepted: false,
                }
            },
            Scene::taken,
        ),
        (
            "fail:4",
            |scene| scene.answers[0] = (1, "miss", 0),
            Scene::killed,
        ),
        (
            "fail:4",
            |scene| scene.answers[2] = (3, "hit", 1),
            Scene::killed,
        ),
        ("fail:4", |scene| scene.open = "cold", Scene::killed),
        (
            "fail:5",
            |scene| scene.answers[1] = (2, "mismatched", 0),
            Scene::killed,
        ),
        (
            "fail:5",
            |scene| scene.answers[1] = (2, "hit", 9),
            Scene::killed,
        ),
        (
            "fail:5",
            |scene| scene.load.push(told(7, "fill", (4, 1), "acked", 6_000_001)),
            Scene::taken,
        ),
    ];
    for (at, (want, change, from)) in cases.into_iter().enumerate() {
        assert_eq!(Scene::verdict(change, from), want, "case {at}");
    }
}

#[test]
fn the_last_acknowledged_fills_may_be_missing_and_are_counted_with_their_time() {
    let mut scene = Scene::killed();
    scene.answers[1] = (2, "hit", 1);
    let (verdict, judged) = scene.judged();
    assert_eq!((verdict, judged.lost), (Verdict::Pass, vec![(2, 2, 0)]));
    scene.answers[1] = (2, "miss", 0);
    let (verdict, judged) = scene.judged();
    assert_eq!(verdict, Verdict::Pass);
    assert_eq!(judged.lost, [(2, 1, 4_000), (2, 2, 0)]);
    scene.answers[3] = (4, "hit", 1);
    assert_eq!(
        scene.judged().0,
        Verdict::Pass,
        "a fill in flight at the cut may have landed"
    );
}
