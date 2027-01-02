use super::beat::{self, BeatError, BeatKey, Entry, Header};
use super::host::*;
use super::{DetectBounds, Failure, Liveness, ObservationGeneration, Suspicion};
use crate::failover::arbiter::{ArbiterBounds, Clock, FlipNomination, ObserverClass, Partition};
use crate::failover::assignment::hmac;
use crate::failover::evidence_tests::bounds as serving_bounds;
use crate::failover::records::{Host, ShardRecord};
use crate::failover::retire::Target;
use crate::failover::serving::{Event, Machine};
use crate::failover::sim::host;
use crate::failover::withhold::Withhold;
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration, VolumeState};
use crate::storage::store_tests::record as base_record;

const OWN: u64 = 1;
const OBS_BOOT: [u8; 16] = [0xAB; 16];
const H: u64 = 10;

pub(crate) fn bounds() -> WatchBounds {
    WatchBounds {
        detect: DetectBounds {
            h: H,
            d: 3,
            tau: 0,
            jitter: 5,
            peer_grace: 20,
            exit_windows: 2,
            dwell: 30,
            hosts: 12,
        },
        arbiter: ArbiterBounds {
            h: H,
            holder_grace: 5,
            k: 2,
            rounds: 3,
            clock_age: 1_000,
            dwell: 20,
            hosts: 8,
        },
        shards: 16,
        per_tick: 4,
        self_suspect: 3,
        sync: None,
    }
}

fn record(shard: u32, owner: u64, attempts: u32) -> ShardRecord {
    ShardRecord {
        shard: Shard::new(shard).unwrap(),
        owner: host(owner),
        attempts,
        standby: Some(host(OWN)),
        ..base_record()
    }
}

fn placement() -> Vec<(Host, Partition)> {
    [
        (11, 1),
        (12, 1),
        (14, 4),
        (21, 2),
        (22, 3),
        (23, 1),
        (24, 5),
        (25, 6),
        (26, 2),
        (27, 2),
        (OWN, 9),
    ]
    .into_iter()
    .map(|(h, p)| (host(h), Partition(p)))
    .collect()
}

pub(crate) fn key(h: Host) -> Option<BeatKey> {
    Some(BeatKey::derive(&[h.get() as u8; 32]))
}

fn entry(shard: u32, read_age_us: Option<u64>) -> Entry {
    Entry {
        shard: Shard::new(shard).unwrap(),
        generation: ShardGeneration::new(3).unwrap(),
        epoch: ActivatedEpoch::new(2).unwrap(),
        volume: VolumeState::Active,
        report_age_us: 40,
        read_age_us,
    }
}

pub(crate) fn header(sender: u64, boot: u8, sequence: u64) -> Header {
    Header {
        host: host(sender),
        boot: [boot; 16],
        booted_at_us: u64::from(boot) * 100,
        sequence,
        ack: 0,
        io: sequence,
        completions: sequence,
        pending: 1,
        ack_boot: [0; 16],
        healthy: true,
    }
}

pub(crate) fn sealed(header: &Header, entries: &[Entry], receiver: u64) -> Vec<u8> {
    let mut out = vec![0; beat::MAX_LEN];
    let len = beat::encode(
        header,
        entries,
        host(receiver),
        &key(header.host).unwrap(),
        &mut out,
    )
    .unwrap();
    out.truncate(len);
    out
}

fn beat(sender: u64, boot: u8, sequence: u64, entries: &[Entry]) -> Vec<u8> {
    sealed(&header(sender, boot, sequence), entries, OWN)
}

fn acking(sender: u64, boot: u8, sequence: u64, ack: u64, entries: &[Entry]) -> Vec<u8> {
    sealed(
        &Header {
            ack,
            ack_boot: OBS_BOOT,
            ..header(sender, boot, sequence)
        },
        entries,
        OWN,
    )
}

pub(crate) fn clock(now: u64) -> Clock {
    Clock::Trusted { sampled_at: now }
}

fn tick(w: &mut Watch, t: u64) -> Option<RepairDemand> {
    w.tick(t, clock(t), true).unwrap()
}

fn valid(w: &Watch, n: &Nominated, t: u64) -> bool {
    w.revalidate(n, t, clock(t), true).is_some()
}

fn watch_with(records: &[ShardRecord], b: WatchBounds) -> Watch {
    let mut w = Watch::new(host(OWN), OBS_BOOT, b).unwrap();
    w.sync(records, &placement(), 0).unwrap();
    w
}

fn watch(records: &[ShardRecord]) -> Watch {
    watch_with(records, bounds())
}

fn dead(w: &Watch, h: u64) -> bool {
    matches!(w.liveness(host(h)), Some(Liveness::Dead(_)))
}

pub(crate) fn reply(request: ProbeRequest, prober: u64, reading: Reading) -> ProbeReply {
    ProbeReply {
        request,
        prober: host(prober),
        class: ObserverClass(prober as u32),
        reading,
    }
}

fn answer(w: &mut Watch, now: u64, reading: Reading) {
    let requests: Vec<_> = w.probes().collect();
    for r in requests {
        w.probe(reply(r, 21, reading), now).unwrap();
        w.probe(reply(r, 22, reading), now).unwrap();
    }
}

fn request_for(w: &Watch, suspect: u64) -> ProbeRequest {
    w.probes().find(|r| r.suspect == host(suspect)).unwrap()
}

pub(crate) const SILENT: Reading = Reading::Dead(Failure::Silent);

fn suspect() -> Watch {
    let mut w = watch(&[record(1, 11, 2)]);
    for t in [10, 20, 30] {
        tick(&mut w, t);
    }
    assert!(dead(&w, 11));
    w
}

#[test]
fn heartbeat_codec_matches_its_layout() {
    let h = Header {
        host: host(0x0102_0304_0506_0708),
        boot: [0xB0; 16],
        booted_at_us: 0x1111,
        sequence: 0x2222,
        ack: 0x3333,
        io: 0x4444,
        completions: 0x5555,
        pending: 0x6666,
        ack_boot: [0xC0; 16],
        healthy: true,
    };
    let e = Entry {
        shard: Shard::new(0x7777).unwrap(),
        generation: ShardGeneration::new(0x8888).unwrap(),
        epoch: ActivatedEpoch::new(0x9998).unwrap(),
        volume: VolumeState::Retired,
        report_age_us: 0xAAAA,
        read_age_us: Some(0xBBBB),
    };
    let mut expected = vec![0, 3, 1, 1, 1, 2, 3, 4, 5, 6, 7, 8];
    expected.extend([0xB0; 16]);
    for v in [0x1111u64, 0x2222, 0x3333, 0x4444, 0x5555, 0x6666] {
        expected.extend(v.to_be_bytes());
    }
    expected.extend([0xC0; 16]);
    expected.extend(0x7777u32.to_be_bytes());
    expected.extend(0x8888u64.to_be_bytes());
    expected.extend(0x9998u32.to_be_bytes());
    expected.extend([2, 1]);
    expected.extend(0xAAAAu64.to_be_bytes());
    expected.extend(0xBBBBu64.to_be_bytes());
    let host_key = [0x08; 32];
    let k = BeatKey(hmac(&host_key, &[b"ebs-beat-key--01"]));
    assert_eq!(BeatKey::derive(&host_key).0, k.0);
    let receiver = OWN.to_be_bytes();
    expected.extend(hmac(&k.0, &[b"ebs-heartbeat-03", &receiver, &expected]));
    let mut out = vec![0; beat::MAX_LEN];
    let len = beat::encode(&h, &[e], host(OWN), &k, &mut out).unwrap();
    assert_eq!(&out[..len], &expected[..]);
    let (decoded, entries) = beat::decode(&expected, host(OWN), |_| Some(k)).unwrap();
    assert_eq!(decoded, h);
    assert_eq!(entries.collect::<Vec<_>>(), [e]);
    assert_eq!(
        beat::decode(&expected, host(2), |_| Some(k)).err(),
        Some(BeatError::Tag),
        "a heartbeat sealed for one receiver fails at another"
    );

    let many = [e; beat::MAX_ENTRIES + 1];
    let zero = Header { boot: [0; 16], ..h };
    let inactive = Entry {
        epoch: ActivatedEpoch::new(0).unwrap(),
        ..e
    };
    for (header, entries, room, refusal) in [
        (&h, &many[..], beat::MAX_LEN, BeatError::Count),
        (&h, &many[..1], len - 1, BeatError::Length),
        (&zero, &many[..1], len, BeatError::Field),
        (&h, &[inactive][..], len, BeatError::Field),
    ] {
        let mut out = vec![0xEE; room];
        assert_eq!(
            beat::encode(header, entries, host(OWN), &k, &mut out),
            Err(refusal)
        );
        assert!(out.iter().all(|&b| b == 0xEE), "{refusal:?} wrote bytes");
    }
}

#[test]
fn admission_rejects_before_state_change() {
    let mut w = watch(&[record(1, 11, 2)]);
    w.sent(1, 3).unwrap();
    w.heartbeat(&acking(11, 7, 5, 1, &[entry(1, Some(3))]), key, 4)
        .unwrap();
    assert_eq!(w.peer_read_at(), Some(0));
    tick(&mut w, 10);
    let before = w.snapshot();
    let k11 = key(host(11)).unwrap();

    let good = acking(11, 7, 6, 1, &[entry(1, Some(1))]);
    let mut version = good.clone();
    version[1] = 2;
    let mut tagged = good.clone();
    *tagged.last_mut().unwrap() ^= 1;
    let mut short = good.clone();
    short.pop();
    let mut health = good.clone();
    health[3] = 2;
    beat::seal(&mut health, &k11, host(OWN));
    let mut second = beat(11, 7, 6, &[entry(1, None), entry(2, None)]);
    second[beat::HEADER_LEN + beat::ENTRY_LEN + 16] = 9;
    beat::seal(&mut second, &k11, host(OWN));
    let mut absent = beat(11, 7, 6, &[entry(1, None)]);
    absent[beat::HEADER_LEN + beat::READ_AGE_AT + 7] = 1;
    beat::seal(&mut absent, &k11, host(OWN));
    let mut presence = beat(11, 7, 6, &[entry(1, Some(1))]);
    presence[beat::HEADER_LEN + 17] = 2;
    beat::seal(&mut presence, &k11, host(OWN));
    let mut count = good.clone();
    count[2] = 200;
    let elsewhere = sealed(&header(11, 7, 6), &[], 2);
    let unnamed = beat(99, 7, 6, &[]);
    let replayed = beat(11, 7, 5, &[entry(1, Some(0))]);
    let older = beat(11, 6, 9, &[]);
    let equal_stamp = sealed(
        &Header {
            boot: [9; 16],
            ..header(11, 7, 1)
        },
        &[],
        OWN,
    );
    let early_boot = beat(11, 8, 1, &[]);
    let refusals: [(&[u8], Option<BeatKey>, u64, WatchRefusal); 17] = [
        (
            &presence,
            Some(k11),
            12,
            WatchRefusal::Beat(BeatError::Field),
        ),
        (
            &version,
            Some(k11),
            12,
            WatchRefusal::Beat(BeatError::Version),
        ),
        (&tagged, Some(k11), 12, WatchRefusal::Beat(BeatError::Tag)),
        (&short, Some(k11), 12, WatchRefusal::Beat(BeatError::Length)),
        (&count, Some(k11), 12, WatchRefusal::Beat(BeatError::Count)),
        (&health, Some(k11), 12, WatchRefusal::Beat(BeatError::Field)),
        (&second, Some(k11), 12, WatchRefusal::Beat(BeatError::Field)),
        (&absent, Some(k11), 12, WatchRefusal::Beat(BeatError::Field)),
        (
            &elsewhere,
            Some(k11),
            12,
            WatchRefusal::Beat(BeatError::Tag),
        ),
        (
            &unnamed,
            key(host(99)),
            12,
            WatchRefusal::Beat(BeatError::Sender),
        ),
        (&good, None, 12, WatchRefusal::Beat(BeatError::Sender)),
        (&good, key(host(12)), 12, WatchRefusal::Beat(BeatError::Tag)),
        (&replayed, Some(k11), 12, WatchRefusal::Replay),
        (&older, Some(k11), 12, WatchRefusal::Replay),
        (&equal_stamp, Some(k11), 12, WatchRefusal::Replay),
        (&early_boot, Some(k11), 9, WatchRefusal::Time),
        (&early_boot, Some(k11), u64::MAX, WatchRefusal::Time),
    ];
    for (bytes, k, now, refusal) in refusals {
        assert_eq!(w.heartbeat(bytes, |_| k, now), Err(refusal));
        assert_eq!(w.snapshot(), before, "{refusal:?} changed the detector");
    }

    let smaller_nonce = sealed(
        &Header {
            boot: [2; 16],
            booted_at_us: 800,
            ..header(11, 2, 1)
        },
        &[],
        OWN,
    );
    w.heartbeat(&smaller_nonce, key, 12).unwrap();
    assert_ne!(w.snapshot(), before, "a larger stamp admits a new boot");
    w.heartbeat(&beat(11, 9, 1, &[]), key, 13).unwrap();
    let rebooted = w.snapshot();
    for old in [2, 7] {
        assert_eq!(
            w.heartbeat(&beat(11, old, 50, &[]), key, 14),
            Err(WatchRefusal::Replay),
            "boot {old} precedes the current boot"
        );
    }
    assert_eq!(w.snapshot(), rebooted);

    for t in [20, 30, 40, 50, 60] {
        tick(&mut w, t);
    }
    assert!(dead(&w, 11));
    assert_eq!(
        w.heartbeat(&beat(11, 3, 1, &[]), key, 61),
        Err(WatchRefusal::Replay),
        "an older boot without a fresh acknowledgment, as a recording carries"
    );
    w.sent(2, 55).unwrap();
    w.heartbeat(&acking(11, 3, 1, 2, &[]), key, 61).unwrap();
    assert!(
        !dead(&w, 11),
        "a boot with an older stamp is admitted once the current boot is suspected"
    );
}

/// A boot admitted with a lower stamp leaves the replay floor at the highest stamp admitted, so a recording of an
/// earlier boot, at its admitted sequence or a later one, changes nothing.
#[test]
fn a_lower_stamp_boot_keeps_earlier_boots_outside_the_replay_window() {
    let mut w = watch(&[record(1, 11, 2)]);
    w.heartbeat(&beat(11, 9, 1, &[]), key, 5).unwrap();
    for t in [10, 20, 30, 40] {
        tick(&mut w, t);
    }
    assert!(dead(&w, 11));
    w.sent(1, 35).unwrap();
    w.heartbeat(&acking(11, 3, 1, 1, &[]), key, 41).unwrap();
    assert!(
        !dead(&w, 11),
        "boot 3, stamp 300, follows boot 9, stamp 900"
    );
    let lowered = w.snapshot();
    for sequence in [1, 2] {
        assert_eq!(
            w.heartbeat(&beat(11, 9, sequence, &[]), key, 42),
            Err(WatchRefusal::Replay),
            "sequence {sequence} of boot 9 carries no fresh acknowledgment"
        );
        assert_eq!(w.snapshot(), lowered);
    }
    w.heartbeat(&beat(11, 3, 2, &[]), key, 43).unwrap();
    w.heartbeat(&beat(11, 10, 1, &[]), key, 44).unwrap();
    assert_ne!(
        w.snapshot(),
        lowered,
        "a stamp above every admitted one admits a new boot at once"
    );
}

#[test]
fn a_receipt_before_the_last_tick_is_admitted_and_a_new_boot_follows_the_last_close() {
    let mut w = watch(&[record(1, 11, 2)]);
    w.heartbeat(&beat(11, 1, 1, &[]), key, 1).unwrap();
    tick(&mut w, 10);
    tick(&mut w, 15);
    assert_eq!(
        w.heartbeat(&beat(11, 2, 1, &[]), key, 12),
        Ok(()),
        "a new boot received after the peer's last close and before the last tick"
    );
    assert_eq!(
        w.deadline(),
        Some(22),
        "the new boot's window opens at its receipt"
    );

    for boot in [1, 2] {
        let mut w = watch(&[record(1, 11, 2)]);
        w.heartbeat(&beat(11, 1, 1, &[]), key, 1).unwrap();
        for (sequence, deadline) in [(2, 10), (3, 20), (4, 30)] {
            tick(&mut w, deadline + 3);
            assert_eq!(
                w.heartbeat(&beat(11, boot, sequence, &[]), key, deadline + 1),
                Ok(()),
                "boot {boot} received between deadline {deadline} and its tick"
            );
        }
        tick(&mut w, 43);
        assert!(!dead(&w, 11), "boot {boot} sent in every window");
    }

    let mut w = watch(&[record(1, 11, 2)]);
    w.heartbeat(&beat(11, 1, 1, &[]), key, 1).unwrap();
    tick(&mut w, 10);
    tick(&mut w, 30);
    let before = w.snapshot();
    assert_eq!(
        w.heartbeat(&beat(11, 2, 1, &[]), key, 25),
        Err(WatchRefusal::Time),
        "a new boot received before an unobserved close"
    );
    assert_eq!(w.snapshot(), before);
    assert_eq!(
        w.heartbeat(&beat(11, 1, 2, &[]), key, 25),
        Ok(()),
        "the current boot received before that close"
    );
}

#[test]
fn window_thresholds_and_dwell() {
    let mut w = watch(&[record(1, 11, 2)]);
    w.heartbeat(&beat(11, 7, 1, &[]), key, 5).unwrap();
    tick(&mut w, 10);
    w.heartbeat(&beat(11, 7, 2, &[]), key, 15).unwrap();
    for t in [20, 30, 40] {
        tick(&mut w, t);
        assert!(!dead(&w, 11), "{t}: the empty count is below D");
    }
    tick(&mut w, 50);
    assert_eq!(
        w.liveness(host(11)),
        Some(Liveness::Dead(Suspicion {
            generation: ObservationGeneration(1),
            failure: Failure::Silent,
            since: 50,
        }))
    );
    for (seq, t) in [(3, 55), (4, 65)] {
        w.heartbeat(&beat(11, 7, seq, &[]), key, t).unwrap();
        tick(&mut w, t + 5);
        assert!(
            dead(&w, 11),
            "{}: exit needs E windows and the dwell",
            t + 5
        );
    }
    w.heartbeat(&beat(11, 7, 5, &[]), key, 75).unwrap();
    tick(&mut w, 80);
    assert_eq!(w.liveness(host(11)), Some(Liveness::Alive));

    let mut w = watch(&[record(1, 11, 2)]);
    for t in [10, 20, 30, 40, 50, 60, 70] {
        tick(&mut w, t);
    }
    w.heartbeat(&beat(11, 7, 1, &[]), key, 75).unwrap();
    tick(&mut w, 80);
    assert!(
        dead(&w, 11),
        "the dwell has passed with one non-empty window"
    );
    w.heartbeat(&beat(11, 7, 2, &[]), key, 85).unwrap();
    tick(&mut w, 90);
    assert_eq!(w.liveness(host(11)), Some(Liveness::Alive));

    let mut graced = bounds();
    graced.detect.peer_grace = 100;
    let mut w = watch_with(&[record(1, 11, 2)], graced);
    for t in (1..10).map(|n| n * H) {
        tick(&mut w, t);
        assert!(!dead(&w, 11), "{t}: inside new-peer grace");
    }
    tick(&mut w, 100);
    assert!(dead(&w, 11));
}

#[test]
fn an_alive_reading_rests_on_a_recent_heartbeat_of_the_current_generation() {
    let alive = |w: &Watch| w.liveness(host(11)) == Some(Liveness::Alive);
    let mut w = watch(&[record(1, 11, 2)]);
    assert!(
        alive(&w) && !w.hears(host(11), 0),
        "tracked and never heard"
    );
    assert!(!w.hears(host(99), 0), "untracked");
    w.heartbeat(&beat(11, 7, 1, &[]), key, 5).unwrap();
    assert!(w.hears(host(11), 5));
    // A new target opens a newer observation generation for its owner.
    w.sync(&[record(1, 11, 3)], &placement(), 6).unwrap();
    assert!(alive(&w) && !w.hears(host(11), 6), "retracked");
    assert_eq!(
        w.heartbeat(&beat(11, 7, 1, &[]), key, 7),
        Err(WatchRefusal::Replay)
    );
    assert!(!w.hears(host(11), 7), "a refused heartbeat backs nothing");
    w.heartbeat(&beat(11, 7, 2, &[]), key, 7).unwrap();
    assert!(w.hears(host(11), 7));
    w.sync(&[record(1, 11, 4)], &placement(), 8).unwrap();
    assert!(!w.hears(host(11), 8));
    w.heartbeat(&beat(11, 8, 1, &[]), key, 9).unwrap();
    assert!(
        alive(&w) && w.hears(host(11), 9),
        "the heartbeat that establishes a boot arrives in the generation the boot opens"
    );
    // A receipt time before the last one leaves the later time in place: h + jitter = 15 counts from 9.
    w.heartbeat(&beat(11, 8, 2, &[]), key, 4).unwrap();
    assert!(w.hears(host(11), 24) && !w.hears(host(11), 25));
    // The age reads the receipt times alone: ticks at 10 and 20 close one empty window and change no answer.
    for t in [10, 20] {
        tick(&mut w, t);
    }
    assert!(alive(&w) && w.hears(host(11), 24) && !w.hears(host(11), 25));

    // D stalled windows inside new-peer grace stand behind an ALIVE reading with a fresh heartbeat.
    let mut graced = bounds();
    graced.detect.peer_grace = 100;
    let mut w = watch_with(&[record(1, 11, 2)], graced);
    let flat = |sequence| Header {
        io: 1,
        completions: 1,
        ..header(11, 7, sequence)
    };
    for (sequence, t) in [(1, 5), (2, 15), (3, 25), (4, 35)] {
        assert!(w.hears(host(11), t - 1) == (sequence > 1), "{t}");
        w.heartbeat(&sealed(&flat(sequence), &[], OWN), key, t)
            .unwrap();
        tick(&mut w, t + 5);
    }
    assert!(alive(&w) && !w.hears(host(11), 40), "three stalled windows");

    // The newest admitted heartbeat decides: an unhealthy one withdraws the evidence at once, a refused one leaves it,
    // and the next healthy one restores it from its own receipt.
    let unhealthy = |sequence| {
        let header = Header {
            healthy: false,
            ..header(11, 7, sequence)
        };
        sealed(&header, &[], OWN)
    };
    let mut w = watch(&[record(1, 11, 2)]);
    w.heartbeat(&beat(11, 7, 1, &[]), key, 10).unwrap();
    w.heartbeat(&unhealthy(2), key, 10).unwrap();
    assert!(alive(&w) && !w.hears(host(11), 10), "unhealthy");
    // The healthy heartbeat's receipt at 6 precedes the receipts at 10, and h + jitter = 15 counts from 6.
    w.heartbeat(&beat(11, 7, 3, &[]), key, 6).unwrap();
    assert!(w.hears(host(11), 21) && !w.hears(host(11), 22));
    assert_eq!(
        w.heartbeat(&unhealthy(2), key, 7),
        Err(WatchRefusal::Replay)
    );
    assert!(
        w.hears(host(11), 21),
        "a refused heartbeat leaves the evidence"
    );
    // At 38, the healthy heartbeat's age is 14, within the freshness limit of 15.
    let mut w = watch(&[record(1, 11, 2)]);
    for t in [10, 20] {
        tick(&mut w, t);
    }
    w.heartbeat(&beat(11, 7, 1, &[]), key, 24).unwrap();
    tick(&mut w, 30);
    w.heartbeat(&unhealthy(2), key, 34).unwrap();
    assert!(
        alive(&w) && !w.hears(host(11), 38),
        "the newest heartbeat reports the peer unhealthy"
    );
}

#[test]
fn idle_senders_progress_stalled_senders_read_gray_and_unhealthy_senders_read_declared() {
    let reads = |w: &Watch, kind: Failure| {
        matches!(
            w.liveness(host(11)),
            Some(Liveness::Dead(Suspicion { failure, .. })) if failure == kind
        )
    };
    let gray = |w: &Watch| reads(w, Failure::Gray);
    let run = |shape: fn(u64) -> Header| {
        let mut w = watch(&[record(1, 11, 2)]);
        for seq in 1..=6 {
            let t = seq * H;
            w.heartbeat(&sealed(&shape(seq), &[], OWN), key, t - 5)
                .unwrap();
            tick(&mut w, t);
        }
        w
    };
    let idle = run(|seq| Header {
        io: 0,
        completions: 0,
        pending: 0,
        ..header(11, 7, seq)
    });
    assert_eq!(idle.liveness(host(11)), Some(Liveness::Alive));
    let stalled = run(|seq| Header {
        io: 0,
        completions: 0,
        ..header(11, 7, seq)
    });
    assert!(gray(&stalled), "outstanding work without progress");
    let unhealthy = run(|seq| Header {
        healthy: false,
        ..header(11, 7, seq)
    });
    assert!(
        reads(&unhealthy, Failure::Declared),
        "a sender reporting itself unhealthy"
    );
}

#[test]
fn an_observer_pause_closes_its_windows_unobserved() {
    let run = |late: u64| {
        let mut w = watch(&[record(1, 11, 2)]);
        w.heartbeat(&beat(11, 7, 1, &[]), key, 5).unwrap();
        tick(&mut w, 10);
        tick(&mut w, 20);
        tick(&mut w, 20 + late);
        tick(&mut w, 30 + late);
        dead(&w, 11)
    };
    assert!(run(15), "a tick h + jitter after the last is observed");
    assert!(!run(16), "a later tick marks a pause");

    let retracked = |ticks: &[u64]| {
        let mut w = watch(&[record(1, 11, 2)]);
        tick(&mut w, 10);
        tick(&mut w, 20);
        w.sync(&[record(1, 11, 3)], &placement(), 28).unwrap();
        assert_eq!(w.deadline(), Some(38));
        for &t in ticks {
            tick(&mut w, t);
        }
        dead(&w, 11)
    };
    assert!(!retracked(&[38, 48]));
    assert!(
        retracked(&[38, 48, 58]),
        "a tick at the deadline the retrack moved observes its window"
    );
    assert!(
        retracked(&[43, 48, 58]),
        "a tick h + jitter after the retrack is observed"
    );
    assert!(
        !retracked(&[44, 54, 64]),
        "a later tick closes the retracked window unobserved"
    );
    assert!(retracked(&[44, 54, 64, 74]));

    let both = [record(1, 11, 2), record(2, 12, 2)];
    let mut w = watch(&both);
    tick(&mut w, 10);
    tick(&mut w, 20);
    w.sync(&[record(1, 11, 3), record(2, 12, 2)], &placement(), 39)
        .unwrap();
    tick(&mut w, 39);
    assert!(
        !dead(&w, 12),
        "a retrack of one peer leaves the pause on the other's window"
    );
    tick(&mut w, 49);
    assert!(dead(&w, 12) && !dead(&w, 11));

    let mut w = watch(&both);
    tick(&mut w, 10);
    tick(&mut w, 20);
    w.sync(&[record(1, 11, 2), record(2, 12, 3)], &placement(), 28)
        .unwrap();
    for t in [37, 38] {
        tick(&mut w, t);
    }
    assert!(
        !dead(&w, 11),
        "the window open across the pause is unobserved"
    );
    tick(&mut w, 47);
    assert!(dead(&w, 11));
    for t in [48, 57] {
        tick(&mut w, t);
    }
    assert!(!dead(&w, 12));
    tick(&mut w, 58);
    assert!(
        dead(&w, 12),
        "a window opened after the previous tick counts the pause from its start"
    );
}

#[test]
fn probe_veto_and_unknown() {
    let mut w = suspect();
    let open = w.probes().next().unwrap();
    assert_eq!(open.round, 1);
    for prober in [23, OWN, 11, 99] {
        assert_eq!(
            w.probe(reply(open, prober, SILENT), 30),
            Err(WatchRefusal::Prober)
        );
    }
    w.probe(reply(open, 21, SILENT), 30).unwrap();
    w.probe(reply(open, 22, SILENT), 30).unwrap();
    w.probe(reply(open, 24, Reading::Alive), 30).unwrap();
    assert_eq!(w.probes().next(), None, "the veto applies at once");
    let vetoed = w.snapshot();
    assert_eq!(
        w.probe(reply(open, 22, SILENT), 31),
        Err(WatchRefusal::Stale),
        "a reply of the vetoed cycle"
    );
    assert_eq!(w.snapshot(), vetoed);
    for t in [40, 50] {
        tick(&mut w, t);
        assert!(w.published().is_empty() && w.probes().next().is_none());
    }
    tick(&mut w, 60);
    let restarted = w.probes().next().unwrap();
    assert_eq!(restarted.round, 1);
    assert_ne!(restarted.cycle, open.cycle);
    let before = w.snapshot();
    assert_eq!(
        w.probe(reply(open, 21, SILENT), 60),
        Err(WatchRefusal::Stale)
    );
    assert_eq!(
        w.snapshot(),
        before,
        "the saved request of the vetoed cycle"
    );

    let mut w = suspect();
    let open = w.probes().next().unwrap();
    w.probe(reply(open, 21, SILENT), 30).unwrap();
    w.probe(reply(open, 22, SILENT), 30).unwrap();
    w.probe(reply(open, 22, Reading::Unknown), 30).unwrap();
    tick(&mut w, 40);
    assert!(w.published().is_empty(), "UNKNOWN does not count");
    let round2 = w.probes().next().unwrap();
    assert_eq!(round2.round, 2);
    w.probe(reply(round2, 21, SILENT), 40).unwrap();
    for reading in [SILENT, Reading::Unknown] {
        assert_eq!(
            w.probe(reply(open, 21, reading), 40),
            Err(WatchRefusal::Stale),
            "an earlier round cannot replace a later vote"
        );
    }
    w.probe(reply(open, 24, Reading::Unknown), 40).unwrap();
    w.probe(reply(open, 22, SILENT), 41).unwrap();
    tick(&mut w, 50);
    assert_eq!(
        w.published().len(),
        1,
        "a late reply of an earlier round counts, and UNKNOWN neither counts nor vetoes"
    );

    let mut w = suspect();
    for t in [40, 50, 60] {
        answer(&mut w, t - H, Reading::Unknown);
        tick(&mut w, t);
        assert!(
            w.published().is_empty(),
            "{t}: UNKNOWN never counts as DEAD"
        );
    }
    let spent = ProbeRequest { round: 3, ..open };
    assert!(
        w.probes().next().is_none(),
        "the judging window takes no replies"
    );
    tick(&mut w, 70);
    assert_eq!(
        w.liveness(host(11)),
        Some(Liveness::Unknown),
        "spent probe rounds read UNKNOWN"
    );
    tick(&mut w, 80);
    assert_eq!(w.probes().next().unwrap().round, 1, "probing restarts");
    assert_eq!(
        w.probe(reply(spent, 21, SILENT), 80),
        Err(WatchRefusal::Stale)
    );
}

#[test]
fn the_quorum_counts_partitions_and_keeps_room_for_them() {
    let mut w = suspect();
    let open = w.probes().next().unwrap();
    w.probe(reply(open, 26, SILENT), 30).unwrap();
    w.probe(reply(open, 27, SILENT), 30).unwrap();
    tick(&mut w, 40);
    assert!(w.published().is_empty(), "two votes from one partition");
    w.probe(reply(open, 22, SILENT), 40).unwrap();
    tick(&mut w, 50);
    assert_eq!(w.published().len(), 1, "a vote from a second partition");

    let mut narrow = bounds();
    narrow.arbiter.hosts = 2;
    let run = |first: [(u64, Reading); 2], then: &[u64]| {
        let mut w = watch_with(&[record(1, 11, 2)], narrow);
        for t in [10, 20, 30] {
            tick(&mut w, t);
        }
        let open = w.probes().next().unwrap();
        for (prober, reading) in first {
            w.probe(reply(open, prober, reading), 30).unwrap();
        }
        for &prober in then {
            w.probe(reply(open, prober, SILENT), 30).unwrap();
        }
        tick(&mut w, 40);
        w.published().len()
    };
    assert_eq!(
        run([(26, SILENT), (27, SILENT)], &[22]),
        1,
        "a new partition replaces a repeated one"
    );
    assert_eq!(
        run([(24, Reading::Unknown), (25, Reading::Unknown)], &[22, 21]),
        1,
        "DEAD replaces UNKNOWN"
    );

    let mut w = watch_with(&[record(1, 11, 2)], narrow);
    for t in [10, 20, 30] {
        tick(&mut w, t);
    }
    let open = w.probes().next().unwrap();
    w.probe(reply(open, 21, SILENT), 30).unwrap();
    w.probe(reply(open, 25, SILENT), 30).unwrap();
    assert_eq!(
        w.probe(reply(open, 22, SILENT), 30),
        Err(WatchRefusal::Prober),
        "the vote record is full of distinct partitions"
    );
    w.probe(reply(open, 24, Reading::Alive), 30).unwrap();
    assert_eq!(w.probes().next(), None, "ALIVE vetoes a full record");
}

#[test]
fn a_reply_from_an_earlier_generation_is_stale() {
    let mut w = suspect();
    let open = w.probes().next().unwrap();
    w.sync(&[record(1, 11, 3)], &placement(), 30).unwrap();
    for t in [40, 50, 60] {
        tick(&mut w, t);
    }
    let reopened = w.probes().next().unwrap();
    assert_eq!(reopened.round, open.round);
    assert_ne!(reopened.generation, open.generation);
    let before = w.snapshot();
    let saved = ProbeRequest {
        cycle: reopened.cycle,
        ..open
    };
    assert_eq!(
        w.probe(reply(saved, 21, SILENT), 60),
        Err(WatchRefusal::Stale)
    );
    assert_eq!(w.snapshot(), before);
}

type SyncFn = fn(&mut Watch, &[ShardRecord], &[(Host, Partition)], u64) -> Result<(), WatchRefusal>;
type BeatFn = fn(&mut Watch, &[u8], fn(Host) -> Option<BeatKey>, u64) -> Result<(), WatchRefusal>;
type TickFn = fn(&mut Watch, u64, Clock, bool) -> Result<Option<RepairDemand>, WatchRefusal>;
type CheckFn = fn(&Watch, &Nominated, u64, Clock, bool) -> Option<Revalidated>;

#[test]
fn publishes_nomination_only() {
    let _: fn(Host, [u8; 16], WatchBounds) -> Result<Watch, WatchRefusal> = Watch::new;
    let _: SyncFn = Watch::sync;
    let _: BeatFn = Watch::heartbeat;
    let _: fn(&mut Watch, ProbeReply, u64) -> Result<(), WatchRefusal> = Watch::probe;
    let _: TickFn = Watch::tick;
    let _: CheckFn = Watch::revalidate;
    let _: fn(&Watch) -> &[Nominated] = Watch::published;

    let mut records: Vec<_> = (1..=6).map(|s| record(s, 11, s + 1)).collect();
    records.push(ShardRecord {
        standby: Some(host(14)),
        ..record(7, 12, 1)
    });
    records.push(ShardRecord {
        standby: None,
        ..record(8, 12, 1)
    });
    let mut b = bounds();
    b.self_suspect = 4;
    let mut w = watch_with(&records, b);
    for t in [10, 20, 30] {
        tick(&mut w, t);
    }
    assert!(dead(&w, 12) && dead(&w, 14));
    let probed: Vec<_> = w.probes().map(|r| r.suspect.get()).collect();
    assert_eq!(probed, [11, 12, 14], "every suspect is probed");
    answer(&mut w, 30, SILENT);
    tick(&mut w, 40);
    let first = w.published().to_vec();
    assert_eq!(w.census().nominations, 4, "the first capped batch");
    answer(&mut w, 40, SILENT);
    tick(&mut w, 50);
    let second = w.published().to_vec();
    assert_eq!(w.census().nominations, 6, "the deferred targets add on");
    answer(&mut w, 50, SILENT);
    tick(&mut w, 60);
    assert_eq!((first.len(), second.len()), (4, 2));
    assert!(w.published().is_empty(), "each target is nominated once");
    assert_eq!(w.census().nominations, 6, "an empty tick keeps the count");
    for (n, r) in first.iter().chain(&second).zip(&records) {
        assert_eq!(n.shard, r.shard);
        assert_eq!(
            n.nomination,
            FlipNomination {
                target: Target::of(r)
            }
        );
        assert!(valid(&w, n, 79));
        assert_eq!(
            w.revalidate(n, 65, clock(65), true),
            Some(Revalidated {
                shard: r.shard,
                target: Target::of(r),
                until_us: 75,
            }),
            "the witness expires one 10 µs window after its mint"
        );
        assert!(!valid(&w, n, 80), "the evidence is two windows old");
        assert!(!valid(&w, n, 59), "a time before the last close");
        assert!(w.revalidate(n, 60, Clock::Untrusted, true).is_none());
        assert!(w.revalidate(n, 60, clock(60), false).is_some());
    }

    w.sync(&records[1..], &placement(), 60).unwrap();
    assert!(dead(&w, 11), "losing a target keeps the owner's evidence");
    assert!(!valid(&w, &first[0], 60), "the dropped target");
    assert!(valid(&w, &first[1], 60));

    let mut bumped = records[1..].to_vec();
    bumped[0].attempts += 1;
    w.sync(&bumped, &placement(), 60).unwrap();
    assert!(!valid(&w, &first[1], 60), "the record's E changed");
    assert!(
        !valid(&w, &first[2], 60),
        "the retracked owner opened a newer generation"
    );
    for t in [70, 80, 90] {
        tick(&mut w, t);
        assert!(
            w.published().is_empty(),
            "{t}: evidence from before the change does not nominate"
        );
    }
    answer(&mut w, 90, SILENT);
    tick(&mut w, 100);
    let mut renewed = w.published().to_vec();
    answer(&mut w, 100, SILENT);
    tick(&mut w, 110);
    renewed.extend_from_slice(w.published());
    let targets: Vec<_> = renewed.iter().map(|n| n.nomination.target).collect();
    let expected: Vec<_> = bumped[..5].iter().map(Target::of).collect();
    assert_eq!(targets, expected, "every target republishes");
    assert_eq!(
        w.census().nominations,
        11,
        "a republished target counts again"
    );
    let old = first[2];
    let new = renewed[1];
    assert_eq!((old.shard, old.nomination), (new.shard, new.nomination));
    assert!(new.generation > old.generation);
    assert!(!valid(&w, &old, 110) && valid(&w, &new, 110));
}

#[test]
fn the_tick_budget_rotates_across_owners() {
    let mut records: Vec<_> = (1..=6).map(|s| record(s, 11, 1)).collect();
    records.push(record(7, 12, 1));
    let mut b = bounds();
    b.per_tick = 2;
    let mut w = watch_with(&records, b);
    for t in [10, 20, 30] {
        tick(&mut w, t);
    }
    let mut shards = Vec::new();
    for t in [40, 50] {
        answer(&mut w, t - H, SILENT);
        tick(&mut w, t);
        shards.extend(w.published().iter().map(|n| n.shard.get()));
    }
    assert!(
        shards.contains(&7),
        "the second owner publishes within two ticks"
    );
}

#[test]
fn a_quorum_in_the_last_round_holds_its_nomination() {
    let mut w = suspect();
    tick(&mut w, 40);
    tick(&mut w, 50);
    answer(&mut w, 50, SILENT);
    assert_eq!(w.probes().next().unwrap().round, 3);
    tick(&mut w, 60);
    let n = w.published().to_vec();
    assert_eq!(n.len(), 1);
    for t in [70, 80, 90] {
        answer(&mut w, t - H, SILENT);
        tick(&mut w, t);
        assert!(dead(&w, 11) && valid(&w, &n[0], t), "{t}: the cycle holds");
    }
    let held = w.probes().next().unwrap();
    assert_eq!(held.round, 3);
    w.probe(reply(held, 24, Reading::Alive), 90).unwrap();
    assert!(
        !valid(&w, &n[0], 90),
        "a veto still applies to a held cycle"
    );

    let mut single = bounds();
    single.arbiter.rounds = 1;
    let records: Vec<_> = (1..=6).map(|s| record(s, 11, 1)).collect();
    let mut w = watch_with(&records, single);
    for t in [10, 20, 30] {
        tick(&mut w, t);
    }
    answer(&mut w, 30, SILENT);
    tick(&mut w, 40);
    assert_eq!(w.published().len(), 4);
    answer(&mut w, 40, SILENT);
    tick(&mut w, 50);
    assert_eq!(
        w.published().len(),
        2,
        "a full outbox waits with the quorum held"
    );
}

#[test]
fn held_votes_expire_and_unknown_withdraws_them() {
    let mut w = suspect();
    answer(&mut w, 30, SILENT);
    tick(&mut w, 40);
    let n = w.published().to_vec();
    assert!(valid(&w, &n[0], 40));
    let held = w.probes().next().unwrap();
    w.probe(reply(held, 21, Reading::Unknown), 41).unwrap();
    assert!(!valid(&w, &n[0], 41), "one DEAD vote remains");
    w.probe(reply(held, 21, SILENT), 42).unwrap();
    assert!(valid(&w, &n[0], 42));
    for t in [50, 60, 70] {
        tick(&mut w, t);
    }
    assert!(
        !valid(&w, &n[0], 70),
        "votes older than the probe rounds lapse"
    );
}

#[test]
fn a_veto_withdraws_published_targets_and_a_new_quorum_republishes() {
    let mut w = suspect();
    answer(&mut w, 30, SILENT);
    tick(&mut w, 40);
    let first = w.published().to_vec();
    assert_eq!(first.len(), 1);
    tick(&mut w, 50);
    let held = w.probes().next().unwrap();
    w.probe(reply(held, 24, Reading::Alive), 50).unwrap();
    assert!(!valid(&w, &first[0], 50), "the veto withdraws the target");
    for t in [60, 70, 80] {
        tick(&mut w, t);
    }
    answer(&mut w, 80, SILENT);
    tick(&mut w, 90);
    assert_eq!(w.published().to_vec(), first);
    assert!(valid(&w, &first[0], 90));
}

#[test]
fn an_unobserved_close_withdraws_and_restarts_the_cycle() {
    let mut w = suspect();
    answer(&mut w, 30, SILENT);
    tick(&mut w, 40);
    let first = w.published().to_vec();
    tick(&mut w, 70);
    assert!(dead(&w, 11));
    assert!(w.published().is_empty());
    assert!(!valid(&w, &first[0], 70), "votes from before the pause");
    assert_eq!(w.probes().next().unwrap().round, 1);
    answer(&mut w, 70, SILENT);
    tick(&mut w, 80);
    assert_eq!(w.published().to_vec(), first);
    assert!(valid(&w, &first[0], 80));
}

#[test]
fn an_untrusted_clock_publishes_nothing_and_an_unhealthy_observer_publishes() {
    let mut w = suspect();
    answer(&mut w, 30, SILENT);
    w.tick(40, Clock::Untrusted, true).unwrap();
    assert!(w.published().is_empty());
    w.tick(50, clock(50), false).unwrap();
    assert_eq!(w.published().len(), 1);
}

#[test]
fn a_target_republishes_after_its_owner_recovers_or_reboots() {
    let mut w = suspect();
    answer(&mut w, 30, SILENT);
    tick(&mut w, 40);
    let first = w.published().to_vec();
    for (seq, t) in [(1, 45), (2, 55), (3, 65)] {
        w.heartbeat(&beat(11, 7, seq, &[]), key, t).unwrap();
        tick(&mut w, t + 5);
    }
    assert_eq!(w.liveness(host(11)), Some(Liveness::Alive));
    for t in [80, 90, 100] {
        tick(&mut w, t);
    }
    assert!(dead(&w, 11));
    assert!(
        !valid(&w, &first[0], 100),
        "a nomination from the earlier suspicion needs a new quorum"
    );
    answer(&mut w, 100, SILENT);
    tick(&mut w, 110);
    assert_eq!(w.published().to_vec(), first);

    w.heartbeat(&beat(11, 8, 1, &[]), key, 111).unwrap();
    assert!(
        !valid(&w, &first[0], 111),
        "a new boot withdraws the target"
    );
    for t in [120, 130, 140, 150, 160] {
        tick(&mut w, t);
    }
    answer(&mut w, 160, SILENT);
    tick(&mut w, 170);
    let rebooted = w.published().to_vec();
    assert_eq!(rebooted.len(), 1);
    assert!(rebooted[0].generation > first[0].generation);
}

#[test]
fn a_window_that_admits_a_silent_suspects_healthy_heartbeat_publishes_no_nomination() {
    let mut w = suspect();
    answer(&mut w, 30, SILENT);
    w.heartbeat(&beat(11, 7, 1, &[]), key, 35).unwrap();
    tick(&mut w, 40);
    assert!(
        w.published().is_empty(),
        "the window that closed at 40 admitted the suspect's healthy heartbeat: {:?}",
        w.published()
    );
}

#[test]
fn a_silent_suspects_healthy_heartbeat_ends_revalidation_of_its_nomination() {
    let mut w = suspect();
    answer(&mut w, 30, SILENT);
    tick(&mut w, 40);
    let first = w.published().to_vec();
    assert_eq!(first.len(), 1);
    assert!(valid(&w, &first[0], 41));
    w.heartbeat(&beat(11, 7, 1, &[]), key, 42).unwrap();
    assert!(
        !valid(&w, &first[0], 43),
        "the suspect's healthy heartbeat arrived at 42"
    );
}

#[test]
fn an_unhealthy_heartbeat_behind_a_healthy_one_ends_the_returning_state() {
    let mut w = suspect();
    answer(&mut w, 30, SILENT);
    tick(&mut w, 40);
    let first = w.published().to_vec();
    assert_eq!(first.len(), 1);
    w.heartbeat(&beat(11, 7, 1, &[]), key, 42).unwrap();
    assert!(!valid(&w, &first[0], 43));
    let unhealthy = Header {
        healthy: false,
        ..header(11, 7, 2)
    };
    w.heartbeat(&sealed(&unhealthy, &[], OWN), key, 44).unwrap();
    assert!(valid(&w, &first[0], 45));
}

#[test]
fn a_silent_suspect_heard_in_one_window_of_two_revalidates_once_its_return_is_the_dwell_and_the_exit_windows_old()
 {
    let mut w = suspect();
    answer(&mut w, 30, SILENT);
    tick(&mut w, 40);
    let first = w.published().to_vec();
    assert_eq!(first.len(), 1);
    let span = bounds().detect.dwell + u64::from(bounds().detect.exit_windows) * H;
    assert_eq!(span, 50);
    for (seq, heard) in [(1, 42), (2, 62), (3, 82)] {
        w.heartbeat(&beat(11, 7, seq, &[]), key, heard).unwrap();
        assert!(!valid(&w, &first[0], heard + 1), "{heard}");
        let close = heard + 8;
        tick(&mut w, close);
        answer(&mut w, close, SILENT);
        assert!(!valid(&w, &first[0], (close + 1).min(42 + span - 1)));
        if close + H < 42 + span {
            tick(&mut w, close + H);
            answer(&mut w, close + H, SILENT);
        }
    }
    assert!(!valid(&w, &first[0], 42 + span - 1));
    assert!(
        valid(&w, &first[0], 42 + span),
        "the first heartbeat of the return arrived at 42"
    );
}

#[test]
fn a_silent_suspect_stays_returning_through_the_empty_windows_its_delivery_bound_allows() {
    let mut b = bounds();
    (b.detect.d, b.detect.jitter) = (5, 20);
    let mut w = watch_with(&[record(1, 11, 2)], b);
    for t in [10, 20, 30, 40, 50] {
        tick(&mut w, t);
    }
    assert!(dead(&w, 11));
    answer(&mut w, 50, SILENT);
    tick(&mut w, 60);
    let first = w.published().to_vec();
    assert_eq!(first.len(), 1);
    w.heartbeat(&beat(11, 7, 1, &[]), key, 61).unwrap();
    for t in [70, 80, 90] {
        tick(&mut w, t);
        answer(&mut w, t, SILENT);
    }
    assert!(
        !valid(&w, &first[0], 91),
        "a heartbeat sent h + jitter behind the one taken at 61 is due by 91"
    );
    tick(&mut w, 100);
    answer(&mut w, 100, SILENT);
    assert!(valid(&w, &first[0], 101), "three windows closed empty");
}

fn two_owners_heard_in_one_window_of_two_and_a_third_that_stops() -> (Vec<u32>, Option<RepairDemand>)
{
    let records = [record(1, 11, 2), record(2, 12, 2), record(3, 14, 2)];
    let mut w = watch(&records);
    let (mut shards, mut repair) = (Vec::new(), None);
    for n in 1..=11 {
        let t = n * H;
        if n <= 4 {
            w.heartbeat(&beat(14, 7, n, &[]), key, t - 5).unwrap();
        }
        if n >= 4 && n % 2 == 0 {
            for owner in [11, 12] {
                w.heartbeat(&beat(owner, 7, n, &[]), key, t - 5).unwrap();
            }
        }
        answer(&mut w, t - H, SILENT);
        repair = tick(&mut w, t).or(repair);
        shards.extend(w.published().iter().map(|n| n.shard.get()));
    }
    (shards, repair)
}

#[test]
fn two_silent_suspects_heard_in_one_window_of_two_leave_the_self_suspicion_count() {
    let (shards, repair) = two_owners_heard_in_one_window_of_two_and_a_third_that_stops();
    assert_eq!(
        repair, None,
        "owners 11 and 12 are heard at 35, 55, 75 and 95, and owner 14 alone is silent from 70"
    );
    assert!(
        shards.contains(&3),
        "owner 14 stopped behind its heartbeat at 35: {shards:?}"
    );
    let (shards, repair) = planted(
        "returning-reads-dead",
        two_owners_heard_in_one_window_of_two_and_a_third_that_stops,
    );
    assert_eq!(
        repair.map(|repair| repair.suspects),
        Some(3),
        "with the returning rule off, owners 11 and 12 count beside owner 14 at 70"
    );
    assert!(!shards.contains(&3), "{shards:?}");
}

fn three_owners_heard_in_one_window_of(every: u64, stagger: u64) -> (Vec<u32>, Option<usize>) {
    let records = [record(1, 11, 2), record(2, 12, 2), record(3, 14, 2)];
    let mut w = watch(&records);
    let (mut shards, mut last) = (Vec::new(), None);
    for n in 1..=18 {
        let t = n * H;
        for (i, owner) in [11, 12, 14].into_iter().enumerate() {
            if n == 4 || (n > 4 && (n + i as u64 * stagger).is_multiple_of(every)) {
                w.heartbeat(&beat(owner, 7, n, &[]), key, t - 5).unwrap();
            }
        }
        answer(&mut w, t - H, SILENT);
        last = tick(&mut w, t).map(|repair| repair.suspects);
        shards.extend(w.published().iter().map(|n| n.shard.get()));
    }
    (shards, last)
}

#[test]
fn three_silent_suspects_heard_now_and_then_hold_the_observer_in_self_suspicion_past_their_return_span()
 {
    for (every, stagger) in [(2, 0), (3, 1), (4, 1), (5, 1)] {
        let (shards, last) = three_owners_heard_in_one_window_of(every, stagger);
        assert_eq!(
            (shards, last),
            (vec![], Some(3)),
            "one window of {every}: each owner is first heard at 35, the return span of 50 ends at 85, and the run ends at 180"
        );
        let rule_off = planted("returning-reads-dead", || {
            three_owners_heard_in_one_window_of(every, stagger)
        });
        assert_eq!(rule_off, (vec![], Some(3)), "one window of {every}");
    }
}

#[test]
fn record_read_age_admitted_and_exported() {
    let records = [record(1, 11, 2), record(2, 12, 2)];
    let mut w = watch(&records);
    let mut sender = Machine::new(serving_bounds(), &crate::storage::next_session());
    sender.step(Event::Refresh { at: 400 });
    let age = sender.read_age(700);
    assert_eq!(age, Some(300));
    w.sent(1, 800).unwrap();
    w.heartbeat(&acking(11, 7, 1, 1, &[entry(1, age)]), key, 900)
        .unwrap();
    assert_eq!(
        w.peer_read_at(),
        Some(500),
        "the send time of the acknowledged heartbeat minus the age"
    );
    w.heartbeat(&acking(11, 7, 2, 9, &[entry(1, Some(1))]), key, 950)
        .unwrap();
    assert_eq!(w.peer_read_at(), Some(500), "an unknown acknowledgment");

    w.sent(2, 1_000).unwrap();
    w.heartbeat(&beat(12, 7, 1, &[]), key, 1_005).unwrap();
    let mut altered = acking(12, 7, 2, 2, &[entry(2, Some(100))]);
    altered[beat::HEADER_LEN + beat::READ_AGE_AT + 7] ^= 0x40;
    let untouched = w.snapshot();
    assert_eq!(
        w.heartbeat(&altered, key, 1_010),
        Err(WatchRefusal::Beat(BeatError::Tag))
    );
    assert_eq!(w.snapshot(), untouched);
    let three = [
        entry(1, Some(500)),
        entry(2, Some(100)),
        entry(3, Some(300)),
    ];
    w.heartbeat(&acking(12, 7, 2, 2, &three), key, 1_010)
        .unwrap();
    assert_eq!(w.peer_read_at(), Some(900), "the newest read of the three");
    w.heartbeat(&acking(12, 7, 3, 2, &[entry(2, Some(5_000))]), key, 1_040)
        .unwrap();
    assert_eq!(w.peer_read_at(), Some(900), "an age above the send time");
    w.heartbeat(&acking(11, 8, 1, 2, &[entry(1, Some(50))]), key, 1_050)
        .unwrap();
    assert_eq!(
        w.peer_read_at(),
        Some(950),
        "a new boot's first heartbeat counts with a fresh acknowledgment"
    );
    for s in 3..=5 {
        w.sent(s, 2_000 + s).unwrap();
    }
    w.heartbeat(&acking(12, 7, 4, 2, &[entry(2, Some(1))]), key, 2_010)
        .unwrap();
    assert_eq!(
        w.peer_read_at(),
        Some(950),
        "the acknowledged heartbeat left the last D"
    );

    let mut serving = Machine::new(serving_bounds(), &crate::storage::next_session());
    serving.step(w.peer_event());
    assert_eq!(serving.withhold().peer_read_at(), Some(950));

    let mut w = watch(&records);
    w.sent(1, 10).unwrap();
    w.heartbeat(&acking(11, 7, 1, 1, &[entry(1, None)]), key, 20)
        .unwrap();
    assert_eq!(w.peer_read_at(), None);
    assert_eq!(w.peer_event(), Event::Peer { read_at: None });
    assert_eq!(Withhold::default().read_age(5), None);
    let mut refreshed = Withhold::default();
    refreshed.refresh(10);
    assert_eq!(refreshed.read_age(9), None, "a time before the refresh");
}

#[test]
fn a_later_heartbeat_with_an_earlier_read_leaves_the_peer_read_time() {
    let records = [record(1, 11, 2), record(2, 12, 2)];
    let mut w = watch(&records);
    w.sent(1, 800).unwrap();
    w.heartbeat(&acking(11, 7, 1, 1, &[entry(1, Some(100))]), key, 900)
        .unwrap();
    assert_eq!(w.peer_read_at(), Some(700));
    w.heartbeat(&acking(12, 7, 1, 1, &[entry(2, Some(300))]), key, 910)
        .unwrap();
    assert_eq!(w.peer_read_at(), Some(700), "another peer's earlier read");
    w.heartbeat(&acking(11, 7, 2, 1, &[entry(1, Some(250))]), key, 920)
        .unwrap();
    assert_eq!(
        w.peer_read_at(),
        Some(700),
        "the same peer's next heartbeat with a greater age"
    );
}

#[test]
fn partition_event_against_self_suspicion_threshold() {
    let records = [record(1, 11, 2), record(2, 12, 2), record(3, 14, 2)];
    for (threshold, nominates) in [(3, true), (2, false)] {
        let mut b = bounds();
        b.self_suspect = threshold;
        let mut w = watch_with(&records, b);
        let mut repair = None;
        let mut shards = Vec::new();
        for (seq, t) in (1..=5).map(|n| (n, n * H)) {
            w.heartbeat(&beat(14, 7, seq, &[entry(3, None)]), key, t - 5)
                .unwrap();
            answer(&mut w, t - H, SILENT);
            repair = tick(&mut w, t).or(repair);
            shards.extend(w.published().iter().map(|n| n.shard.get()));
        }
        assert!(dead(&w, 11) && dead(&w, 12) && !dead(&w, 14));
        if nominates {
            assert_eq!(repair, None);
            assert_eq!(shards, [1, 2]);
        } else {
            assert_eq!(
                repair,
                Some(RepairDemand {
                    suspects: 2,
                    until: 70
                })
            );
            assert!(shards.is_empty());
        }
    }
}

/// A tick's time, the repair demand it returned, the census behind it as the peers tracked, the peers suspected and
/// the dwell left, and the shards it published.
type Ticked = (
    u64,
    Option<RepairDemand>,
    (usize, usize, Option<u64>),
    Vec<u32>,
);

fn ticked(w: &mut Watch, t: u64) -> Ticked {
    let demand = tick(w, t);
    let census = w.census();
    let census = (census.tracked, census.suspected, census.suspect_left);
    let mut shards: Vec<u32> = w.published().iter().map(|n| n.shard.get()).collect();
    shards.sort_unstable();
    (t, demand, census, shards)
}

fn demand(suspects: usize, until: u64) -> Option<RepairDemand> {
    Some(RepairDemand { suspects, until })
}

/// A tick ahead of the third empty window, one that counts three silent hosts, and one that counts two of two.
fn unsuspected(t: u64) -> Ticked {
    (t, None, (3, 0, Some(0)), vec![])
}

fn at_three(t: u64) -> Ticked {
    (t, demand(3, t + 20), (3, 3, Some(20)), vec![])
}

fn at_two(t: u64, shards: &[u32]) -> Ticked {
    (t, None, (2, 2, Some(0)), shards.to_vec())
}

/// The ticks from 10 to 120 of an observer that is the standby of owners 11, 12 and 14, each silent from the start.
/// The probers read each of them dead, and answer nothing ahead of the tick at `unanswered`. The records of the sync
/// ahead of the tick at `leaves` name 11 and 12 alone.
fn three_silent_owners(leaves: Option<u64>, unanswered: Option<u64>) -> Vec<Ticked> {
    let records = [record(1, 11, 2), record(2, 12, 2), record(3, 14, 2)];
    let mut w = watch(&records);
    let ticks = (1..=12).map(|n| n * H).map(|t| {
        if unanswered != Some(t) {
            answer(&mut w, t - H, SILENT);
        }
        if leaves == Some(t) {
            w.sync(&records[..2], &placement(), t).unwrap();
        }
        ticked(&mut w, t)
    });
    ticks.collect()
}

#[test]
fn three_silent_owners_the_records_name_hold_self_suspicion_at_every_tick() {
    let mut expected = vec![unsuspected(10), unsuspected(20)];
    expected.extend((3..=12).map(|n| at_three(n * H)));
    assert_eq!(three_silent_owners(None, None), expected);
}

#[test]
fn a_sync_that_stops_naming_a_silent_owner_ends_its_count_and_not_the_dwell() {
    let mut expected = vec![unsuspected(10), unsuspected(20), at_three(30)];
    expected.push((40, demand(2, 50), (2, 2, Some(10)), vec![]));
    expected.push(at_two(50, &[1, 2]));
    expected.extend((6..=12).map(|n| at_two(n * H, &[])));
    assert_eq!(three_silent_owners(Some(40), None), expected);
}

/// The tick at 50 counts three and sets the deadline 70. The probe cycle that ran under the self-suspicion is spent
/// by 70, so the targets left wait for the votes of the next one: held back once, they are published a tick later.
#[test]
fn a_later_sync_leaves_the_deadline_of_the_last_tick_at_three() {
    for (unanswered, published) in [(None, 90), (Some(90), 100)] {
        let mut expected = vec![unsuspected(10), unsuspected(20)];
        expected.extend([30, 40, 50].map(at_three));
        expected.push((60, demand(2, 70), (2, 2, Some(10)), vec![]));
        expected.extend((7..=12).map(|n| n * H).map(|t| match t == published {
            true => at_two(t, &[1, 2]),
            false => at_two(t, &[]),
        }));
        assert_eq!(three_silent_owners(Some(60), unanswered), expected);
    }
}

/// The ticks from 10 to 140 of the standby of owner 11. Owners 11 and 12 of one partition beat to 40 and are lost.
/// Host 14 beats throughout when `alive` and is silent from the start otherwise, and the record of owner 12's shard
/// names it standby when `named`. The probers read every suspect dead.
fn partition_lost_beside_a_standby(named: bool, alive: bool) -> Vec<Ticked> {
    let beside = ShardRecord {
        standby: named.then(|| host(14)),
        ..record(2, 12, 2)
    };
    let mut w = watch(&[record(1, 11, 2), beside]);
    let ticks = (1..=14).map(|n| (n, n * H)).map(|(n, t)| {
        let beating = [(11, t <= 40), (12, t <= 40), (14, alive)];
        for (sender, _) in beating.into_iter().filter(|(_, beats)| *beats) {
            w.heartbeat(&beat(sender, 7, n, &[]), key, t - 5).unwrap();
        }
        answer(&mut w, t - H, SILENT);
        ticked(&mut w, t)
    });
    ticks.collect()
}

#[test]
fn a_lost_standby_that_a_record_still_names_holds_the_partitions_nomination() {
    let mut expected = vec![unsuspected(10), unsuspected(20)];
    expected.extend([30, 40, 50, 60].map(|t| (t, None, (3, 1, Some(0)), vec![])));
    expected.extend((7..=14).map(|n| at_three(n * H)));
    assert_eq!(partition_lost_beside_a_standby(true, false), expected);
}

#[test]
fn control_beside_a_live_or_an_unnamed_standby_the_partition_s_owner_is_nominated_once() {
    for (named, alive) in [(false, false), (true, true)] {
        let tracked = 2 + usize::from(named);
        let ticks = (1..=14).map(|n| n * H).map(|t| {
            let suspected = if t < 70 { 0 } else { 2 };
            let shards = if t == 80 { vec![1] } else { vec![] };
            (t, None, (tracked, suspected, Some(0)), shards)
        });
        let rows = partition_lost_beside_a_standby(named, alive);
        assert_eq!(rows, ticks.collect::<Vec<Ticked>>(), "named {named}");
    }
}

#[test]
fn a_vetoed_suspect_leaves_the_count_until_new_dead_evidence() {
    let mut b = bounds();
    b.self_suspect = 2;
    let mut w = watch_with(&[record(1, 11, 2), record(2, 12, 2)], b);
    for t in [10, 20] {
        tick(&mut w, t);
    }
    assert_eq!(
        tick(&mut w, 30),
        Some(RepairDemand {
            suspects: 2,
            until: 50
        })
    );
    w.probe(reply(request_for(&w, 11), 24, Reading::Alive), 30)
        .unwrap();
    assert_eq!(
        tick(&mut w, 40),
        Some(RepairDemand {
            suspects: 1,
            until: 50
        })
    );
    for t in [50, 60, 70] {
        assert_eq!(tick(&mut w, t), None, "{t}: the veto outlasts its phase");
    }
    w.probe(reply(request_for(&w, 11), 21, SILENT), 70).unwrap();
    assert_eq!(
        tick(&mut w, 80),
        Some(RepairDemand {
            suspects: 2,
            until: 100
        })
    );

    let mut w = watch_with(&[record(1, 11, 2), record(2, 12, 2)], b);
    let mut last = None;
    for t in [10, 20, 30, 40, 50, 60, 70] {
        last = tick(&mut w, t);
    }
    assert_eq!(w.liveness(host(11)), Some(Liveness::Unknown));
    assert_eq!(
        last,
        Some(RepairDemand {
            suspects: 2,
            until: 90
        }),
        "a spent probe cycle keeps its suspicion counted"
    );
}

#[test]
fn a_window_that_reads_alive_ends_a_veto() {
    let mut b = bounds();
    b.self_suspect = 2;
    let mut w = watch_with(&[record(1, 11, 2), record(2, 12, 2)], b);
    for t in [10, 20] {
        tick(&mut w, t);
    }
    assert_eq!(
        tick(&mut w, 30),
        Some(RepairDemand {
            suspects: 2,
            until: 50
        })
    );
    w.probe(reply(request_for(&w, 11), 24, Reading::Alive), 30)
        .unwrap();
    for (seq, t) in [(1, 35), (2, 45), (3, 55)] {
        w.heartbeat(&beat(11, 7, seq, &[]), key, t).unwrap();
        tick(&mut w, t + 5);
    }
    assert_eq!(
        w.liveness(host(11)),
        Some(Liveness::Alive),
        "two healthy windows and the dwell end the vetoed suspicion"
    );
    for t in [70, 80] {
        assert_eq!(tick(&mut w, t), None, "{t}: one suspect stands");
    }
    assert_eq!(
        tick(&mut w, 90),
        Some(RepairDemand {
            suspects: 2,
            until: 110
        }),
        "the peer's next suspicion counts with no DEAD vote"
    );
}

#[test]
fn an_alive_reply_to_a_peer_outside_a_probe_round_is_stale() {
    let mut w = suspect();
    let request = request_for(&w, 11);
    w.probe(reply(request, 21, Reading::Alive), 30).unwrap();
    let vetoed = w.snapshot();
    let current = ProbeRequest {
        cycle: request.cycle + 1,
        ..request
    };
    assert_eq!(
        w.probe(reply(current, 22, Reading::Alive), 31),
        Err(WatchRefusal::Stale),
        "the vetoed peer's own cycle takes no reply"
    );
    assert_eq!(w.snapshot(), vetoed);
}

#[test]
fn an_untargeted_suspect_is_probed_and_vetoable() {
    let records = [
        record(1, 11, 2),
        ShardRecord {
            standby: Some(host(14)),
            ..record(2, 12, 2)
        },
    ];
    let mut b = bounds();
    b.self_suspect = 2;
    let mut w = watch_with(&records, b);
    for (seq, t) in [(1, 10), (2, 20), (3, 30)] {
        w.heartbeat(&beat(14, 7, seq, &[]), key, t - 5).unwrap();
        tick(&mut w, t);
    }
    w.probe(reply(request_for(&w, 12), 24, Reading::Alive), 30)
        .unwrap();
    w.heartbeat(&beat(14, 7, 4, &[]), key, 35).unwrap();
    answer(&mut w, 30, SILENT);
    assert_eq!(
        tick(&mut w, 40),
        Some(RepairDemand {
            suspects: 1,
            until: 50
        }),
        "the dwell from the two suspects at 30 holds"
    );
    assert!(w.published().is_empty(), "the dwell suppresses owner 11");
    w.heartbeat(&beat(14, 7, 5, &[]), key, 45).unwrap();
    assert_eq!(tick(&mut w, 50), None);
    let shards: Vec<_> = w.published().iter().map(|n| n.shard.get()).collect();
    assert_eq!(
        shards,
        [1],
        "the vetoed untargeted suspect left the count, so owner 11 nominates at the deadline"
    );
}

#[test]
fn self_suspicion_withdraws_revalidation_of_held_nominations() {
    let mut b = bounds();
    b.self_suspect = 2;
    let mut w = watch_with(&[record(1, 11, 2), record(2, 12, 2)], b);
    let mut published = Vec::new();
    for (seq, t) in (1..=7).map(|n| (n, n * H)) {
        if t <= 40 {
            w.heartbeat(&beat(12, 7, seq, &[]), key, t - 5).unwrap();
        }
        answer(&mut w, t - H, SILENT);
        tick(&mut w, t);
        published.extend(w.published().iter().copied());
        if t == 60 {
            assert!(valid(&w, &published[0], t), "below the threshold");
        }
    }
    assert_eq!(published.len(), 1);
    assert!(dead(&w, 12));
    assert!(
        !valid(&w, &published[0], 70),
        "the observer suspects itself"
    );

    let mut short = bounds();
    short.self_suspect = 2;
    short.arbiter.dwell = H;
    let mut w = watch_with(&[record(1, 11, 2), record(2, 12, 2)], short);
    for (seq, t) in (1..=6).map(|n| (n, n * H)) {
        if t <= 40 {
            w.heartbeat(&beat(12, 7, seq, &[]), key, t - 5).unwrap();
        }
        answer(&mut w, t - H, SILENT);
        tick(&mut w, t);
        published.extend(w.published().iter().copied());
    }
    let n = published[1];
    answer(&mut w, 60, SILENT);
    tick(&mut w, 70);
    assert!(!valid(&w, &n, 75), "inside the dwell");
    assert!(
        !valid(&w, &n, 82),
        "the last tick's self-suspicion holds past its dwell until the next tick"
    );
}

/// Hosts 11, 267 and 523 have equal keys modulo 256, and the records alternate between them, so each lookup after
/// the first starts at another host's roster place. The sync tracks each host exactly once, in first-record order,
/// and its refusals leave the detector unchanged.
#[test]
fn sync_tracks_hosts_with_equal_key_residues_once_in_first_appearance_order() {
    let places: Vec<_> = [(11, 1), (267, 2), (523, 3), (21, 4), (OWN, 9)]
        .into_iter()
        .map(|(h, p)| (host(h), Partition(p)))
        .collect();
    let owners = [11, 267, 523, 267, 11, 523, 11];
    let records: Vec<_> = (1..)
        .zip(owners)
        .map(|(shard, owner)| record(shard, owner, 0))
        .collect();
    let mut w = Watch::new(host(OWN), OBS_BOOT, bounds()).unwrap();
    w.sync(&records, &places, 0).unwrap();
    for h in [11, 267, 523] {
        assert_eq!(w.liveness(host(h)), Some(Liveness::Alive), "host {h}");
    }
    assert_eq!(w.liveness(host(21)), None, "an unnamed placement entry");
    for t in [10, 20, 30] {
        tick(&mut w, t);
    }
    let probed: Vec<_> = w
        .probes()
        .map(|r| (r.suspect.get(), r.generation.0))
        .collect();
    assert_eq!(probed, [(11, 1), (267, 2), (523, 3)]);

    let before = w.snapshot();
    let mut unplaced = records.clone();
    unplaced.push(record(8, 779, 0));
    assert_eq!(
        w.sync(&unplaced, &places, 30),
        Err(WatchRefusal::Placement),
        "host 779 shares the residue and has no placement"
    );
    let mut repeated = records.clone();
    repeated.push(record(2, 21, 0));
    assert_eq!(
        w.sync(&repeated, &places, 30),
        Err(WatchRefusal::Duplicate),
        "shard 2 repeats with five records between its two uses"
    );
    assert_eq!(w.snapshot(), before);
    w.sync(&records[..2], &places, 30).unwrap();
    assert_eq!(w.liveness(host(523)), None, "a host no record names");
}

type SyncCase<'a> = (
    &'a [ShardRecord],
    &'a [(Host, Partition)],
    u64,
    WatchRefusal,
);

#[test]
fn sync_and_tick_refusals_leave_the_detector_unchanged() {
    let mut w = watch(&[record(1, 11, 2)]);
    tick(&mut w, 10);
    let before = w.snapshot();
    let many: Vec<_> = (1..=17).map(|s| record(s, 11, 1)).collect();
    let mut wide = placement();
    wide.extend((30..32).map(|h| (host(h), Partition(9))));
    let mut twice = placement();
    twice[2] = (host(11), Partition(7));
    let cases: [SyncCase; 7] = [
        (&many, &placement(), 10, WatchRefusal::Shards),
        (&[record(1, 11, 2)], &wide, 10, WatchRefusal::Placement),
        (
            &[record(1, 11, 2), record(1, 12, 2)],
            &placement(),
            10,
            WatchRefusal::Duplicate,
        ),
        (&[record(1, 11, 2)], &twice, 10, WatchRefusal::Duplicate),
        (
            &[record(1, 13, 2)],
            &placement(),
            10,
            WatchRefusal::Placement,
        ),
        (&[record(1, 11, 2)], &placement(), 9, WatchRefusal::Time),
        (
            &[record(1, 11, 2)],
            &placement(),
            u64::MAX,
            WatchRefusal::Time,
        ),
    ];
    for (records, placement, now, refusal) in cases {
        assert_eq!(w.sync(records, placement, now), Err(refusal));
        assert_eq!(w.snapshot(), before, "{refusal:?} changed the detector");
    }
    for now in [9, u64::MAX] {
        assert_eq!(w.tick(now, clock(now), true), Err(WatchRefusal::Time));
        assert_eq!(w.snapshot(), before);
    }
    for records in [&[record(1, 11, 2)][..], &[]] {
        let mut w = watch(records);
        tick(&mut w, 10);
        tick(&mut w, 15);
        let before = w.snapshot();
        assert_eq!(
            w.sync(&[record(1, 11, 3)], &placement(), 12),
            Err(WatchRefusal::Time),
            "a sync before the last tick"
        );
        assert_eq!(w.snapshot(), before);
    }
    let mut long = bounds();
    long.arbiter.dwell = 1_000;
    let mut late = Watch::new(host(OWN), OBS_BOOT, long).unwrap();
    assert_eq!(
        late.sync(&[record(1, 11, 2)], &placement(), u64::MAX - 500),
        Err(WatchRefusal::Time),
        "the dwell deadline from now overflows"
    );

    w.sync(&[record(2, 12, 2)], &placement(), 10).unwrap();
    assert_eq!(
        w.heartbeat(&beat(11, 7, 1, &[]), key, 11),
        Err(WatchRefusal::Beat(BeatError::Sender)),
        "a dropped host"
    );

    let base = bounds();
    let mut variants = [base; 8];
    variants[0].arbiter.rounds = u32::MAX;
    variants[1].arbiter.k = MAX_PROBERS + 1;
    variants[1].arbiter.hosts = MAX_PROBERS + 1;
    variants[2].shards = 0;
    variants[3].per_tick = 0;
    variants[4].self_suspect = 1;
    variants[5].self_suspect = base.detect.hosts + 1;
    variants[6].arbiter.h = H + 1;
    variants[6].arbiter.dwell = H + 1;
    let wide = u64::MAX / u64::from(base.arbiter.rounds);
    variants[7].detect.h = wide;
    variants[7].detect.dwell = wide;
    variants[7].arbiter.h = wide;
    variants[7].arbiter.dwell = wide;
    for v in variants {
        assert_eq!(v.validate().err(), Some(WatchRefusal::Bounds), "{v:?}");
    }
    let mut edge = base;
    edge.arbiter.rounds = u32::MAX - 1;
    assert!(edge.validate().is_ok());
    let mut edge = variants[7];
    edge.detect.jitter = 0;
    assert!(
        edge.validate().is_ok(),
        "a vote lifetime of the whole clock range fits"
    );
    assert_eq!(
        Watch::new(host(OWN), [0; 16], base).err(),
        Some(WatchRefusal::Beat(BeatError::Field)),
        "a zero observer boot equals the acknowledgment of a peer that received nothing"
    );

    let mut w = suspect();
    let open = w.probes().next().unwrap();
    w.probe(reply(open, 21, SILENT), 30).unwrap();
    let mut moved = placement();
    moved[3].1 = Partition(8);
    w.sync(&[record(1, 11, 2)], &moved, 30).unwrap();
    assert_eq!(
        w.probe(reply(open, 22, SILENT), 30),
        Err(WatchRefusal::Stale),
        "a prober that moved partition ends the cycle"
    );
    let mut w = suspect();
    let open = w.probes().next().unwrap();
    let mut owner_moved = placement();
    owner_moved[0].1 = Partition(8);
    w.sync(&[record(1, 11, 2)], &owner_moved, 30).unwrap();
    assert_eq!(
        w.probe(reply(open, 21, SILENT), 30),
        Err(WatchRefusal::Stale),
        "a partition change opens a newer observation generation"
    );
}

fn classed(request: ProbeRequest, prober: u64, class: u32, reading: Reading) -> ProbeReply {
    ProbeReply {
        class: ObserverClass(class),
        ..reply(request, prober, reading)
    }
}

const GRAY: Reading = Reading::Dead(Failure::Gray);

#[test]
fn gray_votes_need_a_second_class_and_eviction_keeps_one() {
    let mut w = suspect();
    let open = w.probes().next().unwrap();
    w.probe(classed(open, 21, 1, GRAY), 30).unwrap();
    w.probe(classed(open, 22, 1, GRAY), 30).unwrap();
    tick(&mut w, 40);
    assert!(w.published().is_empty(), "two partitions of one class");
    w.probe(classed(open, 22, 2, GRAY), 40).unwrap();
    tick(&mut w, 50);
    assert_eq!(w.published().len(), 1, "a second class corroborates");

    let mut narrow = bounds();
    narrow.arbiter.hosts = 2;
    let mut w = watch_with(&[record(1, 11, 2)], narrow);
    for t in [10, 20, 30] {
        tick(&mut w, t);
    }
    let open = w.probes().next().unwrap();
    w.probe(classed(open, 26, 2, GRAY), 30).unwrap();
    w.probe(classed(open, 27, 1, GRAY), 30).unwrap();
    assert_eq!(
        w.probe(classed(open, 24, 3, Reading::Unknown), 30),
        Err(WatchRefusal::Prober),
        "UNKNOWN takes no counting vote's place"
    );
    w.probe(classed(open, 22, 1, GRAY), 30).unwrap();
    tick(&mut w, 40);
    assert_eq!(
        w.published().len(),
        1,
        "the evicted vote is the one whose class the new vote keeps"
    );

    for second in [24, 26] {
        let mut w = watch_with(&[record(1, 11, 2)], narrow);
        for t in [10, 20, 30] {
            tick(&mut w, t);
        }
        let open = w.probes().next().unwrap();
        w.probe(classed(open, 21, 1, GRAY), 30).unwrap();
        w.probe(classed(open, 22, 1, GRAY), 30).unwrap();
        tick(&mut w, 40);
        assert!(w.published().is_empty(), "two partitions of one class");
        let open = w.probes().next().unwrap();
        assert_eq!(
            w.probe(classed(open, 25, 1, GRAY), 40),
            Err(WatchRefusal::Prober),
            "a third vote of the same class takes no place"
        );
        w.probe(classed(open, second, 2, GRAY), 40).unwrap();
        tick(&mut w, 50);
        assert_eq!(
            w.published().len(),
            1,
            "prober {second} of a second class takes the place of a vote whose class another keeps"
        );
    }
}

#[test]
fn an_alive_reply_vetoes_in_the_judging_window_and_after_a_later_vote() {
    let mut w = suspect();
    let open = w.probes().next().unwrap();
    for t in [40, 50, 60] {
        tick(&mut w, t);
    }
    assert!(
        w.probes().next().is_none(),
        "the judging window issues nothing"
    );
    assert_eq!(
        w.probe(reply(ProbeRequest { round: 3, ..open }, 21, SILENT), 60),
        Err(WatchRefusal::Stale),
        "DEAD in the judging window"
    );
    w.probe(reply(open, 24, Reading::Alive), 60).unwrap();
    tick(&mut w, 70);
    assert_eq!(
        tick(&mut w, 80),
        None,
        "the veto survives the judging window"
    );

    let mut w = suspect();
    let open = w.probes().next().unwrap();
    tick(&mut w, 40);
    let round2 = w.probes().next().unwrap();
    w.probe(reply(round2, 24, SILENT), 40).unwrap();
    w.probe(reply(open, 24, Reading::Alive), 41).unwrap();
    assert!(
        w.probes().next().is_none(),
        "an earlier-round ALIVE still vetoes"
    );
}

#[test]
fn replies_are_dated_by_their_issuance_and_floors_survive_eviction() {
    let mut w = suspect();
    let open = w.probes().next().unwrap();
    w.probe(reply(open, 21, SILENT), 30).unwrap();
    w.probe(reply(open, 22, SILENT), 30).unwrap();
    tick(&mut w, 40);
    let n = w.published().to_vec();
    for t in [50, 60, 70] {
        tick(&mut w, t);
    }
    assert!(!valid(&w, &n[0], 70), "the votes lapsed");
    let held = w.probes().next().unwrap();
    assert!(
        held.issued > open.issued,
        "each window issues a new request"
    );
    w.probe(reply(open, 21, SILENT), 70).unwrap();
    w.probe(reply(open, 22, SILENT), 70).unwrap();
    assert!(
        !valid(&w, &n[0], 70),
        "a delayed reply counts from its issuance and renews nothing"
    );
    w.probe(reply(held, 21, SILENT), 70).unwrap();
    w.probe(reply(held, 22, SILENT), 70).unwrap();
    assert!(valid(&w, &n[0], 70), "fresh issuances renew the quorum");
    let unissued = ProbeRequest {
        issued: held.issued + 1,
        ..held
    };
    let before = w.snapshot();
    assert_eq!(
        w.probe(reply(unissued, 24, SILENT), 70),
        Err(WatchRefusal::Stale),
        "an issuance after the suspect's last window close"
    );
    assert_eq!(w.snapshot(), before);

    let mut narrow = bounds();
    narrow.arbiter.hosts = 2;
    let mut w = watch_with(&[record(1, 11, 2)], narrow);
    for t in [10, 20, 30] {
        tick(&mut w, t);
    }
    let open = w.probes().next().unwrap();
    w.probe(reply(open, 27, SILENT), 30).unwrap();
    w.probe(reply(open, 26, SILENT), 30).unwrap();
    tick(&mut w, 40);
    let round2 = w.probes().next().unwrap();
    w.probe(reply(round2, 27, SILENT), 40).unwrap();
    w.probe(reply(round2, 26, SILENT), 40).unwrap();
    w.probe(reply(round2, 22, SILENT), 40).unwrap();
    let before = w.snapshot();
    assert_eq!(
        w.probe(reply(open, 27, SILENT), 40),
        Err(WatchRefusal::Stale),
        "the evicted prober's older issuance"
    );
    assert_eq!(w.snapshot(), before);
}

#[test]
fn a_lapsed_vote_frees_its_place_for_a_new_prober() {
    let mut narrow = bounds();
    narrow.arbiter.hosts = 2;
    narrow.arbiter.rounds = 1;
    let mut w = watch_with(&[record(1, 11, 2)], narrow);
    for t in [10, 20, 30] {
        tick(&mut w, t);
    }
    let open = w.probes().next().unwrap();
    w.probe(reply(open, 21, SILENT), 30).unwrap();
    w.probe(reply(open, 22, SILENT), 30).unwrap();
    tick(&mut w, 40);
    let n = w.published().to_vec();
    tick(&mut w, 50);
    tick(&mut w, 60);
    let held = w.probes().next().unwrap();
    w.probe(reply(held, 24, SILENT), 60).unwrap();
    w.probe(reply(held, 25, SILENT), 60).unwrap();
    assert!(valid(&w, &n[0], 60), "new probers took the lapsed places");
}

#[test]
fn an_unknown_reply_keeps_its_round_and_a_veto_outlasts_exhaustion() {
    let mut w = suspect();
    let open = w.probes().next().unwrap();
    w.probe(reply(open, 21, SILENT), 30).unwrap();
    tick(&mut w, 40);
    let round2 = w.probes().next().unwrap();
    w.probe(reply(round2, 21, Reading::Unknown), 40).unwrap();
    let before = w.snapshot();
    assert_eq!(
        w.probe(reply(open, 21, SILENT), 40),
        Err(WatchRefusal::Stale)
    );
    assert_eq!(w.snapshot(), before);

    let mut b = bounds();
    b.self_suspect = 2;
    let mut w = watch_with(&[record(1, 11, 2), record(2, 12, 2)], b);
    for t in [10, 20, 30] {
        tick(&mut w, t);
    }
    w.probe(reply(request_for(&w, 11), 24, Reading::Alive), 30)
        .unwrap();
    for t in [40, 50, 60] {
        tick(&mut w, t);
    }
    w.probe(reply(request_for(&w, 11), 21, Reading::Unknown), 60)
        .unwrap();
    let mut demands = Vec::new();
    for t in [70, 80, 90, 100, 110] {
        demands.push(tick(&mut w, t));
    }
    assert!(
        demands.iter().all(Option::is_none),
        "neither UNKNOWN nor exhaustion lifts the veto: {demands:?}"
    );
}

#[test]
fn sent_heartbeats_rise_and_older_retained_sends_still_date_reads() {
    let mut w = watch(&[record(1, 11, 2)]);
    w.sent(5, 100).unwrap();
    let before = w.snapshot();
    assert_eq!(w.sent(5, 200), Err(WatchRefusal::Stale));
    assert_eq!(w.sent(6, 99), Err(WatchRefusal::Time));
    assert_eq!(w.snapshot(), before);
    w.sent(6, 150).unwrap();
    w.heartbeat(&acking(11, 7, 1, 5, &[entry(1, Some(30))]), key, 160)
        .unwrap();
    assert_eq!(w.peer_read_at(), Some(70), "the older retained send");
    w.heartbeat(&acking(11, 7, 2, 6, &[entry(1, Some(200))]), key, 170)
        .unwrap();
    assert_eq!(w.peer_read_at(), Some(70), "an age above its send time");
    w.sent(7, 400).unwrap();
    w.heartbeat(&acking(11, 7, 3, 7, &[entry(1, Some(10))]), key, 300)
        .unwrap();
    assert_eq!(w.peer_read_at(), Some(70), "a send after the receipt");
    let other = sealed(
        &Header {
            ack: 6,
            ack_boot: [0x11; 16],
            ..header(11, 7, 4)
        },
        &[entry(1, Some(10))],
        OWN,
    );
    w.heartbeat(&other, key, 410).unwrap();
    assert_eq!(
        w.peer_read_at(),
        Some(70),
        "an acknowledgment of another observer boot"
    );
}

#[test]
fn a_dropped_prober_after_publication_withdraws_the_quorum() {
    let mut w = suspect();
    answer(&mut w, 30, SILENT);
    tick(&mut w, 40);
    let n = w.published().to_vec();
    assert!(valid(&w, &n[0], 40));
    let dropped: Vec<_> = placement()
        .into_iter()
        .filter(|(h, _)| *h != host(22))
        .collect();
    w.sync(&[record(1, 11, 2)], &dropped, 40).unwrap();
    assert!(!valid(&w, &n[0], 40));
}

#[test]
fn deadlines_from_reboot_and_tick_must_fit_the_dwell() {
    let mut long = bounds();
    long.arbiter.dwell = 1_000;
    let mut w = Watch::new(host(OWN), OBS_BOOT, long).unwrap();
    w.sync(&[record(1, 11, 2)], &placement(), 0).unwrap();
    w.heartbeat(&beat(11, 7, 1, &[]), key, 5).unwrap();
    let before = w.snapshot();
    let late = u64::MAX - 500;
    assert_eq!(
        w.heartbeat(&beat(11, 8, 1, &[]), key, late),
        Err(WatchRefusal::Time)
    );
    assert_eq!(w.tick(late, clock(late), true), Err(WatchRefusal::Time));
    assert_eq!(w.snapshot(), before);
}

#[test]
fn a_kept_nomination_revalidates_once_self_suspicion_ends() {
    let mut b = bounds();
    b.self_suspect = 2;
    let mut w = watch_with(&[record(1, 11, 2), record(2, 12, 2)], b);
    let mut kept = Vec::new();
    for (seq, t) in (1..=7).map(|n| (n, n * H)) {
        if t <= 40 {
            w.heartbeat(&beat(12, 7, seq, &[]), key, t - 5).unwrap();
        }
        let request = w.probes().find(|r| r.suspect == host(11));
        if let Some(r) = request {
            w.probe(reply(r, 21, SILENT), t - H).unwrap();
            w.probe(reply(r, 22, SILENT), t - H).unwrap();
        }
        tick(&mut w, t);
        kept.extend(w.published().iter().copied());
    }
    let n = kept[0];
    assert!(dead(&w, 12) && !valid(&w, &n, 70), "suspecting at 70");
    w.probe(reply(request_for(&w, 12), 24, Reading::Alive), 70)
        .unwrap();
    for t in [80, 90] {
        let r = request_for(&w, 11);
        w.probe(reply(r, 21, SILENT), t - H).unwrap();
        w.probe(reply(r, 22, SILENT), t - H).unwrap();
        tick(&mut w, t);
    }
    assert!(
        valid(&w, &n, 90),
        "the tick at the deadline clears self-suspicion"
    );
}

/// A full record whose votes all count refuses, as `Prober`, a DEAD reply to a request issued more than the vote
/// lifetime before `now`, although the reply's partition is uncovered and its observer class unrepresented. The
/// record keeps its counting votes, so the distinct counting partitions stay as many and the nomination published
/// in the cycle still revalidates.
#[test]
fn a_lapsed_dead_reply_of_a_new_class_takes_no_counting_votes_place() {
    let mut narrow = bounds();
    narrow.arbiter.hosts = 2;
    let mut w = watch_with(&[record(1, 11, 2)], narrow);
    for t in [10, 20, 30] {
        tick(&mut w, t);
    }
    assert!(dead(&w, 11));

    // Round one's request, issued at 30. Two probers of one observer class in two partitions fill the record.
    let first = w.probes().next().unwrap();
    w.probe(classed(first, 21, 1, SILENT), 30).unwrap();
    w.probe(classed(first, 22, 1, SILENT), 30).unwrap();
    tick(&mut w, 40);
    let published = w.published().to_vec();
    assert_eq!(published.len(), 1, "two partitions are a quorum");
    for t in [50, 60, 70] {
        tick(&mut w, t);
    }
    // The same probers renew their votes on the request issued at the last window close. A DEAD vote counts for
    // `h * rounds + jitter = 35` after its request's issuance.
    let held = w.probes().next().unwrap();
    assert!(held.issued + 35 >= 70 && first.issued + 35 < 70);
    w.probe(classed(held, 21, 1, SILENT), 70).unwrap();
    w.probe(classed(held, 22, 1, SILENT), 70).unwrap();
    assert!(
        valid(&w, &published[0], 70),
        "both places hold counting votes of two partitions"
    );

    // A third prober's DEAD reply to round one's request arrives at 70, after its vote stopped counting
    // (30 + 35 < 70). Its observer class is new and its partition uncovered, and every recorded vote counts.
    // In a counting vote's place it would lower the distinct counting partitions from two to one, so `probe`
    // refuses it.
    let before = w.snapshot();
    let late = w.probe(classed(first, 24, 2, SILENT), 70);
    assert!(
        valid(&w, &published[0], 70),
        "a DEAD reply that no longer counts took a counting vote's place and the quorum of two partitions fell to \
         one: probe returned {late:?}"
    );
    assert_eq!(late, Err(WatchRefusal::Prober));
    assert_eq!(
        w.snapshot(),
        before,
        "a refusal leaves the detector unchanged"
    );
}

/// A full record whose votes all count also refuses a lapsed DEAD reply from an uncovered partition when one
/// recorded partition is repeated. A reply that counts keeps its own observer class represented in the place it
/// takes; the lapsed reply would take the place of the only counting vote of its class, so the refusal keeps the
/// second class that a quorum of gray votes needs.
#[test]
fn a_lapsed_dead_reply_leaves_a_gray_quorum_its_second_class() {
    let mut narrow = bounds();
    narrow.arbiter.hosts = 3;
    let mut w = watch_with(&[record(1, 11, 2)], narrow);
    for t in [10, 20, 30] {
        tick(&mut w, t);
    }
    assert!(dead(&w, 11));

    // Three gray votes fill the record: partition 2 twice, in classes 2 and 1, and partition 3 in class 1.
    let votes = [(26, 2), (27, 1), (22, 1)];
    let first = w.probes().next().unwrap();
    for (prober, class) in votes {
        w.probe(classed(first, prober, class, GRAY), 30).unwrap();
    }
    tick(&mut w, 40);
    let published = w.published().to_vec();
    assert_eq!(
        published.len(),
        1,
        "two partitions and two classes are a gray quorum"
    );
    for t in [50, 60, 70] {
        tick(&mut w, t);
    }
    // The same probers renew their votes on the request issued at 70. A DEAD vote counts for 35 after its
    // request's issuance, so a vote on round one's request, issued at 30, has lapsed.
    let held = w.probes().next().unwrap();
    assert!(held.issued + 35 >= 70 && first.issued + 35 < 70);
    for (prober, class) in votes {
        w.probe(classed(held, prober, class, GRAY), 70).unwrap();
    }
    assert!(
        valid(&w, &published[0], 70),
        "every place holds a counting vote"
    );

    // Prober 24 answers round one's request at 70 in class 2, from partition 5, which no vote covers. Partition 2
    // is repeated, and prober 26's vote there is the only counting vote of class 2. In its place the lapsed reply
    // would leave class 1 alone among the counting votes.
    let before = w.snapshot();
    let late = w.probe(classed(first, 24, 2, GRAY), 70);
    assert!(
        valid(&w, &published[0], 70),
        "a DEAD reply that no longer counts took the place of the only counting vote of its class and the gray \
         quorum lost its second class: probe returned {late:?}"
    );
    assert_eq!(late, Err(WatchRefusal::Prober));
    assert_eq!(
        w.snapshot(),
        before,
        "a refusal leaves the detector unchanged"
    );
}

/// SELF-SUSPICION through the census: with the threshold at two, two of three tracked peers suspected at one tick
/// leave a self-suspicion deadline, so the census reports the dwell left at the last tick, the detector fields read
/// it as positive, and no nomination is published. With the threshold at three the same history suspects no self:
/// the dwell reads 0 and both targets publish. Reading the census changes no detector state.
#[test]
fn the_census_reports_self_suspicion_and_the_nominations_published() {
    let records = [record(1, 11, 2), record(2, 12, 2), record(3, 14, 2)];
    for (threshold, self_suspects) in [(2, true), (3, false)] {
        let mut b = bounds();
        b.self_suspect = threshold;
        let mut w = watch_with(&records, b);
        assert_eq!(
            w.census(),
            WatchCensus {
                tracked: 3,
                suspected: 0,
                suspect_left: None,
                nominations: 0,
            },
            "before the first tick"
        );
        let mut published = 0;
        let mut last = 0;
        for (seq, t) in (1..=5).map(|n| (n, n * H)) {
            w.heartbeat(&beat(14, 7, seq, &[entry(3, None)]), key, t - 5)
                .unwrap();
            answer(&mut w, t - H, SILENT);
            tick(&mut w, t);
            published += w.published().len() as u64;
            last = t;
        }
        let before = w.snapshot();
        let census = w.census();
        assert_eq!(w.snapshot(), before, "reading the census changes nothing");
        let left = if self_suspects { 20 } else { 0 };
        assert_eq!(
            census,
            WatchCensus {
                tracked: 3,
                suspected: 2,
                suspect_left: Some(left),
                nominations: published,
            },
            "threshold {threshold}"
        );
        assert_eq!(published, if self_suspects { 0 } else { 2 });
        tick(&mut w, last + H);
        assert!(w.published().is_empty(), "a later tick publishes nothing");
        if self_suspects {
            // Every peer beats again, so the suspicions clear and the dwell runs down to its deadline.
            let mut lefts = Vec::new();
            for (seq, t) in (6..=12).map(|n| (n, (n + 1) * H)) {
                for peer in [11, 12, 14] {
                    w.heartbeat(&beat(peer, 7, seq, &[]), key, t - 5).unwrap();
                }
                tick(&mut w, t);
                lefts.push(w.census().suspect_left.unwrap());
            }
            assert!(lefts.windows(2).all(|pair| pair[1] <= pair[0]), "{lefts:?}");
            assert!(
                lefts.iter().any(|&left| left > 0 && left < 20),
                "the dwell runs down: {lefts:?}"
            );
            assert_eq!(lefts.last(), Some(&0), "the dwell ended: {lefts:?}");
        }
        assert_eq!(
            w.census().nominations,
            published,
            "the count keeps the nominations of earlier ticks"
        );
        let detector = crate::failover::report::Detector::of(&census);
        assert_eq!(
            (
                detector.peers,
                detector.self_suspect_us,
                detector.nominations
            ),
            (
                crate::failover::report::Members::Known { used: 2, limit: 3 },
                Some(left),
                Some(published)
            )
        );
    }
}

pub(crate) const DECLARED: Reading = Reading::Dead(Failure::Declared);

/// A heartbeat from `sender` reporting itself unhealthy, with flat counters and no outstanding work.
fn held(sender: u64, sequence: u64) -> Vec<u8> {
    let header = Header {
        healthy: false,
        io: 0,
        completions: 0,
        pending: 0,
        ..header(sender, 7, sequence)
    };
    sealed(&header, &[], OWN)
}

/// A heartbeat from `sender` reporting itself healthy with outstanding work and flat counters, an observed stall.
fn stalled(sender: u64, sequence: u64) -> Vec<u8> {
    let header = Header {
        io: 0,
        completions: 0,
        ..header(sender, 7, sequence)
    };
    sealed(&header, &[], OWN)
}

/// Answers every open probe from probers 21 and 22, both of observer class 1, with `reading` of its suspect.
fn answer_one_class(w: &mut Watch, now: u64, reading: &dyn Fn(u64) -> Reading) {
    let requests: Vec<_> = w.probes().collect();
    for r in requests {
        for prober in [21, 22] {
            w.probe(classed(r, prober, 1, reading(r.suspect.get())), now)
                .unwrap();
        }
    }
}

/// The shards a run of `windows` windows publishes and its last repair demand: before each tick at `n * H` the
/// observer admits `beats(n)`, sent at `n * H - 5`, and the probers answer the last tick's probes with one class.
fn run_one_class(
    w: &mut Watch,
    windows: u64,
    beats: &dyn Fn(u64) -> Vec<Vec<u8>>,
    reading: &dyn Fn(u64) -> Reading,
) -> (Vec<u32>, Option<RepairDemand>) {
    let (mut shards, mut repair) = (Vec::new(), None);
    for n in 1..=windows {
        let t = n * H;
        for bytes in beats(n) {
            w.heartbeat(&bytes, key, t - 5).unwrap();
        }
        answer_one_class(w, t - H, reading);
        repair = tick(w, t).or(repair);
        shards.extend(w.published().iter().map(|n| n.shard.get()));
    }
    shards.sort_unstable();
    (shards, repair)
}

/// The run of [`two_held_hosts_and_a_silent_one_at_a_threshold_of_three_nominate_the_silent_one`]: owners 11 and 12
/// send `beats` and the probers read them `kind`; owner 14 is silent. Returns the published shards, the last repair
/// demand and the census's suspect count.
fn two_held_and_one_silent(
    beats: fn(u64, u64) -> Vec<u8>,
    kind: Reading,
) -> (Vec<u32>, Option<RepairDemand>, usize) {
    let records = [record(1, 11, 2), record(2, 12, 2), record(3, 14, 2)];
    let mut w = watch(&records);
    let reading = move |suspect: u64| if suspect == 14 { SILENT } else { kind };
    let both = move |n: u64| vec![beats(11, n), beats(12, n)];
    let (shards, repair) = run_one_class(&mut w, 5, &both, &reading);
    (shards, repair, w.census().suspected)
}

/// Two hosts that declare themselves held and one silent host, at the self-suspicion threshold of 3: the fresh
/// declarations count no suspect toward the threshold, so all three owners are nominated on DEAD votes of one
/// observer class, the silent one included. Observed stalls in their place, healthy heartbeats with flat counters,
/// count no suspect either, because each stalled host was heard in every window: the observer nominates the silent
/// owner, and the two stalled ones stay unnominated, because gray votes of one observer class are no quorum.
#[test]
fn two_held_hosts_and_a_silent_one_at_a_threshold_of_three_nominate_the_silent_one() {
    let (shards, repair, suspected) = two_held_and_one_silent(held, DECLARED);
    assert_eq!(repair, None, "fresh declarations are no self-suspicion");
    assert_eq!(shards, [1, 2, 3], "the silent owner and both held owners");
    assert_eq!(suspected, 1, "only the silent host counts");

    let (shards, repair, suspected) = two_held_and_one_silent(stalled, GRAY);
    assert_eq!(repair, None, "stalls that are heard are no self-suspicion");
    assert_eq!(shards, [3], "the silent owner alone");
    assert_eq!(suspected, 1, "only the silent host counts");
}

/// Three hosts whose healthy heartbeats arrive in every window with flat counters are stalled and heard, so they say
/// nothing of the observer's own link: none of them counts as a suspect at the closes at 40 and 50, the observer
/// raises no repair demand, and it nominates none of them on the gray votes of one observer class.
#[test]
fn three_stalled_hosts_that_are_heard_raise_no_repair_demand() {
    let records = [record(1, 11, 2), record(2, 12, 2), record(3, 14, 2)];
    let three = |n: u64| vec![stalled(11, n), stalled(12, n), stalled(14, n)];
    for windows in [4, 5] {
        let mut w = watch(&records);
        let (shards, repair) = run_one_class(&mut w, windows, &three, &|_| GRAY);
        assert!(shards.is_empty(), "gray needs a second class: {shards:?}");
        assert_eq!(repair, None, "each host was heard in every window");
        assert_eq!(w.census().suspected, 0, "the close at {}", windows * H);
    }
}

/// Two stalled hosts that are heard do not keep the observer from nominating a third that fell silent.
#[test]
fn two_stalled_hosts_that_are_heard_leave_the_silent_one_to_its_nomination() {
    let (shards, repair, _) = two_held_and_one_silent(stalled, GRAY);
    assert_eq!((shards, repair), (vec![3], None));
}

/// The ticks at the closes of `windows`: ahead of each, owners 11, 12 and 14 send `beats(owner, window)`, or nothing
/// where it returns `None`, and two probers of one class answer the last tick's probe of owner 14 alone, silent.
fn three_owners(
    w: &mut Watch,
    windows: std::ops::RangeInclusive<u64>,
    beats: &dyn Fn(u64, u64) -> Option<Vec<u8>>,
) -> Vec<Ticked> {
    let ticks = windows.map(|n| {
        let t = n * H;
        for bytes in [11, 12, 14].into_iter().filter_map(|owner| beats(owner, n)) {
            w.heartbeat(&bytes, key, t - 5).unwrap();
        }
        let asked: Vec<_> = w.probes().filter(|r| r.suspect == host(14)).collect();
        for (r, prober) in asked.iter().flat_map(|r| [(*r, 21), (*r, 22)]) {
            w.probe(classed(r, prober, 1, SILENT), t - H).unwrap();
        }
        ticked(w, t)
    });
    ticks.collect()
}

/// An observer whose self-suspicion began at 70 on three silent hosts: owners 11 and 12 send `before` in the four
/// windows to 40 and owner 14 healthy heartbeats with progress, and nobody sends in the three windows behind them.
fn suspecting_at_70(before: fn(u64, u64) -> Vec<u8>) -> Watch {
    let mut w = watch(&[record(1, 11, 2), record(2, 12, 2), record(3, 14, 2)]);
    let ticks = three_owners(&mut w, 1..=7, &|owner, n| match (owner, n) {
        (_, 5..) => None,
        (14, _) => healthy(owner, n),
        _ => Some(before(owner, n)),
    });
    assert!(ticks[..6].iter().all(|(_, repair, ..)| repair.is_none()));
    assert_eq!(ticks[6], at_three(70));
    w
}

/// A tick that counts two of three hosts and renews the demand.
fn renewed(t: u64) -> Ticked {
    (t, demand(2, t + 20), (3, 2, Some(20)), vec![])
}

/// A tick that counts `suspects` of three hosts, leaves the demand that ends at 90 as it was, and publishes owner 14's
/// shard at that deadline.
fn ending_at_90(suspects: usize, t: u64) -> Ticked {
    let left = 90_u64.saturating_sub(t);
    let repair = (left > 0).then_some(RepairDemand {
        suspects,
        until: 90,
    });
    let shards = if t == 90 { vec![3] } else { vec![] };
    (t, repair, (3, suspects, Some(left)), shards)
}

/// Owner 11 is heard with flat counters in the windows that close at 80 and 100, owner 12 in those that close at 90
/// and 110.
fn heard_in_turn(owner: u64, n: u64) -> Option<Vec<u8>> {
    (owner == 11 + n % 2).then(|| stalled(owner, n))
}

/// Two hosts that left a declared hold and are then heard with flat counters, one at a time, leave two silent suspects
/// at each close. The demand that began on three renews at each, and the silent owner is not nominated on partial
/// hearing.
#[test]
fn two_silent_hosts_renew_a_standing_demand_while_one_host_behind_a_hold_is_heard_at_a_time() {
    let mut w = suspecting_at_70(held);
    let ticks = three_owners(&mut w, 8..=11, &heard_in_turn);
    assert_eq!(ticks, [80, 90, 100, 110].map(renewed));
}

/// The same with two hosts that never declared a hold and stalled ahead of their silence.
#[test]
fn two_silent_hosts_renew_a_standing_demand_while_one_stalled_host_is_heard_at_a_time() {
    let mut w = suspecting_at_70(stalled);
    let ticks = three_owners(&mut w, 8..=11, &heard_in_turn);
    assert_eq!(ticks, [80, 90, 100, 110].map(renewed));
}

/// One host that returns alone is enough: no second one has to be heard.
#[test]
fn two_silent_hosts_renew_a_standing_demand_while_the_same_host_is_heard_in_every_window() {
    for before in [held, stalled] {
        let mut w = suspecting_at_70(before);
        let ticks = three_owners(&mut w, 8..=11, &|owner, n| {
            (owner == 11).then(|| stalled(owner, n))
        });
        assert_eq!(ticks, [80, 90, 100, 110].map(renewed));
    }
}

/// One silent suspect renews no demand, whether both other hosts are heard with flat counters or one of them still
/// counts on the unhealthy heartbeats that arrive from it: the demand ends at its deadline, and the silent owner is
/// nominated there.
#[test]
fn one_silent_host_lets_a_standing_demand_end_at_its_deadline() {
    let mut w = suspecting_at_70(held);
    let ticks = three_owners(&mut w, 8..=11, &|owner, n| {
        (owner != 14).then(|| stalled(owner, n))
    });
    assert_eq!(ticks, [80, 90, 100, 110].map(|t| ending_at_90(1, t)));

    let mut w = suspecting_at_70(stalled);
    let ticks = three_owners(&mut w, 8..=9, &|owner, n| match owner {
        11 => Some(stalled(owner, n)),
        12 => Some(held(owner, n)),
        _ => None,
    });
    assert_eq!(ticks, [80, 90].map(|t| ending_at_90(2, t)));
}

/// A host that leaves its hold with progress leaves the count by its recovery, which renews no demand: two silent
/// suspects let it end at its deadline, and the silent owner is nominated there.
#[test]
fn hosts_that_recover_one_at_a_time_let_a_standing_demand_end_at_its_deadline() {
    let mut w = suspecting_at_70(held);
    let ticks = three_owners(&mut w, 8..=11, &|owner, n| {
        (owner == 11 + n % 2).then(|| beat(owner, 7, n, &[]))
    });
    assert_eq!(ticks, [80, 90, 100, 110].map(|t| ending_at_90(2, t)));
}

/// Two silent suspects beside one host that is heard with flat counters begin no demand, and the silent owner is
/// nominated.
#[test]
fn two_silent_hosts_and_one_heard_stalled_host_begin_no_demand() {
    let mut w = watch(&[record(1, 11, 2), record(2, 12, 2), record(3, 14, 2)]);
    let ticks = three_owners(&mut w, 1..=6, &|owner, n| {
        (owner == 11).then(|| stalled(owner, n))
    });
    let count = |t: u64| if t < 30 { 0 } else { 2 };
    let shards = |t: u64| if t == 40 { vec![3] } else { vec![] };
    let quiet = |t: u64| (t, None, (3, count(t), Some(0)), shards(t));
    assert_eq!(ticks, [10, 20, 30, 40, 50, 60].map(quiet));
}

/// The demand renews at a tick at its deadline and at no later one. Both other hosts are heard with flat counters up to
/// the window `both`, and owner 11 alone behind it.
#[test]
fn two_silent_hosts_renew_a_demand_at_its_deadline_and_not_behind_it() {
    let run = |both: u64| {
        let mut w = suspecting_at_70(held);
        three_owners(&mut w, 8..=10, &|owner, n| {
            (owner == 11 || (owner == 12 && n <= both)).then(|| stalled(owner, n))
        })
    };
    assert_eq!(run(8), [ending_at_90(1, 80), renewed(90), renewed(100)]);
    let ended = [
        ending_at_90(1, 80),
        ending_at_90(1, 90),
        ending_at_90(2, 100),
    ];
    assert_eq!(run(9), ended);

    // The first tick behind the one at 80 comes at 91, one later than the deadline.
    let mut w = suspecting_at_70(held);
    let both = |owner, n| (owner != 14).then(|| stalled(owner, n));
    assert_eq!(three_owners(&mut w, 8..=8, &both), [ending_at_90(1, 80)]);
    w.heartbeat(&stalled(11, 9), key, 85).unwrap();
    assert_eq!(
        ticked(&mut w, 91),
        (91, None, (3, 2, Some(0)), vec![3]),
        "a first tick behind the deadline"
    );
}

/// At a threshold of four, three counted suspects renew the demand where two of them sent nothing and the third reports
/// itself unhealthy, and where two heard, stalled hosts are out of the count and not one alone.
#[test]
fn two_silent_hosts_of_three_counted_renew_a_demand_beside_two_heard_stalled_hosts() {
    let hosts = [11, 12, 24, 14, 23];
    let records: Vec<_> = (1..).zip(hosts).map(|(s, h)| record(s, h, 2)).collect();
    let four = WatchBounds {
        self_suspect: 4,
        ..bounds()
    };
    let mut w = watch_with(&records, four);
    let mut repairs = Vec::new();
    for n in 1..=7 {
        for owner in [11, 12, 24] {
            let bytes = match (owner, n) {
                (_, 5) => continue,
                (24, 6..) => held(owner, n),
                _ => stalled(owner, n),
            };
            w.heartbeat(&bytes, key, n * H - 5).unwrap();
        }
        repairs.push(tick(&mut w, n * H));
    }
    assert_eq!(repairs[..4], [None; 4]);
    assert_eq!(repairs[4..], [demand(5, 70), demand(3, 80), demand(3, 90)]);
}

/// A demand that a tick at its deadline let end is over, also for a further tick at the same time. Owner 11 counts on
/// its unhealthy heartbeats to 60, reads declared from 70 on, and is heard healthy with flat counters behind the tick
/// at 80.
#[test]
fn a_further_tick_at_the_deadline_renews_no_demand_that_ended_there() {
    let mut w = watch(&[record(1, 11, 2), record(2, 12, 2), record(3, 14, 2)]);
    let mut repairs = Vec::new();
    for n in 1..=8 {
        let bytes = if n <= 4 { stalled(11, n) } else { held(11, n) };
        w.heartbeat(&bytes, key, n * H - 5).unwrap();
        repairs.push(tick(&mut w, n * H));
    }
    assert_eq!(
        repairs[4..],
        [demand(3, 70), demand(3, 80), demand(2, 80), None]
    );
    w.heartbeat(&stalled(11, 9), key, 80).unwrap();
    assert_eq!(tick(&mut w, 80), None);
}

/// Hosts that fell silent together and return together count, as every return of a whole group does, where a spent
/// probe cycle reads them UNKNOWN at the close that counted their silence. Owners 11, 12 and 23 progress once, report
/// themselves unhealthy once and send nothing to 80. Owner 14 joins at 5, so a tick at 85 comes ahead of their next
/// close.
#[test]
fn hosts_that_return_together_behind_a_spent_probe_cycle_count() {
    let three = [11, 12, 23];
    let records = [
        record(1, 11, 2),
        record(2, 12, 2),
        record(4, 23, 2),
        record(3, 14, 2),
    ];
    let mut w = watch(&records[..3]);
    w.sync(&records, &placement(), 5).unwrap();
    let mut repair = None;
    for t in (10..=80).step_by(5) {
        for owner in three {
            match t {
                10 => w.heartbeat(&beat(owner, 7, 1, &[]), key, t - 3).unwrap(),
                20 => w.heartbeat(&held(owner, 2), key, t - 3).unwrap(),
                _ => {}
            }
        }
        if t % H == 5 {
            w.heartbeat(&beat(14, 7, t / H, &[]), key, t - 3).unwrap();
        }
        repair = tick(&mut w, t);
    }
    assert_eq!(repair, demand(3, 100));
    assert_eq!(w.liveness(host(11)), Some(Liveness::Unknown));
    for owner in three {
        w.heartbeat(&beat(owner, 7, 3, &[]), key, 81).unwrap();
    }
    assert_eq!(w.census().suspected, 3);
    assert_eq!(tick(&mut w, 85), demand(3, 105));
}

/// A suspect's last close stands as an empty one until its next: an unhealthy heartbeat that arrives in the open window
/// leaves its sender among the two at a tick between the closes.
#[test]
fn an_unhealthy_heartbeat_in_the_open_window_leaves_the_empty_close_behind_it_standing() {
    let mut w = suspecting_at_70(stalled);
    assert_eq!(three_owners(&mut w, 8..=8, &heard_in_turn), [renewed(80)]);
    w.heartbeat(&held(12, 9), key, 85).unwrap();
    assert_eq!(ticked(&mut w, 86), renewed(86));
}

/// An unobserved close says nothing of what its window admitted, so its peer is none of the two silent suspects. Owner 11
/// joins at 5 and closes its windows five later than 12 and 14, which are silent from the start. It stalls to 45, sends
/// nothing in two windows, and is heard with flat counters from 72 on. The tick at 100 closes its window in time and
/// those of 12 and 14 too late, and the demand keeps the deadline that the tick at 85 set.
#[test]
fn two_suspects_behind_an_unobserved_close_renew_no_demand() {
    let records = [record(2, 12, 2), record(3, 14, 2), record(1, 11, 2)];
    let mut w = watch(&records[..2]);
    w.sync(&records, &placement(), 5).unwrap();
    let mut repair = None;
    for t in (10..=85).step_by(5) {
        if t % H == 5 && !(55..=65).contains(&t) {
            w.heartbeat(&stalled(11, t / H), key, t - 3).unwrap();
        }
        repair = tick(&mut w, t);
    }
    assert_eq!(repair, demand(2, 105));
    w.heartbeat(&stalled(11, 9), key, 92).unwrap();
    assert_eq!(tick(&mut w, 100), demand(2, 105));
}

/// The control that counts fresh declarations toward self-suspicion, and the one that reads them as observed
/// stalls, each fail the two-held case: the observer suspects itself and the silent owner is not nominated. The
/// second control counts both held hosts because a gray reading leaves the count behind a healthy heartbeat alone,
/// and the heartbeat of a held host reports it unhealthy.
#[test]
fn the_controls_that_count_or_gray_declarations_fail_the_two_held_case() {
    for defect in ["declared-counts", "declared-as-gray"] {
        let (shards, repair, _) = planted(defect, || two_held_and_one_silent(held, DECLARED));
        assert_eq!(
            repair.map(|r| r.suspects),
            Some(3),
            "{defect}: both held hosts count beside the silent one"
        );
        assert!(
            !shards.contains(&3),
            "{defect}: the control does not nominate the silent owner: {shards:?}"
        );
    }
}

/// The run of the brake case: owners 11, 12 and 23 send `beats`, which the probers read declared, and owner 14 is
/// silent. After the fifth window prober 24 adds a declared vote of a second class for owner 11. Returns the shards
/// published in the five windows, those of the sixth, the last repair demand and the census's suspect count.
fn three_declared_and_one_silent(
    beats: fn(u64) -> Vec<Vec<u8>>,
) -> (Vec<u32>, Vec<u32>, Option<RepairDemand>, usize) {
    let records = [
        record(1, 11, 2),
        record(2, 12, 2),
        record(3, 23, 2),
        record(4, 14, 2),
    ];
    let reading = |suspect: u64| if suspect == 14 { SILENT } else { DECLARED };
    let mut w = watch(&records);
    let (shards, repair) = run_one_class(&mut w, 5, &beats, &reading);
    let suspected = w.census().suspected;
    let open = request_for(&w, 11);
    w.probe(classed(open, 24, 2, DECLARED), 50).unwrap();
    for bytes in beats(6) {
        w.heartbeat(&bytes, key, 55).unwrap();
    }
    tick(&mut w, 60);
    let later = w.published().iter().map(|n| n.shard.get()).collect();
    (shards, later, repair, suspected)
}

/// Three fresh declarations at a threshold of 3 nominate none of their owners on one observer class, while the
/// silent owner beside them is nominated; a declared owner under the brake still nominates once a vote of a second
/// class corroborates, because the brake reads its evidence gray. Two declarations nominate both owners.
#[test]
fn three_fresh_declarations_brake_nominations_on_declared_evidence_and_a_silent_host_still_nominates()
 {
    let three = |n: u64| vec![held(11, n), held(12, n), held(23, n)];
    let (shards, later, repair, suspected) = three_declared_and_one_silent(three);
    assert_eq!(repair, None);
    assert_eq!(shards, [4], "only the silent owner");
    assert_eq!(suspected, 1);
    assert_eq!(later, [1], "a second class corroborates the braked owner");

    let two = |n: u64| vec![held(11, n), held(12, n), beat(23, 7, n, &[])];
    let (shards, _, repair, _) = three_declared_and_one_silent(two);
    assert_eq!(repair, None);
    assert_eq!(shards, [1, 2, 4], "two declarations nominate");
}

/// The control without the brake fails the brake case: three declarations of one class nominate every owner.
#[test]
fn the_control_without_the_brake_nominates_every_declared_owner() {
    let three = |n: u64| vec![held(11, n), held(12, n), held(23, n)];
    let (shards, ..) = planted("unbraked", || three_declared_and_one_silent(three));
    assert_eq!(
        shards,
        [1, 2, 3, 4],
        "the control nominates on correlated declarations"
    );
}

/// A run in which owner 11 declares itself held for four windows and is nominated on declared votes of one class,
/// then sends a healthy heartbeat at 42. Returns whether the nomination revalidates at 41 and at 43, and the
/// detector's reading of 11 at 43.
fn a_declaration_then_a_healthy_heartbeat() -> (bool, bool, Option<Liveness>) {
    let mut w = watch(&[record(1, 11, 2)]);
    let (shards, _) = run_one_class(&mut w, 4, &|n| vec![held(11, n)], &|_| DECLARED);
    assert_eq!(shards, [1]);
    let nominated = w.published()[0];
    w.heartbeat(&held(11, 5), key, 41).unwrap();
    let before = valid(&w, &nominated, 41);
    w.heartbeat(&beat(11, 7, 6, &[]), key, 42).unwrap();
    (before, valid(&w, &nominated, 43), w.liveness(host(11)))
}

/// A declared reading counts only until a heartbeat reporting the host healthy arrives: after one, the detector's
/// reading, which a prober answers with, is gray, revalidation of a nomination made on declared evidence refuses,
/// and the next window's declared votes of one class nominate nothing. A window with no heartbeat reads the
/// declared suspicion gray as well.
#[test]
fn a_declaration_that_aged_out_gives_no_declared_reading_and_no_nomination() {
    let (before, after, reading) = a_declaration_then_a_healthy_heartbeat();
    assert!(before, "still declaring");
    assert!(!after, "a healthy heartbeat ends the declaration");
    assert!(matches!(
        reading,
        Some(Liveness::Dead(Suspicion {
            failure: Failure::Gray,
            ..
        }))
    ));

    let declare = |n: u64| vec![held(11, n)];
    let mut w = watch(&[record(1, 11, 2)]);
    let (shards, _) = run_one_class(&mut w, 3, &declare, &|_| DECLARED);
    assert!(shards.is_empty());
    w.heartbeat(&beat(11, 7, 4, &[]), key, 35).unwrap();
    answer_one_class(&mut w, 30, &|_| DECLARED);
    tick(&mut w, 40);
    assert!(
        w.published().is_empty(),
        "declared votes of one class after a healthy heartbeat"
    );

    let mut w = watch(&[record(1, 11, 2)]);
    run_one_class(&mut w, 3, &declare, &|_| DECLARED);
    answer_one_class(&mut w, 30, &|_| DECLARED);
    tick(&mut w, 40);
    assert!(matches!(
        w.liveness(host(11)),
        Some(Liveness::Dead(Suspicion {
            failure: Failure::Gray,
            ..
        }))
    ));
    assert!(w.published().is_empty(), "a window with no heartbeat");
}

/// The control that keeps a declaration fresh across a healthy heartbeat fails the freshness case: the nomination
/// still revalidates and the reading stays declared.
#[test]
fn the_control_that_keeps_a_declaration_fresh_revalidates_after_a_healthy_heartbeat() {
    let (_, after, reading) = planted("stale-declared", a_declaration_then_a_healthy_heartbeat);
    assert!(after, "the control revalidates after the healthy heartbeat");
    assert!(matches!(
        reading,
        Some(Liveness::Dead(Suspicion {
            failure: Failure::Declared,
            ..
        }))
    ));
}

/// A declared vote counts for the vote lifetime after its request was issued, `h * rounds + jitter` = 35: a
/// nomination on declared votes issued at 30 revalidates at 65 and refuses at 66 once they lapse, though the host
/// still declares.
#[test]
fn a_declared_vote_past_its_lifetime_gives_no_vote() {
    let reading = |_: u64| DECLARED;
    let mut w = watch(&[record(1, 11, 2)]);
    let (shards, _) = run_one_class(&mut w, 4, &|n| vec![held(11, n)], &reading);
    assert_eq!(shards, [1]);
    let kept = w.published()[0];
    for (n, t) in [(5, 50), (6, 60)] {
        w.heartbeat(&held(11, n), key, t - 5).unwrap();
        tick(&mut w, t);
    }
    w.heartbeat(&held(11, 7), key, 65).unwrap();
    assert!(valid(&w, &kept, 65), "the votes count through 65");
    assert!(!valid(&w, &kept, 66), "the votes lapsed");
}

/// A declared nomination revalidates only behind an unhealthy heartbeat of its owner that arrives at or after both
/// the publishing tick and the owner's last window close.
#[test]
fn a_declared_nomination_revalidates_behind_a_heartbeat_of_its_owner() {
    let published = || {
        let mut w = watch(&[record(1, 11, 2)]);
        let both = [record(1, 11, 2), record(2, 12, 2)];
        w.sync(&both, &placement(), 3).unwrap();
        for n in 1..=3 {
            w.heartbeat(&held(11, n), key, n * H - 5).unwrap();
            w.heartbeat(&beat(12, 7, n, &[]), key, n * H - 2).unwrap();
            tick(&mut w, n * H);
            assert!(w.published().is_empty(), "the close at {}", n * H);
            if n < 3 {
                tick(&mut w, n * H + 3);
            }
        }
        answer_one_class(&mut w, 30, &|_| DECLARED);
        w.heartbeat(&held(11, 4), key, 31).unwrap();
        tick(&mut w, 33);
        let shards: Vec<_> = w.published().iter().map(|n| n.shard.get()).collect();
        assert_eq!(shards, [1], "the tick at 33 publishes on the close at 30");
        let nominated = w.published()[0];
        (w, nominated)
    };
    let (mut w, nominated) = published();
    assert!(
        !valid(&w, &nominated, 33),
        "the heartbeat at 31 arrived ahead of the tick at 33"
    );
    assert!(!valid(&w, &nominated, 35), "no heartbeat since the tick");
    w.heartbeat(&held(12, 4), key, 34).unwrap();
    assert!(
        !valid(&w, &nominated, 35),
        "the second owner's unhealthy heartbeat at 34"
    );
    w.heartbeat(&held(11, 5), key, 36).unwrap();
    assert!(valid(&w, &nominated, 36), "an unhealthy heartbeat at 36");
    w.heartbeat(&beat(12, 7, 5, &[]), key, 38).unwrap();
    tick(&mut w, 40);
    w.heartbeat(&held(12, 6), key, 40).unwrap();
    assert!(
        !valid(&w, &nominated, 40),
        "the heartbeat at 36 arrived ahead of the close at 40"
    );
    w.heartbeat(&held(11, 6), key, 40).unwrap();
    assert!(valid(&w, &nominated, 40), "a heartbeat at the close's time");

    let (mut w, nominated) = published();
    w.heartbeat(&held(11, 5), key, 33).unwrap();
    assert!(valid(&w, &nominated, 33), "a heartbeat at the tick's time");

    let (mut w, nominated) = published();
    w.heartbeat(&beat(11, 7, 5, &[]), key, 36).unwrap();
    assert!(!valid(&w, &nominated, 36), "a healthy heartbeat at 36");
}

#[test]
fn a_declared_nomination_whose_owner_falls_silent_revalidates_on_the_silent_reading() {
    let mut w = watch(&[record(1, 11, 2)]);
    let (shards, _) = run_one_class(&mut w, 4, &|n| vec![held(11, n)], &|_| DECLARED);
    assert_eq!(shards, [1]);
    let nominated = w.published()[0];
    assert!(!valid(&w, &nominated, 40), "the heartbeat at 35");
    for (t, failure) in [
        (50, Failure::Gray),
        (60, Failure::Gray),
        (70, Failure::Silent),
    ] {
        answer_one_class(&mut w, t - H, &|_| SILENT);
        tick(&mut w, t);
        assert!(w.published().is_empty(), "{t}: one publication a cycle");
        assert!(
            matches!(w.liveness(host(11)), Some(Liveness::Dead(s)) if s.failure == failure),
            "{t}: {:?}",
            w.liveness(host(11))
        );
        assert_eq!(valid(&w, &nominated, t), failure == Failure::Silent, "{t}");
    }
}

#[test]
fn a_declared_nomination_revalidates_two_windows_behind_its_owner_s_first_nomination() {
    let mut w = watch(&[record(1, 11, 2)]);
    let mut nominated = None;
    for close in (10..=70).step_by(10) {
        if close % 20 == 10 {
            w.heartbeat(&held(11, close), key, close - 5).unwrap();
        }
        answer_one_class(&mut w, close - H, &|_| DECLARED);
        tick(&mut w, close);
        nominated = nominated.or(w.published().first().copied());
        assert_eq!(nominated.is_some(), close >= 50, "{close}");
        if let Some(nominated) = nominated {
            assert_eq!(valid(&w, &nominated, close), close == 70, "{close}");
        }
    }

    let mut one_round = bounds();
    one_round.arbiter.rounds = 1;
    one_round.detect.jitter = 2;
    let mut w = watch_with(&[record(1, 11, 2)], one_round);
    let mut nominated = None;
    for close in (10..=60).step_by(10) {
        w.heartbeat(&held(11, close), key, close - 5).unwrap();
        if let Some(nominated) = nominated {
            assert!(
                !valid(&w, &nominated, close - 5),
                "the votes ended at {}",
                close - 8
            );
        }
        answer_one_class(&mut w, close, &|_| DECLARED);
        tick(&mut w, close);
        nominated = nominated.or(w.published().first().copied());
        assert_eq!(nominated.is_some(), close >= 40, "{close}");
        if let Some(nominated) = nominated {
            assert_eq!(valid(&w, &nominated, close), close == 60, "{close}");
        }
    }
}

#[test]
fn an_alive_vote_ends_a_declared_nomination_s_wait_as_a_healthy_heartbeat_does() {
    for heard in [false, true] {
        let mut w = watch(&[record(1, 11, 2)]);
        let (shards, _) = run_one_class(&mut w, 4, &|n| vec![held(11, n)], &|_| DECLARED);
        assert_eq!(shards, [1]);
        let first = w.published()[0];
        assert!(!valid(&w, &first, 40), "the heartbeat at 35");
        tick(&mut w, 50);
        if heard {
            w.heartbeat(&beat(11, 7, 5, &[]), key, 51).unwrap();
        } else {
            let open = request_for(&w, 11);
            let other_cycle = ProbeRequest {
                cycle: open.cycle + 1,
                ..open
            };
            let refused = w.probe(reply(other_cycle, 24, Reading::Alive), 51);
            assert_eq!(refused, Err(WatchRefusal::Stale));
            w.probe(reply(open, 24, Reading::Alive), 51).unwrap();
        }
        assert!(!valid(&w, &first, 51), "heard {heard}: refused at 51");
        let mut nominated = heard.then_some(first);
        for (close, sequence) in [(60, 6), (70, 7), (80, 8), (90, 9), (100, 10), (110, 11)] {
            if heard || close >= 90 {
                w.heartbeat(&held(11, sequence), key, close - 5).unwrap();
                answer_one_class(&mut w, close - 5, &|_| DECLARED);
            }
            tick(&mut w, close);
            let declared = matches!(
                w.liveness(host(11)),
                Some(Liveness::Dead(s)) if s.failure == Failure::Declared
            );
            assert_eq!(declared, close >= 90, "heard {heard}: the close at {close}");
            nominated = nominated.or(w.published().first().copied());
            if let Some(nominated) = nominated {
                assert_eq!(
                    valid(&w, &nominated, close),
                    close == 110,
                    "heard {heard}: two windows behind the declared tick at 90, at {close}"
                );
            }
        }
        assert!(nominated.is_some(), "heard {heard}");
    }
}

/// The `unconfirmed` control accepts the heartbeat at 35 when revalidating the declared nomination at its
/// publishing tick at 40.
#[test]
fn the_control_that_asks_no_heartbeat_behind_a_nomination_revalidates_at_its_tick() {
    let mut w = watch(&[record(1, 11, 2)]);
    let (shards, _) = run_one_class(&mut w, 4, &|n| vec![held(11, n)], &|_| DECLARED);
    assert_eq!(shards, [1]);
    let nominated = w.published()[0];
    assert!(!valid(&w, &nominated, 40), "the heartbeat at 35");
    let planted = planted("unconfirmed", || valid(&w, &nominated, 40));
    assert!(planted, "the control revalidates at the tick");
}

thread_local! {
    static PLANTS: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The defects a control plants in the detector and arbiter cores, by name: `declared-as-gray` reads `D` declared
/// windows as an observed stall, `declared-counts` counts fresh declarations toward self-suspicion, `unbraked`
/// removes the brake on correlated declarations, `stale-declared` keeps a declared reading fresh across a healthy
/// heartbeat, `gray-unread-after-quorum` reads no vote past the quorum's `k`-th counted one for gray evidence, and
/// `stale-gray-counts` reads gray evidence from votes that do not count.
const DEFECTS: [&str; 11] = [
    "declared-as-gray",
    "declared-counts",
    "unbraked",
    "stale-declared",
    "gray-unread-after-quorum",
    "stale-gray-counts",
    "recovering-counts",
    "unconfirmed",
    "returning-reads-dead",
    "read-by-last-sent",
    "held-silent",
];

/// Whether the running control planted `defect`.
pub(crate) fn plant(defect: &str) -> bool {
    PLANTS.with(|plants| plants.borrow().contains(&defect))
}

/// Runs `body` with `defect` planted on this thread.
pub(crate) fn planted<R>(defect: &'static str, body: impl FnOnce() -> R) -> R {
    assert!(DEFECTS.contains(&defect), "no defect {defect}");
    PLANTS.with(|plants| plants.borrow_mut().push(defect));
    let result = body();
    PLANTS.with(|plants| plants.borrow_mut().retain(|d| *d != defect));
    result
}

/// Three fresh declarations at a threshold of 3 stay out of the self-suspicion count, so the observer raises no
/// repair demand; one window with no heartbeat ages every declaration to gray, and the same three suspects then
/// put the observer in self-suspicion at that close.
#[test]
fn declarations_that_age_out_count_toward_self_suspicion_again() {
    let records = [record(1, 11, 2), record(2, 12, 2), record(3, 23, 2)];
    let mut w = watch(&records);
    let three = |n: u64| vec![held(11, n), held(12, n), held(23, n)];
    let (_, repair) = run_one_class(&mut w, 3, &three, &|_| SILENT);
    assert_eq!(repair, None, "fresh declarations");
    assert_eq!(w.census().suspected, 0);
    assert_eq!(
        tick(&mut w, 40),
        Some(RepairDemand {
            suspects: 3,
            until: 60
        }),
        "aged declarations count"
    );
}

/// A pause over three fresh declarations at a threshold of 3: the late close reads each declaration gray, and the
/// unhealthy heartbeats the gap admitted keep the three out of the self-suspicion count, so the observer raises no
/// repair demand.
#[test]
fn a_pause_over_fresh_declarations_reads_them_gray_and_raises_no_repair_demand() {
    let records = [record(1, 11, 2), record(2, 12, 2), record(3, 23, 2)];
    let mut w = watch(&records);
    let three = |n: u64| vec![held(11, n), held(12, n), held(23, n)];
    let (_, repair) = run_one_class(&mut w, 3, &three, &|_| SILENT);
    assert_eq!(repair, None, "fresh declarations");
    for bytes in three(4) {
        w.heartbeat(&bytes, key, 35).unwrap();
    }
    assert_eq!(tick(&mut w, 60), None, "the unobserved close at 60");
    assert_eq!(w.census().suspected, 0);
    assert!(
        matches!(w.liveness(host(11)), Some(Liveness::Dead(s)) if s.failure == Failure::Gray),
        "{:?}",
        w.liveness(host(11))
    );
}

/// The declared count reads the health bit of each admitted heartbeat in sequence order. Unhealthy heartbeats that
/// acknowledge no observer heartbeat, delivered one a window, read declared at the onset count; the first newer
/// healthy heartbeat reads the declaration gray, and the sequence floor then refuses the older unhealthy one that
/// arrives after it.
#[test]
fn late_unhealthy_heartbeats_declare_until_a_newer_healthy_one_is_admitted() {
    let mut w = watch(&[record(1, 11, 2)]);
    for n in 1..=3 {
        w.heartbeat(&held(11, n), key, n * H - 5).unwrap();
        tick(&mut w, n * H);
    }
    let reads = |w: &Watch| match w.liveness(host(11)) {
        Some(Liveness::Dead(s)) => Some(s.failure),
        _ => None,
    };
    assert_eq!(reads(&w), Some(Failure::Declared));
    w.heartbeat(&beat(11, 7, 5, &[]), key, 32).unwrap();
    assert_eq!(
        reads(&w),
        Some(Failure::Gray),
        "the newer healthy heartbeat"
    );
    assert_eq!(
        w.heartbeat(&held(11, 4), key, 33),
        Err(WatchRefusal::Replay),
        "the older unhealthy heartbeat"
    );
}

/// One tick of a [`recovering`] run: its repair demand, the census's suspect count, the shards it published and
/// owner 11's reading.
type Recovered = (Option<RepairDemand>, usize, Vec<u32>, Option<Liveness>);

/// The run of the recovering-declaration cases. Owners 11, 12 and 23 declare for three windows and owner 14 is
/// silent throughout. In each window from the fourth the three send `after(owner, window)`, or nothing where it
/// returns `None`, and the probers of one class read every suspect silent. Returns the ticks at `4 * H` to `9 * H`.
fn recovering(after: &dyn Fn(u64, u64) -> Option<Vec<u8>>) -> Vec<Recovered> {
    let records = [
        record(1, 11, 2),
        record(2, 12, 2),
        record(3, 23, 2),
        record(4, 14, 2),
    ];
    let mut w = watch(&records);
    let three = |n: u64| vec![held(11, n), held(12, n), held(23, n)];
    let (shards, repair) = run_one_class(&mut w, 3, &three, &|_| SILENT);
    assert_eq!((shards, repair), (vec![], None), "the hold");
    assert_eq!(w.census().suspected, 1, "the silent owner");
    (4..=9)
        .map(|n| {
            let t = n * H;
            for owner in [11, 12, 23] {
                if let Some(bytes) = after(owner, n) {
                    w.heartbeat(&bytes, key, t - 5).unwrap();
                }
            }
            answer_one_class(&mut w, t - H, &|_| SILENT);
            let repair = tick(&mut w, t);
            let shards = w.published().iter().map(|n| n.shard.get()).collect();
            (repair, w.census().suspected, shards, w.liveness(host(11)))
        })
        .collect()
}

/// A healthy heartbeat with no outstanding work, which counts as progress.
fn healthy(owner: u64, n: u64) -> Option<Vec<u8>> {
    Some(beat(owner, 7, n, &[]))
}

/// Three hosts that leave a declared hold together, at a threshold of 3: each healthy, progressing heartbeat turns
/// its owner's declared suspicion gray, the gray exit ends it two windows and the dwell later, and none of the three
/// counts toward self-suspicion on the way. The observer raises no repair demand and nominates the silent owner
/// beside them at the first tick after the brake ends.
#[test]
fn hosts_that_leave_a_hold_together_progressing_raise_no_repair_demand() {
    let ticks = recovering(&healthy);
    let gray = |since: u64| {
        Some(Liveness::Dead(Suspicion {
            generation: ObservationGeneration(1),
            failure: Failure::Gray,
            since,
        }))
    };
    for (n, (repair, suspected, _, _)) in (4..).zip(&ticks) {
        assert_eq!(*repair, None, "window {n}");
        assert_eq!(*suspected, 1, "window {n}: only the silent owner counts");
    }
    assert_eq!(
        ticks[0].3,
        gray(30),
        "the suspicion turns gray and keeps its stamp"
    );
    assert_eq!(ticks[1].3, gray(30));
    assert_eq!(ticks[2].3, Some(Liveness::Alive), "the gray exit");
    assert_eq!(ticks[0].2, [4], "the silent owner");
}

/// Four owners declare for three windows and through an observer pause. Then 11, 12 and 23 each send a healthy
/// heartbeat with progress, and 14 declares on. Returns the repair demand and the published shards of the ticks at 66
/// and 68, ahead of the next close, and of the close at 70. Behind the unobserved close at 60 no observed window
/// shows that the three were heard, so at 66 and 68 their recovery alone keeps them out of the count. Owner 14
/// counts at no tick, and its votes reach the quorum at 70.
fn recovering_behind_a_pause() -> [(Option<RepairDemand>, Vec<u32>); 3] {
    let records = [
        record(1, 11, 2),
        record(2, 12, 2),
        record(3, 23, 2),
        record(4, 14, 2),
    ];
    let mut w = watch(&records);
    let four = |n: u64| vec![held(11, n), held(12, n), held(23, n), held(14, n)];
    assert_eq!(run_one_class(&mut w, 3, &four, &|_| SILENT).1, None);
    for bytes in four(4) {
        w.heartbeat(&bytes, key, 35).unwrap();
    }
    assert_eq!(tick(&mut w, 60), None, "the unobserved close at 60");
    for owner in [11, 12, 23] {
        w.heartbeat(&beat(owner, 7, 5, &[]), key, 65).unwrap();
    }
    w.heartbeat(&held(14, 5), key, 65).unwrap();
    answer_one_class(&mut w, 65, &|_| SILENT);
    [66, 68, 70].map(|t| {
        let repair = tick(&mut w, t);
        (
            repair,
            w.published().iter().map(|n| n.shard.get()).collect(),
        )
    })
}

/// The control that counts a recovering declaration raises a repair demand of all three hosts behind the pause, renews
/// it at the next tick and publishes nothing while it lasts. The exemption of a recovering host raises none, and the
/// owner that still declares is nominated.
#[test]
fn the_control_that_counts_recovering_declarations_raises_a_repair_demand() {
    assert_eq!(
        recovering_behind_a_pause(),
        [(None, vec![]), (None, vec![]), (None, vec![4])],
        "each host recovers"
    );
    let demand = |suspects, until| Some(RepairDemand { suspects, until });
    let [first, second, close] = planted("recovering-counts", recovering_behind_a_pause);
    assert_eq!(
        first,
        (demand(3, 86), vec![]),
        "the control raises a repair demand"
    );
    assert_eq!(second, (demand(3, 88), vec![]), "the next tick renews it");
    assert_eq!(
        close,
        (demand(0, 88), vec![]),
        "the control publishes nothing under the demand"
    );
}

/// A host that leaves its hold with outstanding work and flat counters is an observed stall, and so is a recovering
/// host that then stalls: each is heard in every window, so neither counts toward self-suspicion. A recovering host
/// whose heartbeats stop counts again at the first window that closes without one.
#[test]
fn a_recovering_declaration_counts_again_without_a_heartbeat() {
    let flat = recovering(&|owner, n| Some(stalled(owner, n)));
    // The totals of one boot accumulate, so each later heartbeat repeats the ones that window 4 reached.
    let then_stalled = recovering(&|owner, n| {
        let reached = Header {
            sequence: n,
            ..header(owner, 7, 4)
        };
        Some(sealed(&reached, &[], OWN))
    });
    // The same with counters that fall back to zero in the same boot.
    let then_zero = recovering(&|owner, n| match n {
        4 => healthy(owner, n),
        _ => Some(stalled(owner, n)),
    });
    let runs = [
        ("flat", flat),
        ("then stalled", then_stalled),
        ("then zero", then_zero),
    ];
    for (run, ticks) in runs {
        for (n, (repair, suspected, _, _)) in (4..).zip(&ticks) {
            assert_eq!(*repair, None, "{run}: window {n}");
            assert_eq!(*suspected, 1, "{run}: window {n}: only the silent owner");
        }
    }

    let then_absent = recovering(&|owner, n| if n == 4 { healthy(owner, n) } else { None });
    assert_eq!(then_absent[0].0, None);
    assert_eq!(
        then_absent[1].0,
        Some(RepairDemand {
            suspects: 4,
            until: 70
        }),
        "a window with no heartbeat"
    );
}

/// A host that leaves its hold with one healthy heartbeat that progresses, and then sends unhealthy heartbeats alone,
/// counts again at the next close, whatever that one said: the three raise a repair demand beside the silent owner at
/// 50 and 60. From 70 on they read declared again, and the demand ends at its deadline.
#[test]
fn a_returning_host_that_sends_only_unhealthy_heartbeats_counts_again() {
    let ticks = recovering(&|owner, n| match n {
        4 => healthy(owner, n),
        _ => Some(held(owner, n)),
    });
    let repairs: Vec<_> = ticks.iter().map(|(repair, ..)| *repair).collect();
    let (first, second, last) = (demand(4, 70), demand(4, 80), demand(1, 80));
    assert_eq!(repairs, [None, first, second, last, None, None]);
}

/// An unobserved close resets the gray exit count and shows no window in which a host was heard, so every recovering
/// host counts at that tick, also where each of them sent a further healthy heartbeat with progress ahead of it.
#[test]
fn an_observer_pause_counts_recovering_declarations() {
    for further in [false, true] {
        let records = [record(1, 11, 2), record(2, 12, 2), record(3, 23, 2)];
        let mut w = watch(&records);
        let three = |n: u64| vec![held(11, n), held(12, n), held(23, n)];
        assert_eq!(run_one_class(&mut w, 3, &three, &|_| SILENT).1, None);
        for owner in [11, 12, 23] {
            w.heartbeat(&beat(owner, 7, 4, &[]), key, 35).unwrap();
        }
        assert_eq!(tick(&mut w, 40), None, "one progressing window");
        assert_eq!(w.census().suspected, 0);
        for owner in [11, 12, 23].into_iter().filter(|_| further) {
            w.heartbeat(&beat(owner, 7, 5, &[]), key, 45).unwrap();
        }
        // The tick comes more than a window and the jitter after the last one, so the close is unobserved.
        assert_eq!(
            tick(&mut w, 66),
            Some(RepairDemand {
                suspects: 3,
                until: 86
            })
        );
    }
}

/// A healthy heartbeat exempts its sender before the window close that turns the declared suspicion gray: a census
/// read and a tick that closes no window count no host that sent one, with progress or with flat counters and
/// outstanding work, because the observer heard it.
#[test]
fn a_healthy_progressing_heartbeat_exempts_its_sender_before_the_window_closes() {
    let run = |beats: fn(u64, u64) -> Vec<u8>| {
        let records = [record(1, 11, 2), record(2, 12, 2), record(3, 23, 2)];
        let mut w = watch(&records);
        let three = |n: u64| vec![held(11, n), held(12, n), held(23, n)];
        assert_eq!(run_one_class(&mut w, 3, &three, &|_| SILENT).1, None);
        for owner in [11, 12, 23] {
            w.heartbeat(&beats(owner, 4), key, 35).unwrap();
        }
        (w.census().suspected, tick(&mut w, 36))
    };
    assert_eq!(run(|owner, n| beat(owner, 7, n, &[])), (0, None));
    assert_eq!(run(stalled), (0, None));
}

#[test]
fn a_declared_owner_with_silent_votes_is_published_below_the_brake_and_a_silent_owner_with_declared_votes_never()
 {
    let records = [
        record(1, 11, 2),
        record(2, 12, 2),
        record(3, 23, 2),
        record(4, 14, 2),
    ];
    let reversed = |suspect: u64| if suspect == 14 { DECLARED } else { SILENT };
    let mut w = watch(&records);
    let three = |n: u64| vec![held(11, n), held(12, n), held(23, n)];
    let (shards, repair) = run_one_class(&mut w, 5, &three, &reversed);
    assert_eq!(repair, None);
    assert!(shards.is_empty(), "under the brake: {shards:?}");

    let mut w = watch(&records);
    let two = |n: u64| vec![held(11, n), held(12, n), beat(23, 7, n, &[])];
    let (shards, _) = run_one_class(&mut w, 5, &two, &reversed);
    assert_eq!(shards, [1, 2], "below the brake");
}

/// Revalidation applies the brake at its own time: a nomination published while two owners declare revalidates
/// until a third owner's declaration turns fresh, and refuses after it.
#[test]
fn revalidation_refuses_a_declared_nomination_once_the_brake_holds() {
    let records = [record(1, 11, 2), record(2, 12, 2), record(3, 23, 2)];
    let mut w = watch(&records);
    // Owner 23 is healthy for three windows, then declares from its fourth.
    let late = |n: u64| {
        let third = if n <= 3 {
            beat(23, 7, n, &[])
        } else {
            held(23, n)
        };
        vec![held(11, n), held(12, n), third]
    };
    let (shards, _) = run_one_class(&mut w, 4, &late, &|_| DECLARED);
    assert_eq!(shards, [1, 2]);
    let kept = *w.published().iter().find(|n| n.shard.get() == 1).unwrap();
    for n in 5..=6 {
        let t = n * H;
        for bytes in late(n) {
            w.heartbeat(&bytes, key, t - 5).unwrap();
        }
        if n == 5 {
            assert!(valid(&w, &kept, 46), "two fresh declarations");
        }
        answer_one_class(&mut w, t - H, &|_| DECLARED);
        tick(&mut w, t);
    }
    for h in [11, 12, 23] {
        assert!(
            matches!(w.liveness(host(h)), Some(Liveness::Dead(s)) if s.failure == Failure::Declared),
            "{h} declares"
        );
    }
    w.heartbeat(&held(11, 7), key, 61).unwrap();
    assert!(!valid(&w, &kept, 61), "the brake holds at revalidation");
    let unbraked = planted("unbraked", || valid(&w, &kept, 61));
    assert!(
        unbraked,
        "the heartbeat at 61 stands behind the close at 60"
    );
}

/// An owner's declaration still counts toward the brake in a window its heartbeat misses, so the other declared
/// owners' shards stay unpublished on one observer class. The brake releases and the watch publishes shards 1 and
/// 2 when owner 23 sends a healthy heartbeat or reads silent after `D` consecutive windows without a heartbeat.
#[test]
fn the_brake_holds_through_a_declared_owners_empty_window_and_ends_at_its_healthy_heartbeat_or_silence()
 {
    let records = [
        record(1, 11, 2),
        record(2, 12, 2),
        record(3, 23, 2),
        record(4, 14, 2),
    ];
    let reading = |suspect: u64| if suspect == 14 { SILENT } else { DECLARED };
    let run = |windows: u64, third: &dyn Fn(u64) -> Option<Vec<u8>>| {
        let mut w = watch(&records);
        let beats = |n: u64| {
            let mut beats = vec![held(11, n), held(12, n)];
            beats.extend(third(n));
            beats
        };
        let (shards, repair) = run_one_class(&mut w, windows, &beats, &reading);
        assert_eq!(repair, None);
        shards
    };

    let skips = |n: u64| (n != 4).then(|| held(23, n));
    assert_eq!(
        run(5, &skips),
        [4],
        "a window with no heartbeat keeps the brake"
    );

    let recovers = |n: u64| {
        Some(if n < 4 {
            held(23, n)
        } else {
            beat(23, 7, n, &[])
        })
    };
    assert_eq!(
        run(5, &recovers),
        [1, 2, 4],
        "a healthy heartbeat ends the declaration"
    );

    let stops = |n: u64| (n < 4).then(|| held(23, n));
    assert_eq!(
        run(5, &stops),
        [4],
        "two windows with no heartbeat keep the brake"
    );
    let published = run(6, &stops);
    assert!(
        published.contains(&1) && published.contains(&2),
        "the third reads silent and ends the declaration: {published:?}"
    );
}

#[test]
fn three_owners_that_declare_in_turn_are_each_nominated_with_one_declared_reading_behind_each_tick()
{
    let records = [record(1, 11, 2), record(2, 12, 2), record(3, 23, 2)];
    let mut w = watch(&records);
    let unhealthy = |owner: u64, n: u64| match owner {
        11 => (1..=4).contains(&n),
        12 => (3..=6).contains(&n),
        _ => (5..=8).contains(&n),
    };
    let (mut published, mut declared) = (Vec::new(), Vec::new());
    for n in 1..=8 {
        let t = n * H;
        for owner in [11, 12, 23] {
            let bytes = match unhealthy(owner, n) {
                true => held(owner, n),
                false => beat(owner, 7, n, &[]),
            };
            w.heartbeat(&bytes, key, t - 5).unwrap();
        }
        answer_one_class(&mut w, t - H, &|_| DECLARED);
        assert_eq!(tick(&mut w, t), None, "{t}: no repair demand");
        published.extend(w.published().iter().map(|n| (t, n.shard.get())));
        let reads_declared = |h: &u64| match w.liveness(host(*h)) {
            Some(Liveness::Dead(s)) => s.failure == Failure::Declared,
            _ => false,
        };
        let owners: Vec<u64> = [11, 12, 23].into_iter().filter(reads_declared).collect();
        declared.push(owners);
    }
    assert_eq!(published, [(40, 1), (60, 2), (80, 3)]);
    let none = Vec::new;
    let one_in_turn = [
        none(),
        none(),
        vec![11],
        vec![11],
        vec![12],
        vec![12],
        vec![23],
        vec![23],
    ];
    assert_eq!(declared, one_in_turn, "the owners that read declared");
}

/// A probe cycle that spends every round on UNKNOWN answers reads UNKNOWN at its judging close, and the declaration
/// under it stays fresh: three declaring owners at a threshold of 3 stay out of the self-suspicion count and keep
/// the brake through every spent cycle.
#[test]
fn an_exhausted_probe_cycle_keeps_a_fresh_declaration_out_of_self_suspicion() {
    let records = [record(1, 11, 2), record(2, 12, 2), record(3, 23, 2)];
    let mut w = watch(&records);
    let three = |n: u64| vec![held(11, n), held(12, n), held(23, n)];
    let mut unknown = false;
    for n in 1..=9 {
        let t = n * H;
        for bytes in three(n) {
            w.heartbeat(&bytes, key, t - 5).unwrap();
        }
        answer_one_class(&mut w, t - H, &|_| Reading::Unknown);
        assert_eq!(tick(&mut w, t), None, "{t}: no self-suspicion");
        unknown |= w.liveness(host(11)) == Some(Liveness::Unknown);
        assert_eq!(w.census().suspected, 0, "{t}");
    }
    assert!(unknown, "a spent cycle read UNKNOWN");
}

#[test]
fn a_holder_grace_above_the_peer_grace_holds_the_nomination_from_the_tracking_s_start() {
    const TRACKED: u64 = 1_000;
    let first_published = |grace: u64| {
        let mut b = bounds();
        b.arbiter.holder_grace = grace;
        let mut w = Watch::new(host(OWN), OBS_BOOT, b).unwrap();
        w.sync(&[record(1, 11, 2)], &placement(), TRACKED).unwrap();
        for t in [TRACKED + 10, TRACKED + 20, TRACKED + 30] {
            tick(&mut w, t);
        }
        assert!(dead(&w, 11), "grace {grace}: the silent owner is suspected");
        (TRACKED + 40..=TRACKED + 260).step_by(10).find(|&t| {
            answer(&mut w, t - H, SILENT);
            tick(&mut w, t);
            !w.published().is_empty()
        })
    };
    assert_eq!(
        first_published(5),
        Some(TRACKED + 40),
        "a grace below the peer grace publishes at the first quorum"
    );
    assert_eq!(
        first_published(200),
        Some(TRACKED + 210),
        "the first tick past the grace publishes"
    );
}

fn served(shard: u32, attempts: u32, volume: VolumeState) -> Entry {
    Entry {
        epoch: ActivatedEpoch::new(2 * attempts).unwrap(),
        volume,
        ..entry(shard, None)
    }
}

fn listing(sender: u64, sequence: u64, entries: &[Entry]) -> Vec<u8> {
    let header = Header {
        healthy: false,
        io: 0,
        completions: 0,
        pending: 0,
        ..header(sender, 7, sequence)
    };
    sealed(&header, entries, OWN)
}

const ACTIVE: VolumeState = VolumeState::Active;

fn three_shards_of_one_owner() -> Watch {
    watch(&[record(1, 11, 2), record(2, 11, 2), record(3, 11, 2)])
}

#[test]
fn a_declared_owner_keeps_the_shards_its_unhealthy_heartbeat_lists_at_their_tenures() {
    let mut w = three_shards_of_one_owner();
    let neighbours = [served(2, 2, ACTIVE), served(3, 2, ACTIVE)];
    let beats = |n: u64| vec![listing(11, n, &neighbours)];
    let (shards, repair) = run_one_class(&mut w, 6, &beats, &|_| DECLARED);
    assert_eq!(repair, None);
    assert_eq!(shards, [1], "the unlisted shard alone");
    assert!(
        matches!(w.liveness(host(11)), Some(Liveness::Dead(s)) if s.failure == Failure::Declared),
        "the owner still reads declared"
    );
}

#[test]
fn a_declared_owner_that_falls_silent_loses_the_shards_its_heartbeat_listed() {
    let mut w = three_shards_of_one_owner();
    let neighbours = [served(2, 2, ACTIVE), served(3, 2, ACTIVE)];
    let beats = |n: u64| match n {
        1..=5 => vec![listing(11, n, &neighbours)],
        _ => Vec::new(),
    };
    let reading = |_| SILENT;
    let (declared, _) = run_one_class(&mut w, 5, &beats, &|_| DECLARED);
    assert_eq!(declared, [1]);
    let mut silent = Vec::new();
    for n in 6..=12 {
        let t = n * H;
        answer_one_class(&mut w, t - H, &reading);
        tick(&mut w, t);
        silent.extend(w.published().iter().map(|n| n.shard.get()));
    }
    silent.sort_unstable();
    silent.dedup();
    assert!(
        matches!(w.liveness(host(11)), Some(Liveness::Dead(s)) if s.failure == Failure::Silent),
        "{:?}",
        w.liveness(host(11))
    );
    assert!(
        silent.contains(&2) && silent.contains(&3),
        "the silent owner's listed shards move: {silent:?}"
    );
}

#[test]
fn a_listing_of_another_epoch_another_generation_or_a_retired_volume_keeps_no_shard() {
    let mut w = three_shards_of_one_owner();
    let entries = [served(2, 3, ACTIVE), served(3, 2, VolumeState::Retired)];
    let beats = |n: u64| vec![listing(11, n, &entries)];
    let (shards, _) = run_one_class(&mut w, 6, &beats, &|_| DECLARED);
    assert_eq!(
        shards,
        [1, 2, 3],
        "the entry of the attempt after the target's"
    );
    let another_generation = Entry {
        generation: ShardGeneration::new(4).unwrap(),
        ..served(2, 2, ACTIVE)
    };
    let mut w = three_shards_of_one_owner();
    let entries = [another_generation, served(3, 2, ACTIVE)];
    let beats = |n: u64| vec![listing(11, n, &entries)];
    let (shards, _) = run_one_class(&mut w, 6, &beats, &|_| DECLARED);
    assert_eq!(
        shards,
        [1, 2],
        "the entry of generation 4 at the target's epoch"
    );
}

#[test]
fn a_listing_of_the_attempt_before_the_target_s_keeps_its_shard_and_one_two_attempts_before_keeps_none()
 {
    let mut w = watch(&[record(1, 11, 3), record(2, 11, 3), record(3, 11, 3)]);
    let entries = [served(2, 1, ACTIVE), served(3, 2, ACTIVE)];
    let beats = |n: u64| vec![listing(11, n, &entries)];
    let (shards, _) = run_one_class(&mut w, 6, &beats, &|_| DECLARED);
    assert_eq!(
        shards,
        [1, 2],
        "shard 3's entry names the attempt before its record's third, shard 2's the first"
    );
}

#[test]
fn a_shard_that_leaves_the_next_unhealthy_heartbeat_is_nominated() {
    let mut w = three_shards_of_one_owner();
    let both = [served(2, 2, ACTIVE), served(3, 2, ACTIVE)];
    let one = [served(3, 2, ACTIVE)];
    let beats = |n: u64| match n {
        1..=5 => vec![listing(11, n, &both)],
        _ => vec![listing(11, n, &one)],
    };
    let (early, _) = run_one_class(&mut w, 5, &beats, &|_| DECLARED);
    assert_eq!(early, [1]);
    let mut late = Vec::new();
    for n in 6..=7 {
        let t = n * H;
        for bytes in beats(n) {
            w.heartbeat(&bytes, key, t - 5).unwrap();
        }
        answer_one_class(&mut w, t - H, &|_| DECLARED);
        tick(&mut w, t);
        late.extend(w.published().iter().map(|n| n.shard.get()));
    }
    assert_eq!(late, [2], "the shard the last heartbeat omits");
}

#[test]
fn a_nomination_revalidates_only_while_the_declaring_owner_omits_its_tenure() {
    let mut w = three_shards_of_one_owner();
    let neighbour = [served(3, 2, ACTIVE)];
    let beats = |n: u64| vec![listing(11, n, &neighbour)];
    let (shards, _) = run_one_class(&mut w, 4, &beats, &|_| DECLARED);
    assert_eq!(shards, [1, 2]);
    let second = *(w.published().iter())
        .find(|n| n.shard.get() == 2)
        .expect("shard 2's nomination of the fourth window");
    assert!(
        !valid(&w, &second, 41) && !w.stands(&second, 41, clock(41), true),
        "no heartbeat of the declared owner behind the nomination"
    );
    w.heartbeat(&listing(11, 5, &neighbour), key, 41).unwrap();
    assert!(valid(&w, &second, 41));
    assert!(w.stands(&second, 41, clock(41), true));
    let both = [served(2, 2, ACTIVE), served(3, 2, ACTIVE)];
    w.heartbeat(&listing(11, 6, &both), key, 42).unwrap();
    assert!(
        !valid(&w, &second, 43),
        "the owner's last unhealthy heartbeat lists the tenure"
    );
    assert!(
        !w.stands(&second, 43, clock(43), true),
        "a nomination of a listed tenure stands no longer"
    );
    w.heartbeat(&listing(11, 7, &neighbour), key, 44).unwrap();
    assert!(valid(&w, &second, 45), "the next one omits it again");
    assert!(w.stands(&second, 45, clock(45), true));
}

#[test]
fn the_tenures_a_full_heartbeat_omits_are_nominated() {
    let owned = beat::MAX_ENTRIES as u32 + 2;
    let records: Vec<_> = (1..=owned).map(|shard| record(shard, 11, 2)).collect();
    let wide = WatchBounds {
        shards: records.len(),
        ..bounds()
    };
    let mut w = watch_with(&records, wide);
    let listed: Vec<_> = (1..=beat::MAX_ENTRIES as u32)
        .map(|shard| served(shard, 2, ACTIVE))
        .collect();
    let beats = |n: u64| vec![listing(11, n, &listed)];
    let (shards, _) = run_one_class(&mut w, 6, &beats, &|_| DECLARED);
    assert_eq!(shards, [owned - 1, owned]);
}

const NONE: [u32; 0] = [];

fn run_observer(
    w: &mut Watch,
    (from, to): (u64, u64),
    healthy: bool,
    beats: &dyn Fn(u64) -> Vec<Vec<u8>>,
    reading: &dyn Fn(u64) -> Reading,
) -> Vec<u32> {
    let mut shards = Vec::new();
    for n in from..=to {
        let t = n * H;
        for bytes in beats(n) {
            w.heartbeat(&bytes, key, t - 5).unwrap();
        }
        answer_one_class(w, t - H, reading);
        w.tick(t, clock(t), healthy).unwrap();
        shards.extend(w.published().iter().map(|n| n.shard.get()));
    }
    shards.sort_unstable();
    shards
}

fn published(w: &Watch, shard: u32) -> Nominated {
    *(w.published().iter())
        .find(|n| n.shard.get() == shard)
        .expect("the tick published the shard")
}

#[test]
fn an_unhealthy_observer_nominates_a_declared_owner_and_a_silent_one() {
    let records = [record(1, 11, 2), record(2, 14, 2)];
    let beats = |n: u64| vec![held(11, n)];
    let reading = |suspect: u64| if suspect == 11 { DECLARED } else { SILENT };
    for healthy in [true, false] {
        let mut w = watch(&records);
        assert_eq!(
            run_observer(&mut w, (1, 3), healthy, &beats, &reading),
            NONE
        );
        assert_eq!(
            run_observer(&mut w, (4, 4), healthy, &beats, &reading),
            [1, 2]
        );
        let both = [1, 2].map(|shard| published(&w, shard));
        assert_eq!(
            run_observer(&mut w, (5, 6), healthy, &beats, &reading),
            NONE
        );
        for nominated in &both {
            assert!(w.revalidate(nominated, 61, clock(61), healthy).is_some());
            assert!(w.stands(nominated, 61, clock(61), healthy));
            assert!(
                w.revalidate(nominated, 61, Clock::Untrusted, healthy)
                    .is_none(),
                "an untrusted clock"
            );
        }
        for t in [70, 80, 90] {
            w.heartbeat(&held(11, t / H), key, t - 5).unwrap();
            w.tick(t, clock(t), healthy).unwrap();
        }
        for nominated in &both {
            assert!(
                w.revalidate(nominated, 91, clock(91), healthy).is_none(),
                "the votes issued at 50 count through 85"
            );
            assert!(
                w.stands(nominated, 91, clock(91), healthy),
                "a lapsed quorum"
            );
            assert!(!w.stands(nominated, 91, Clock::Untrusted, healthy));
        }
    }
}

fn stands(w: &Watch, n: &Nominated, t: u64) -> bool {
    w.stands(n, t, clock(t), true)
}

fn silent_and_nominated() -> (Watch, Nominated) {
    let mut w = watch(&[record(1, 11, 2)]);
    w.heartbeat(&stalled(11, 1), key, 5).unwrap();
    for t in [10, 20, 30, 40] {
        tick(&mut w, t);
    }
    answer(&mut w, 40, SILENT);
    tick(&mut w, 50);
    let [n] = w.published() else {
        panic!("one nomination: {:?}", w.published());
    };
    let n = *n;
    assert!(valid(&w, &n, 50) && stands(&w, &n, 50));
    (w, n)
}

fn own(w: &Watch) -> Option<Failure> {
    match w.liveness(host(11)) {
        Some(Liveness::Dead(suspicion)) => Some(suspicion.failure),
        _ => None,
    }
}

#[test]
fn an_owner_heard_under_a_standing_quorum_is_nominated_no_more_until_two_windows_stand_empty() {
    let (mut w, n) = silent_and_nominated();
    answer(&mut w, 50, SILENT);
    assert!(stands(&w, &n, 54));
    w.heartbeat(&beat(11, 7, 2, &[]), key, 55).unwrap();
    tick(&mut w, 60);
    tick(&mut w, 70);
    assert_eq!(own(&w), Some(Failure::Silent));
    for t in [70, 71, 79] {
        assert!(!valid(&w, &n, t) && !stands(&w, &n, t), "{t}: one empty");
    }
    tick(&mut w, 80);
    assert!(
        valid(&w, &n, 80) && stands(&w, &n, 80),
        "the quorum of 50 counts to 85, and two windows stand empty"
    );
    w.heartbeat(&beat(11, 7, 3, &[]), key, 82).unwrap();
    assert!(!valid(&w, &n, 82) && !stands(&w, &n, 82), "heard again");
}

#[test]
fn a_stalled_owner_heard_in_every_window_is_nominated_by_a_gray_suspicion_of_two_classes_alone() {
    let mut w = watch(&[record(1, 11, 2)]);
    let mut n = None;
    for window in 1..=30 {
        let t = window * H;
        w.heartbeat(&stalled(11, window), key, t - 5).unwrap();
        answer(&mut w, t - 5, GRAY);
        for at in t - 5..t {
            assert!(n.is_none_or(|n| stands(&w, &n, at)), "{at}");
        }
        tick(&mut w, t);
        n = n.or(w.published().first().copied());
        for at in t..t + 5 {
            assert!(n.is_none_or(|n| stands(&w, &n, at)), "{at}");
        }
        assert_eq!(n.is_some(), t >= 50, "{t}: nominated on four flat windows");
    }

    let (mut w, n) = silent_and_nominated();
    for t in (60..=120).step_by(H as usize) {
        w.heartbeat(&stalled(11, t / H), key, t - 5).unwrap();
        answer(&mut w, t - 5, GRAY);
        let gray = |w: &Watch| own(w) == Some(Failure::Gray);
        let read = (valid(&w, &n, t - 5), stands(&w, &n, t - 5));
        assert_eq!(read, (gray(&w), gray(&w)), "{t}: ahead of the close");
        tick(&mut w, t);
        assert_eq!(
            gray(&w),
            t >= 70,
            "{t}: two exit windows, and a dwell of 30 from 40"
        );
        let read = (valid(&w, &n, t), stands(&w, &n, t));
        assert_eq!(read, (gray(&w), gray(&w)), "{t}: behind the close");
    }
}

#[test]
fn a_lapsed_quorum_keeps_no_nomination_of_an_owner_heard_in_every_other_window_with_flat_counters()
{
    let (mut w, n) = silent_and_nominated();
    answer(&mut w, 50, Reading::Unknown);
    assert!(!valid(&w, &n, 54) && stands(&w, &n, 54), "a silent owner");
    for t in (60..=210).step_by(H as usize) {
        if t % 20 == 0 {
            w.heartbeat(&stalled(11, t / H), key, t - 5).unwrap();
        }
        answer(&mut w, t - 5, Reading::Unknown);
        for at in t - 5..t {
            assert!(!stands(&w, &n, at), "{at}: at most one window empty");
        }
        tick(&mut w, t);
        assert_eq!(
            own(&w),
            Some(Failure::Silent),
            "{t}: no two exit windows in a row"
        );
        assert!(!w.hears(host(11), t), "{t}: three stalled windows");
        assert!(!valid(&w, &n, t), "{t}: the quorum has lapsed");
        assert_eq!(
            w.returning(host(11), t),
            t < 105,
            "{t}: first heard at 55, and a span of 30 + 2 * 10"
        );
        for at in t..t + 5 {
            assert!(!stands(&w, &n, at), "{at}: at most one window empty");
        }
    }
    assert!(!stands(&w, &n, 219), "one window empty behind 195");
    tick(&mut w, 220);
    assert!(stands(&w, &n, 220), "two windows empty behind 195");
}

#[test]
fn a_stalled_owner_heard_in_every_other_window_stays_silent_and_is_nominated_again_past_its_span() {
    for votes in [SILENT, GRAY] {
        let (mut w, n) = silent_and_nominated();
        for t in (60..=300).step_by(H as usize) {
            if t % 20 == 0 {
                w.heartbeat(&stalled(11, t / H), key, t - 5).unwrap();
            }
            answer(&mut w, t - 5, votes);
            tick(&mut w, t);
            assert_eq!(own(&w), Some(Failure::Silent), "{t}: not gray");
            assert_eq!(w.stalled(host(11)), Some(t as u32 / 10 - 1), "{t}");
            for at in [t, t + 4, t + 5] {
                let read = (valid(&w, &n, at), stands(&w, &n, at));
                let past = at >= 105;
                assert_eq!(read, (past, past), "{at}: first heard at 55");
            }
        }
    }
}

#[test]
fn a_lapsed_quorum_stands_for_no_report_while_the_observer_suspects_itself() {
    let records = [record(1, 11, 2), record(2, 12, 2), record(3, 14, 2)];
    let mut w = watch(&records);
    let two_owners_through_window_4 = |n: u64| match n {
        1..=4 => vec![beat(12, 7, n, &[]), beat(14, 7, n, &[])],
        _ => Vec::new(),
    };
    assert_eq!(
        run_observer(&mut w, (1, 4), true, &two_owners_through_window_4, &|_| {
            SILENT
        }),
        [1]
    );
    let silent = published(&w, 1);
    for t in [50, 60] {
        assert_eq!(tick(&mut w, t), None);
    }
    assert!(
        !valid(&w, &silent, 66),
        "the votes issued at 30 count through 65"
    );
    assert!(w.stands(&silent, 66, clock(66), true), "a lapsed quorum");
    let demand = tick(&mut w, 70).expect("three silent owners");
    assert_eq!(demand.suspects, 3);
    assert!(!w.stands(&silent, 71, clock(71), true));
    assert!(!valid(&w, &silent, 71));
}

#[test]
fn an_unhealthy_observer_counts_as_one_declaration_toward_the_brake_of_three() {
    let records = [record(1, 11, 2), record(2, 14, 2)];
    let beats = |n: u64| vec![held(11, n), held(14, n)];
    let mut w = watch(&records);
    assert_eq!(
        run_observer(&mut w, (1, 4), true, &beats, &|_| DECLARED),
        [1, 2],
        "two declarations beside a healthy observer"
    );
    let first = published(&w, 1);
    w.heartbeat(&held(11, 5), key, 41).unwrap();
    assert!(w.revalidate(&first, 41, clock(41), true).is_some());
    assert!(w.stands(&first, 41, clock(41), true));
    assert!(
        w.revalidate(&first, 41, clock(41), false).is_none(),
        "the observer's own declaration is the third"
    );
    assert!(!w.stands(&first, 41, clock(41), false));
    let mut w = watch(&records);
    assert_eq!(
        run_observer(&mut w, (1, 6), false, &beats, &|_| DECLARED),
        NONE,
        "three declarations, the observer's own among them"
    );
}

#[test]
fn declared_votes_beside_a_silent_suspicion_form_no_quorum() {
    let neighbours = [served(2, 2, ACTIVE), served(3, 2, ACTIVE)];
    let mut w = three_shards_of_one_owner();
    let cut_ahead_of_the_declaration = |n: u64| match n {
        1..=2 => vec![beat(11, 7, n, &[])],
        _ => Vec::new(),
    };
    assert_eq!(
        run_observer(
            &mut w,
            (1, 10),
            true,
            &cut_ahead_of_the_declaration,
            &|_| DECLARED
        ),
        NONE
    );
    assert!(
        matches!(w.liveness(host(11)), Some(Liveness::Dead(s)) if s.failure == Failure::Silent)
    );

    let mut w = three_shards_of_one_owner();
    let cut_in_windows_6_to_10 = |n: u64| match n {
        6..=10 => Vec::new(),
        _ => vec![listing(11, n, &neighbours)],
    };
    assert_eq!(
        run_observer(&mut w, (1, 4), true, &cut_in_windows_6_to_10, &|_| DECLARED),
        [1]
    );
    let failed = published(&w, 1);
    assert_eq!(
        run_observer(&mut w, (5, 8), true, &cut_in_windows_6_to_10, &|_| DECLARED),
        NONE
    );
    assert!(
        matches!(w.liveness(host(11)), Some(Liveness::Dead(s)) if s.failure == Failure::Silent)
    );
    assert!(!valid(&w, &failed, 81), "the failed shard waits");
    assert!(!w.stands(&failed, 81, clock(81), true));
    assert_eq!(
        run_observer(&mut w, (9, 11), true, &cut_in_windows_6_to_10, &|_| {
            DECLARED
        }),
        NONE
    );
    assert!(
        valid(&w, &failed, 111),
        "the first close behind a heartbeat that arrived reads declared"
    );
}

#[test]
fn a_silent_owner_that_returns_unhealthy_keeps_the_shards_its_heartbeat_lists() {
    let neighbours = [served(2, 2, ACTIVE), served(3, 2, ACTIVE)];
    let mut w = three_shards_of_one_owner();
    assert_eq!(
        run_observer(&mut w, (1, 4), true, &|_| Vec::new(), &|_| SILENT),
        [1, 2, 3]
    );
    let [failed, listed] = [1, 2].map(|shard| published(&w, shard));
    assert!(valid(&w, &listed, 41));
    w.heartbeat(&listing(11, 1, &neighbours), key, 45).unwrap();
    assert!(
        matches!(w.liveness(host(11)), Some(Liveness::Dead(s)) if s.failure == Failure::Silent)
    );
    assert!(!valid(&w, &listed, 46), "the listed tenure");
    assert!(!w.stands(&listed, 46, clock(46), true));
    assert!(valid(&w, &failed, 46), "the tenure the heartbeat omits");
    let beats = |n: u64| vec![listing(11, n, &neighbours)];
    assert_eq!(
        run_observer(&mut w, (5, 8), true, &beats, &|_| SILENT),
        NONE
    );
    assert!(!valid(&w, &listed, 81));
}

#[test]
fn an_entry_whose_report_is_older_than_the_restart_grace_of_60_s_lists_no_tenure() {
    const GRACE_US: u64 = 60_000_000;
    let aged = |shard: u32, report_age_us: u64| Entry {
        report_age_us,
        ..served(shard, 2, ACTIVE)
    };
    let entries = [aged(2, GRACE_US + 1), aged(3, u64::MAX)];
    let mut w = three_shards_of_one_owner();
    let beats = |n: u64| vec![listing(11, n, &entries)];
    let (shards, _) = run_one_class(&mut w, 6, &beats, &|_| DECLARED);
    assert_eq!(shards, [1, 2, 3]);
    let entries = [aged(2, GRACE_US), aged(3, 0)];
    let mut w = three_shards_of_one_owner();
    let beats = |n: u64| vec![listing(11, n, &entries)];
    let (shards, _) = run_one_class(&mut w, 6, &beats, &|_| DECLARED);
    assert_eq!(shards, [1]);
}

#[test]
fn a_gray_suspicion_that_reads_silent_behind_a_cut_stands_again_from_the_close_behind_the_return() {
    let mut w = watch(&[record(1, 11, 2)]);
    let mut n = None;
    for window in 1..=9 {
        let t = window * H;
        if window <= 6 {
            w.heartbeat(&stalled(11, window), key, t - 5).unwrap();
        }
        answer(&mut w, t - 5, GRAY);
        tick(&mut w, t);
        n = n.or(w.published().first().copied());
    }
    let n = n.expect("the stalled owner's nomination");
    assert_eq!(own(&w), Some(Failure::Silent), "three empty windows");
    assert!(stands(&w, &n, 90));
    w.heartbeat(&stalled(11, 10), key, 95).unwrap();
    answer(&mut w, 95, GRAY);
    assert!(!valid(&w, &n, 99) && !stands(&w, &n, 99));
    tick(&mut w, 100);
    assert_eq!(own(&w), Some(Failure::Gray));
    assert!(valid(&w, &n, 100) && stands(&w, &n, 100));
}

#[path = "detect_attempt_tests.rs"]
mod attempt;

#[path = "detect_answers_tests.rs"]
mod answers;
