use crate::net::OwnerConfig;
use crate::net::driver::{OperationId, Outcome, Request, Submit, Taken};
use crate::net::fetch::{FetchConfig, FetchCore};
use crate::net::geometry::FRAGMENT_LEN;
use crate::net::owner_tests::OWNER;
use crate::net::put::PutConfig;
use crate::net::session::Caps;
use crate::probe;
use crate::storage::owner_fixture::Shape;

use super::{Limits, SIZES, Sizes, scene_sized, slot_zero};

const SLOTS: usize = 4;

fn env(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn body(size: usize, slot: usize) -> Vec<u8> {
    (0..size)
        .map(|at| {
            (at as u8)
                .wrapping_mul(29)
                .wrapping_add(slot as u8 * 13 + size as u8)
        })
        .collect()
}

fn name(n: u32) -> [u8; 32] {
    let mut key = [0u8; 32];
    key[..4].copy_from_slice(&n.to_le_bytes());
    key[31] = 0x6D;
    key
}

struct Sums {
    acc: [u64; probe::N],
    cnt: [u64; probe::N],
}

fn sums() -> Sums {
    let (acc, cnt) = probe::snapshot();
    Sums { acc, cnt }
}

pub(crate) fn hit_client() {
    let window = env("HC_WINDOW", 4) as u32;
    let k = env("HC_K", 1) as usize;
    let size = env("HC_SIZE", 1_000) as usize;
    let owner_batch = env("HC_OWNER_BATCH", if window >= 16 { 16 } else { 8 }) as u32;
    let client_batch = env("HC_CLIENT_BATCH", 32) as u32;
    let boxes = env("HC_BOXES", u64::from(4 * window)) as u32;
    let warm = env("HC_WARM", 200);
    let hits_max = env("HC_HITS", 2_000);
    let idle_turns = env("HC_IDLE_TURNS", 2_000);
    let probes = env("HB_PROBE", 1) != 0;
    assert!((1..=SLOTS).contains(&k));
    probe::set_mask(env("HB_MASK", u64::MAX));
    probe::set_fetch_window(window);
    probe::set_tail_grant(env("HB_TAIL_GRANT", 0) != 0);
    probe::set_client_cold(env("HB_COLD", 0) != 0);
    probe::set_ahead_lines(
        env("HB_AHEAD_NEXT", 0) as usize,
        env("HB_AHEAD_PAIR", 0) as usize,
    );
    let head = format!(
        "window={window} k={k} size={size} owner_batch={owner_batch} client_batch={client_batch} boxes={boxes}"
    );
    let objects: Vec<Vec<u8>> = (0..SLOTS).map(|slot| body(size, slot)).collect();
    let keys: Vec<[u8; 32]> = (0..SLOTS as u32).map(|slot| name(slot + 1)).collect();
    let published: Vec<([u8; 32], usize, &[u8])> = (keys.iter().zip(&objects))
        .map(|(key, object)| (*key, 0, object.as_slice()))
        .collect();
    let owner = OwnerConfig {
        caps: Caps { slots: 4, window },
        batch: owner_batch,
        request_slots: 8,
        peer_requests: 4,
        put: PutConfig {
            puts: 4,
            peer_puts: 2,
            run_waiters: 4,
            ..OWNER.put
        },
        ..OWNER
    };
    let body_cap = 31 * FRAGMENT_LEN;
    let sizes = Sizes {
        batch: client_batch,
        entries: 6,
        limits: Limits {
            metadata_cap: 64,
            body_cap,
        },
        store_body: body_cap as usize,
        owner,
        boxes,
        shape: Some(Shape {
            units: env("HC_UNITS", 4_096) as usize,
            slots: env("HC_SLOTS", 64) as usize,
        }),
        ..SIZES
    };
    let fetch = FetchConfig {
        retry_us: 3_000,
        attempts: 30,
        window,
        boxes,
    };
    println!(
        "HC6 {head} metric=charge fetch_core_bytes={:?} slots=4 pool_packets={} packet_stride=16384 fragment={}",
        FetchCore::charge(&fetch, 4),
        client_batch + boxes.max(24),
        FRAGMENT_LEN,
    );
    scene_sized(0x6E7, slot_zero, &published, sizes, |mut scene| {
        run(
            &mut scene,
            &head,
            &keys,
            &objects,
            (k, warm, hits_max, idle_turns, probes),
            body_cap,
        );
    });
}

fn run(
    scene: &mut super::Scene<'_, '_>,
    head: &str,
    keys: &[[u8; 32]],
    objects: &[Vec<u8>],
    (k, warm, hits_max, idle_turns, probes): (usize, u64, u64, u64, bool),
    body_cap: u32,
) {
    scene.open(1);
    let room = (64 + body_cap) as usize;
    let mut spare: Vec<Box<[u8]>> = (0..SLOTS)
        .map(|_| vec![0u8; room].into_boxed_slice())
        .collect();
    let mut live: [Option<OperationId>; SLOTS] = [None; SLOTS];
    let (mut done, mut hits, mut rounds, mut span_rounds) = (0_u64, 0_u64, 0_u64, 0_u64);
    let mut from: Option<Sums> = None;
    if probes {
        probe::set_on(true);
    }
    probe::set_driver_phase(0);
    loop {
        for slot in 0..k {
            if live[slot].is_some() {
                continue;
            }
            let buffer = spare.pop().expect("a spare buffer");
            let now = scene.now();
            let submit = Submit {
                key: keys[slot],
                request: Request::Get,
                intended_us: now.saturating_sub(2),
                attempted_us: now.saturating_sub(1),
                deadline_us: now + 30_000_000,
                buffer,
            };
            live[slot] = Some(
                scene
                    .driver
                    .submit(submit, now)
                    .expect("the table takes the submit"),
            );
        }
        scene.round();
        rounds += 1;
        span_rounds += u64::from(from.is_some());
        for slot in 0..k {
            let Some(id) = live[slot] else {
                continue;
            };
            if let Taken::Done(terminal) = scene.driver.take(id) {
                assert_eq!(terminal.outcome, Outcome::Complete, "slot {slot}");
                assert!(
                    terminal.bytes() == objects[slot].as_slice(),
                    "slot {slot} differs"
                );
                spare.push(terminal.into_buffer());
                live[slot] = None;
                done += 1;
                hits += u64::from(from.is_some());
            }
        }
        if from.is_none() && done >= warm {
            from = Some(sums());
            probe::client_clear();
            probe::set_driver_phase(1);
        }
        if hits >= hits_max {
            break;
        }
        assert!(rounds < 20_000_000, "the hits end");
    }
    let to = sums();
    let from = from.expect("a span");
    let stats = probe::client_stats();
    probe::set_driver_phase(2);
    for _ in 0..2_000 {
        if scene.driver.counters().entries_in_use == 0 {
            break;
        }
        scene.round();
        #[allow(clippy::needless_range_loop)]
        for slot in 0..k {
            if let Some(id) = live[slot]
                && let Taken::Done(terminal) = scene.driver.take(id)
            {
                spare.push(terminal.into_buffer());
                live[slot] = None;
            }
        }
    }
    let before_idle = probe::driver_stats(2);
    for _ in 0..idle_turns {
        scene.round();
    }
    let idle = probe::driver_stats(2);
    probe::set_on(false);
    report(
        scene,
        head,
        (hits, span_rounds, probes),
        (&from, &to),
        &stats,
        (&before_idle, &idle),
    );
}

type Turns = ([u64; probe::RB], [u64; probe::RB], u64, u64);

fn report(
    scene: &super::Scene<'_, '_>,
    head: &str,
    (hits, span_rounds, probes): (u64, u64, bool),
    (from, to): (&Sums, &Sums),
    stats: &probe::ClientStats,
    (before_idle, idle): (&Turns, &Turns),
) {
    let per = hits.max(1) as f64;
    println!(
        "HC6 {head} metric=span hits={hits} rounds={span_rounds} rounds_per_hit={:.3} probes={probes}",
        span_rounds as f64 / per
    );
    let mut client = 0_u64;
    for cat in 28..probe::N {
        let ns = to.acc[cat] - from.acc[cat];
        let n = to.cnt[cat] - from.cnt[cat];
        client += if cat == usize::from(probe::CL_LINK) {
            0
        } else {
            ns
        };
        println!(
            "HC6 {head} metric=piece_hit_{} value={:.1} intervals={:.3}",
            probe::NAMES[cat],
            ns as f64 / per,
            n as f64 / per,
        );
    }
    println!(
        "HC6 {head} metric=pieces_sum_per_hit value={:.1}",
        client as f64 / per
    );
    let (n, ns, max, datagrams) = probe::driver_stats(1);
    let turns: u64 = n.iter().sum();
    let own: u64 = ns.iter().sum();
    println!(
        "HC6 {head} metric=driver_turns turns={turns} own_ns={own} own_per_hit={:.1} own_per_turn={:.1} max={max} datagrams={datagrams} datagrams_per_hit={:.3} by_n={n:?} by_ns={ns:?} edges={:?}",
        own as f64 / per,
        own as f64 / turns.max(1) as f64,
        datagrams as f64 / per,
        probe::RB_EDGES,
    );
    let idle_n = idle.0[0] - before_idle.0[0];
    let idle_ns = idle.1[0] - before_idle.1[0];
    println!(
        "HC6 {head} metric=idle_turns turns={idle_n} own_per_turn={:.1}",
        idle_ns as f64 / idle_n.max(1) as f64
    );
    println!(
        "HC6 {head} metric=peaks data_leases={} reserved={} not_free={}",
        stats.peaks[0], stats.peaks[2], stats.peaks[4]
    );
    let counters = scene.driver.counters();
    println!("HC6 {head} metric=fetch {:?}", counters.fetch);
    println!(
        "HC6 {head} metric=counters refusals={:?} late={} failed_polls={} strangers={}",
        counters.refusals, counters.late_results, counters.failed_polls, counters.strangers
    );
}
