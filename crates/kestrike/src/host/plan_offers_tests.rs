//! Clients that offer each refused large upload again at once share the owner's large PUT places with the uploads
//! that hold them.

use std::sync::atomic::Ordering;

use super::{
    CLASSED_KEYS, Classed, DeviceKind, LAB, LARGEST, ROUND_US, Role, Round, SLOTS, SOURCES,
    UPLOAD_RESENDS, Upload, classed, hdd_facts, put_for, single_reach_served, turning_key,
};
use crate::host::Exit;
use crate::net::link::LinkEnd;
use crate::net::{Client, Status, UploadOutcome};
use crate::storage::CacheVersion;

/// One second of rounds.
const SECOND: u64 = 1_000_000 / ROUND_US;

#[derive(Debug, Default, Clone)]
struct Offered {
    /// The large objects published in each whole second behind the first.
    published: Vec<u64>,
    /// The offers refused `RequestPressure`.
    refused: u64,
}

/// Two clients of an `hdd` owner, which holds 32 large PUT places, keep `each` uploads of the largest body in flight
/// each for `seconds` seconds. An upload that ends takes a new key, and one refused `RequestPressure` offers its key
/// again `rest_us` microseconds behind the refusal.
fn offered(each: usize, rest_us: u64, seconds: u64) -> Offered {
    let (_, config, plan, volume) = classed(Classed::Hdd, CLASSED_KEYS);
    let shaped = plan.shaped();
    assert_eq!(shaped.puts, 32, "premise: the large places");
    SLOTS.set(Some(each as u32));
    SOURCES.set(Some(16 * each as u32));
    let object = vec![0x5A_u8; LARGEST];
    let mut lanes: Vec<(Upload, Option<u32>, u64)> = vec![(None, None, 0); 2 * each];
    let (mut rounds, mut next, mut from) = (0_u64, 0_u32, None::<u64>);
    let (mut seen, mut current) = (Offered::default(), 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if round.storage.with_suffix(|log| log.is_open()) != Ok(true) {
            assert!(rounds < 20 * SECOND, "the suffix never opened");
            return;
        }
        let from = *from.get_or_insert(rounds);
        volume.blank_behind(&plan.layout(), round.now);
        if rounds > from && (rounds - from).is_multiple_of(SECOND) {
            seen.published.push(std::mem::take(&mut current));
            if seen.published.len() as u64 == seconds {
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
        }
        for (at, (upload, key, due_us)) in lanes.iter_mut().enumerate() {
            let client = &mut round.clients[at / each];
            while round.now >= *due_us {
                let name = *key.get_or_insert_with(|| {
                    next += 1;
                    next
                });
                let named = (turning_key(name), 0);
                let body = (&object[..], 3_600_000);
                match put_for(client, upload, named, body, round.now).0 {
                    None => break,
                    Some(UploadOutcome::Failed(Status::RequestPressure)) => {
                        seen.refused += 1;
                        *due_us = round.now + rest_us;
                    }
                    Some(end) => {
                        *key = None;
                        current += u64::from(end == UploadOutcome::Published);
                    }
                }
            }
        }
    };
    let bytes = config.volume_bytes;
    let exit = single_reach_served(
        (DeviceKind::Hdd, hdd_facts(bytes)),
        &plan,
        bytes,
        (Role::Fresh, &volume),
        (2, Some(LAB)),
        script,
    );
    SLOTS.set(None);
    SOURCES.set(None);
    assert_eq!(exit, Exit::Stopped);
    seen
}

#[test]
fn an_owner_whose_large_places_are_held_publishes_1_000_a_second_beside_offers_repeated_at_once() {
    super::on_threads([32, 64, 132], |each| {
        let _memory = super::holding_mib(470);
        let seen = offered(each, 0, 1);
        assert!(
            seen.published.iter().all(|published| *published >= 1_000),
            "two clients of {each} uploads each: {:?} published, {} refused",
            seen.published,
            seen.refused
        );
    });
}

/// One client holds its 16 large places with uploads of the largest body and offers a 17th with `deadline_us`
/// microseconds to its deadline. Its frames are sent again `resends` times, 3 ms apart. The device answers no write until `silent_us` microseconds behind the 17th's BEGIN.
/// Returns the 17th's end and the microseconds from its BEGIN to it.
fn one_offer_above_the_places(
    silent_us: u64,
    deadline_us: u64,
    resends: u32,
) -> (UploadOutcome, u64) {
    let (_, config, plan, volume) = classed(Classed::Hdd, CLASSED_KEYS);
    let put = plan.owner.put;
    assert_eq!(
        (put.peer_puts - put.peer_small_puts, put.run_wait_us),
        (HELD as u32, 60_000),
        "premise: the client's large places and the wait for a run"
    );
    SLOTS.set(Some(HELD as u32 + 1));
    UPLOAD_RESENDS.set(resends);
    SOURCES.set(Some(16 * (HELD as u32 + 1)));
    let object = vec![0x5A_u8; LARGEST];
    let mut held: Vec<(Upload, bool)> = vec![(None, false); HELD];
    let (mut last, mut began, mut seen) = (None, None::<u64>, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        let silent = began.is_none_or(|began| round.now < began + silent_us);
        round.pace.set(if silent && seen.is_none() {
            u64::MAX
        } else {
            1
        });
        let client = &mut round.clients[0];
        hold(client, &mut held, &object, round.now);
        if seen.is_some() || (began.is_none() && !held.iter().all(|(upload, _)| whole(upload))) {
            return;
        }
        let named = (turning_key(HELD as u32), 0);
        if began.is_none() {
            let id = client.put(named.0, CacheVersion(0), round.now, deadline_us);
            last = Some((id.expect("a free slot"), false, 0));
        }
        let began = *began.get_or_insert(round.now);
        if let Some(end) = put_for(client, &mut last, named, (&object, 60_000), round.now).0 {
            seen = Some((end, round.now - began));
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let bytes = config.volume_bytes;
    let device = (DeviceKind::Hdd, hdd_facts(bytes));
    let fresh = (Role::Fresh, &volume);
    let exit = single_reach_served(device, &plan, bytes, fresh, (2, None), script);
    UPLOAD_RESENDS.set(20);
    SLOTS.set(None);
    SOURCES.set(None);
    assert_eq!(exit, Exit::Stopped);
    seen.expect("the 17th upload ended")
}

/// The large PUT places of one client of the `hdd` owner.
const HELD: usize = 16;

/// Whether the largest body is supplied whole. An owner that lends no fragment cuts a body of 253,888 bytes at
/// fragments of 8,192: 30 whole ones, which are 245,760 bytes, and one of the 8,128 that are left. The tenure's view
/// leaves 16 packets in reserve where the plan leaves 600, so its data packets say nothing of a planned owner's
/// lending: the cases behind this hold the order of the offers.
fn whole(upload: &Upload) -> bool {
    const FRAGMENTS: u32 = 31;
    const { assert!(LARGEST == 30 * 8_192 + 8_128) };
    matches!(upload, Some((_, true, FRAGMENTS)))
}

/// Advances each of `held`, one upload of `object` a key, until it ends.
fn hold<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    held: &mut [(Upload, bool)],
    object: &[u8],
    now: u64,
) {
    for (at, (upload, ended)) in held.iter_mut().enumerate() {
        let named = (turning_key(at as u32), 0);
        if !*ended {
            *ended = put_for(client, upload, named, (object, 60_000), now)
                .0
                .is_some();
        }
    }
}

#[test]
fn an_offer_above_the_large_places_is_published_where_a_place_comes_free_within_30_ms() {
    let (end, _) = one_offer_above_the_places(10_000, 2_000_000, 20);
    assert_eq!(end, UploadOutcome::Published);
}

/// The client sends each PREPARE again 3 times, 3 ms apart, so an owner that answers none of them ends the upload `Unknown` 12 ms behind the first. The place comes free no sooner than 20 ms behind the BEGIN. By hand: the owner holds the upload and says so at each resend, so the client waits for the place and the upload is published.
#[test]
fn a_client_of_three_resends_waits_past_them_for_a_place_of_its_class() {
    let (end, after_us) = one_offer_above_the_places(20_000, 2_000_000, 3);
    assert_eq!(
        end,
        UploadOutcome::Published,
        "ended {after_us} us behind its BEGIN"
    );
    assert!(
        after_us >= 20_000,
        "premise: published {after_us} us behind its BEGIN"
    );
}

#[test]
fn an_offer_above_the_large_places_is_refused_30_ms_behind_its_begin_or_30_ms_ahead_of_its_deadline()
 {
    for (deadline_us, hold_us) in [(2_000_000, 30_000), (40_000, 10_000), (20_000, 0)] {
        let (end, after_us) = one_offer_above_the_places(200_000, deadline_us, 20);
        assert_eq!(
            end,
            UploadOutcome::Failed(Status::RequestPressure),
            "a deadline of {deadline_us} us"
        );
        let resend_us = 3_000;
        assert!(
            (hold_us..=hold_us + resend_us + 1_000).contains(&after_us),
            "a deadline of {deadline_us} us: refused {after_us} us behind its BEGIN"
        );
    }
}

#[test]
fn large_offers_that_wait_leave_a_client_s_small_puts_their_places() {
    const LARGE: usize = HELD + 32;
    let (_, config, plan, volume) = classed(Classed::Hdd, CLASSED_KEYS);
    let put = plan.owner.put;
    assert_eq!(put.peer_puts - put.peer_small_puts, HELD as u32, "premise");
    let offered_small = put.peer_puts as usize + 4 - LARGE;
    SLOTS.set(Some((LARGE + offered_small) as u32));
    SOURCES.set(Some(1_024));
    let (object, little) = (vec![0x5A_u8; LARGEST], vec![0x5A_u8; 1_000]);
    let mut large: Vec<(Upload, bool)> = vec![(None, false); LARGE];
    let mut small: Vec<(Upload, Option<UploadOutcome>)> = vec![(None, None); offered_small];
    let (mut offered, mut admitted) = (None::<u64>, None::<usize>);
    let script = &mut |round: &mut Round<'_, '_>| {
        let client = &mut round.clients[0];
        let held = large.iter().filter(|(upload, _)| whole(upload)).count();
        hold(client, &mut large, &object, round.now);
        if offered.is_none() && held == HELD {
            offered = Some(round.now + 10_000);
        }
        let due = offered.is_some_and(|at| round.now >= at);
        let over = offered.is_some_and(|at| round.now >= at + 10_000);
        round.pace.set(if over { 1 } else { u64::MAX });
        if over && admitted.is_none() {
            let supplied = |upload: &Upload| matches!(upload, Some((_, true, 1)));
            admitted = Some(small.iter().filter(|(upload, _)| supplied(upload)).count());
        }
        for (at, (upload, end)) in small.iter_mut().enumerate() {
            if due && end.is_none() {
                let named = (turning_key((LARGE + at) as u32), 0);
                *end = put_for(client, upload, named, (&little, 60_000), round.now).0;
            }
        }
        if small.iter().all(|(_, end)| end.is_some()) {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let bytes = config.volume_bytes;
    let device = (DeviceKind::Hdd, hdd_facts(bytes));
    let fresh = (Role::Fresh, &volume);
    let exit = single_reach_served(device, &plan, bytes, fresh, (2, None), script);
    SLOTS.set(None);
    SOURCES.set(None);
    assert_eq!(exit, Exit::Stopped);
    let ends: Vec<_> = small.iter().filter_map(|(_, end)| *end).collect();
    assert_eq!(ends, vec![UploadOutcome::Published; offered_small]);
    assert_eq!(
        admitted,
        Some(offered_small),
        "the small PUTs that sent their body while the device was silent"
    );
}
