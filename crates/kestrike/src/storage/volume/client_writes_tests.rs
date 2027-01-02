use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::budget::WorkBudget;
use super::super::device::sim::{Fault, QuiesceMode, Unwind};
use super::super::device::{PoolKind, RefusalReason, SubmitRefusal};
use super::super::layout::IO_UNIT;
use super::super::seeded::SplitMix64;
use super::ClientWrites;
use super::volume_tests::{
    ATTEMPT, ATTEMPT_SERIAL, TICK, arena_with, attach, last_submitted, storage_changed,
};

const CLIENTS: u16 = 3;
const TAGS: u16 = 6;

#[derive(Debug, Default)]
struct Met {
    refused: u32,
    failed: u32,
    unwound: u32,
    ended_first: u32,
    tagged_late: u32,
    joined: u64,
    cut_at_a_join: u32,
    cut_by_a_flush: u32,
    most: u32,
    left_at_stop: u32,
}

fn drawn(seed: u64, (join, units): (u32, u32), met: &mut Met) {
    let storage = storage_changed(1, |volume| volume.write_join = join).expect("valid");
    let arena = arena_with(1, 6);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    volume.count_clients(ClientWrites::new(CLIENTS, u32::from(TAGS)));
    let mut rng = SplitMix64::new(seed);
    let mut out = Vec::with_capacity(8);
    let mut sets = Vec::new();
    let mut free: Vec<u16> = (0..TAGS).collect();
    let lose_at = 60 + rng.below(60);
    for step in 0..160 {
        match rng.below(6) {
            0 | 1 if !free.is_empty() && !volume.is_lost() => {
                let _ = storage.service(&mut WorkBudget::new(1 << 10));
                crate::storage::owner_fixture::attach_again(&storage);
                let body = units as usize * IO_UNIT - 1_024;
                if let Ok(reservation) =
                    storage.reserve(Some(0), Some(body), &mut WorkBudget::new(64))
                {
                    let locator = reservation.locator();
                    assert_eq!(locator.len_units(), units, "premise: the set's units");
                    let set = volume
                        .begin_fill(reservation.id(), locator, units, &ATTEMPT, ATTEMPT_SERIAL)
                        .expect("a set");
                    let tag = free.swap_remove(rng.below(free.len() as u64) as usize);
                    let client = rng.below(u64::from(CLIENTS)) as u16;
                    volume.tag_client(tag, client);
                    let tagged = rng.below(2) == 0 && volume.tag_write(set, tag);
                    sets.push((Some(reservation), set, (tag, client, tagged), 0));
                }
            }
            2 | 3 if !sets.is_empty() => {
                let at = rng.below(sets.len() as u64) as usize;
                let (reservation, set, (tag, _, tagged), sent) = &mut sets[at];
                if reservation.is_some()
                    && *sent < units
                    && let Ok(buffer) = arena.acquire(PoolKind::ReceiveWrite)
                {
                    if step >= lose_at && !volume.is_lost() {
                        control.unwind_next(Some(Unwind::Submit));
                    } else if rng.below(4) == 0 {
                        let reason = RefusalReason::QueueFull;
                        let _ = control.try_refuse_next(SubmitRefusal { reason, code: None });
                    }
                    let write = AssertUnwindSafe(|| volume.write_at(*set, buffer, *sent));
                    let result = catch_unwind(write);
                    control.unwind_next(None);
                    met.unwound += u32::from(result.is_err());
                    met.refused += u32::from(matches!(result, Ok(Err(_))));
                    *sent = volume.write_progress(*set).expect("live").submitted_units;
                    met.cut_at_a_join += u32::from(volume.write_outstanding(*set) == Some(2));
                    if !*tagged {
                        met.tagged_late += volume.write_outstanding(*set).expect("live");
                        *tagged = volume.tag_write(*set, *tag);
                    }
                }
            }
            4 if !sets.is_empty() => {
                let at = rng.below(sets.len() as u64) as usize;
                let (reservation, set, ..) = &mut sets[at];
                if reservation.is_some() && volume.write_outstanding(*set) == Some(0) {
                    met.ended_first += 1;
                    volume.end_fill(*set);
                    *reservation = None;
                }
            }
            _ => {
                if control.outstanding() > 0 && rng.below(4) == 0 {
                    let fault = Fault::TornWrite { sectors: 3 };
                    let token = last_submitted(&control);
                    met.failed += u32::from(control.try_fault(token, fault).is_ok());
                }
                control.tick(1 + rng.below(3) as u32);
                if step >= lose_at && !volume.is_lost() {
                    control.unwind_next(Some(Unwind::Submit));
                } else if rng.below(4) == 0 {
                    let reason = RefusalReason::QueueFull;
                    let _ = control.try_refuse_next(SubmitRefusal { reason, code: None });
                }
                let before = sets
                    .iter()
                    .map(|(_, set, ..)| volume.write_outstanding(*set));
                let before: Vec<_> = before.collect();
                let poll = AssertUnwindSafe(|| volume.poll_storage(step, &mut out));
                met.unwound += u32::from(catch_unwind(poll).is_err());
                for ((_, set, ..), before) in sets.iter().zip(before) {
                    met.cut_by_a_flush += u32::from(volume.write_outstanding(*set) > before);
                }
                control.unwind_next(None);
                out.clear();
            }
        }
        let mut held = [0; CLIENTS as usize];
        for (_, set, (_, client, tagged), _) in &sets {
            if *tagged {
                held[usize::from(*client)] += volume.write_outstanding(*set).unwrap_or(0);
            }
        }
        for client in 0..CLIENTS {
            assert_eq!(
                volume.writes_of(client),
                held[usize::from(client)],
                "seed {seed}, join {join}, step {step}: client {client}"
            );
        }
        volume.assert_writes_counted();
        met.most = met.most.max(held.iter().sum());
        sets.retain(|(reservation, _, (tag, ..), _)| {
            if reservation.is_none() {
                free.push(*tag);
            }
            reservation.is_some()
        });
    }
    met.joined += volume.joined_segments();
    met.left_at_stop += (0..CLIENTS)
        .map(|client| volume.writes_of(client))
        .sum::<u32>();
    control.set_quiesce(QuiesceMode::Reset);
    let _ = volume.close();
    for step in 160..176 {
        volume.poll_storage(step, &mut out);
        out.clear();
    }
    for client in 0..CLIENTS {
        assert_eq!(
            volume.writes_of(client),
            0,
            "seed {seed}, join {join}: client {client} behind the proven stop"
        );
    }
    drop(out);
    assert!(volume.release().is_ok(), "a stopped volume releases");
}

/// The commands of the sets that no upload has named count for no client over a table of 65,536 slots, whose last slot has the number that marks such a set. One command stands out as the count is installed, as where an owner starts over a volume that writes, and one follows it. An entry for the last slot charges the first client with the second command. The number ahead of the last has an entry, so a set of that number is charged to its client.
#[test]
fn a_set_that_no_upload_named_is_charged_to_no_client_over_a_table_of_65_536_slots() {
    let storage = storage_changed(1, |_| ()).expect("valid");
    let arena = arena_with(1, 6);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = [true, false].map(|counted_behind| {
        let reservation =
            (storage.reserve(Some(0), Some(IO_UNIT - 1_024), &mut WorkBudget::new(64)))
                .expect("a volume with room");
        let (id, locator) = (reservation.id(), reservation.locator());
        let set = volume
            .begin_fill(id, locator, 1, &ATTEMPT, ATTEMPT_SERIAL)
            .expect("a set");
        let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("a buffer");
        volume.write_at(set, buffer, 0).expect("a write command");
        assert_eq!(volume.write_outstanding(set), Some(1), "premise");
        if counted_behind {
            volume.count_clients(ClientWrites::new(2, 1 << 16));
        }
        assert_eq!([0, 1].map(|client| volume.writes_of(client)), [0; 2]);
        assert_eq!(volume.uploads_writing(), 0, "no upload named a set");
        (reservation, set)
    });
    assert_eq!(ClientWrites::bytes(2, 1 << 16), 2 * 65_535 + 2 * 4);
    volume.tag_client(65_534, 1);
    assert!(volume.tag_write(sets[1].1, 65_534));
    assert_eq!([0, 1].map(|client| volume.writes_of(client)), [0, 1]);
    assert_eq!(volume.uploads_writing(), 1);
    control.set_quiesce(QuiesceMode::Reset);
    let _ = volume.close();
    let mut out = Vec::with_capacity(8);
    volume.poll_storage(0, &mut out);
    for (_, set) in &sets {
        assert_eq!(volume.write_outstanding(*set), Some(0), "premise");
    }
    assert_eq!([0, 1].map(|client| volume.writes_of(client)), [0; 2]);
    assert_eq!(volume.uploads_writing(), 0);
    drop(out);
    assert!(volume.release().is_ok(), "a stopped volume releases");
}

#[test]
fn a_client_s_count_is_the_sum_of_its_sets_through_refusals_failures_and_a_lost_device() {
    for (join, units) in [(0, 4), (16_384, 2), (16_384, 3)] {
        let mut met = Met::default();
        for seed in 0..60 {
            drawn(seed, (join, units), &mut met);
        }
        assert!(
            met.failed > 0
                && met.unwound > 0
                && met.ended_first > 0
                && met.tagged_late > 0
                && met.left_at_stop > 0
                && met.most > 2
                && match (join, units) {
                    (0, _) => met.refused > 0,
                    (_, 3) => met.cut_at_a_join > 0 && met.cut_by_a_flush > 0,
                    _ => met.joined > 0,
                },
            "premise, join {join}, {units} units: {met:?}"
        );
    }
}
