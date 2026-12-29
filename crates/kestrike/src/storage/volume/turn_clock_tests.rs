//! The tests count clock reads per turn while fills are in flight.
//!
//! A fill turn reads the serving clock once per deadline pass, once per submitted payload write, and once per publication.
//!
//! Each test keeps [`IN_FLIGHT`] fills active on one simulated volume, mixing fills that submit one payload write with fills that submit three. For each turn, the test checks clock counts against payload writes, publications, and terminal collections.

use std::cell::Cell;
use std::rc::Rc;

use super::super::publish_tests::{PAGE, TRIES, budget, index_config, storage_from};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{BUFFER, Device, ample_io, arena_with, attach_sized};
use super::super::writable_tests::{reserve, wide_config};
use super::authority::ServingClock;
use crate::storage::{IO_UNIT, Storage, WritableFill};

const IN_FLIGHT: usize = 23;
const TURNS: usize = 48;
const ONE_WRITE_BODY: usize = 100;
const THREE_WRITE_BODY: usize = 2 * BUFFER as usize + 1000;

struct Counted(Rc<Cell<u32>>);

impl ServingClock for Counted {
    fn now_us(&self) -> Option<u64> {
        self.0.set(self.0.get() + 1);
        Some(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    /// One `poll_storage` call.
    Whole,
    /// `poll_terminals`, then `poll_storage_prepared`, with a command ending between the two calls.
    Prepared,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Turn {
    first_poll_reads: u32,
    first_poll_applied: bool,
    prepared_poll_reads: u32,
    prepared_poll_applied: bool,
    advance_reads: u32,
    writes_submitted: u64,
    publications: u32,
    platform_samples: usize,
    service_reads: u32,
}

struct Flight<'s, 'a> {
    fill: WritableFill<'s, 'a, TestPlatform>,
    body: usize,
    taken: usize,
}

fn storage() -> Storage<TestPlatform> {
    let (slots, units) = (512, 8192);
    let mut config = wide_config(8, units);
    config.volume = crate::storage::test_volume(units * IO_UNIT, slots);
    config.lease_limit = 2 * (slots + 1);
    let (limits, fills) = ([slots], [IN_FLIGHT + 1]);
    let index = crate::index::IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

fn key(n: u32) -> [u8; 32] {
    let mut key = [0u8; 32];
    key[..4].copy_from_slice(&n.to_be_bytes());
    key[28..].copy_from_slice(&n.wrapping_mul(2_654_435_761).to_be_bytes());
    key
}

fn ended_writes(dev: &Device<'_, '_>) -> u64 {
    let report = dev.volume.report();
    report.writes_done + report.writes_failed
}

fn counted_turns(form: Form) -> Vec<Turn> {
    let storage = storage();
    let buffers = arena_with(4, 4 * IN_FLIGHT as u32 + 8);
    let (volume, control) = attach_sized(&storage, &buffers, 128, BUFFER, 64 << 20)
        .expect("premise: the device holds the volume");
    let mut dev = Device { volume, control };
    let reads = Rc::new(Cell::new(0));
    dev.volume.authority.clock = Box::new(Counted(Rc::clone(&reads)));
    let payload = vec![7u8; THREE_WRITE_BODY];
    let mut flights: Vec<Flight<'_, '_>> = Vec::new();
    let mut out = Vec::with_capacity(64);
    let mut turns = Vec::with_capacity(TURNS);
    let mut next = 0u32;
    for _ in 0..TURNS {
        while flights.len() < IN_FLIGHT {
            next += 1;
            let body = if next.is_multiple_of(2) {
                THREE_WRITE_BODY
            } else {
                ONE_WRITE_BODY
            };
            let fill = reserve(&storage, &key(next), 0, body)
                .expect("premise: the storage holds the fill");
            flights.push(Flight {
                fill,
                body,
                taken: 0,
            });
        }
        let mut turn = Turn::default();
        let samples = storage.platform.samples_taken();
        dev.control.tick(3);
        let (before, ended) = (reads.get(), ended_writes(&dev));
        match form {
            Form::Whole => {
                let report = dev.volume.poll_storage(0, &mut out);
                turn.first_poll_reads = reads.get() - before;
                turn.first_poll_applied = report.terminals > 0;
            }
            Form::Prepared => {
                dev.volume.poll_terminals(0, &out);
                turn.first_poll_reads = reads.get() - before;
                turn.first_poll_applied = ended_writes(&dev) > ended;
                dev.control.tick(1);
                let before = reads.get();
                let report = dev.volume.poll_storage_prepared(0, &mut out);
                turn.prepared_poll_reads = reads.get() - before;
                turn.prepared_poll_applied = report.terminals > 0;
            }
        }
        out.clear();
        let (before, submitted) = (reads.get(), dev.volume.report().writes_submitted);
        let mut at = 0;
        while at < flights.len() {
            let flight = &mut flights[at];
            let progress = flight.fill.progress(&dev.volume);
            assert!(!progress.failed, "premise: no fill fails");
            if progress.is_ready() {
                let flight = flights.remove(at);
                let lease = flight
                    .fill
                    .publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
                    .expect("premise: a ready fill publishes");
                drop(lease);
                turn.publications += 1;
                continue;
            }
            while flight.taken < flight.body {
                let piece = &payload[flight.taken..(flight.taken + 4096).min(flight.body)];
                match flight.fill.receive(&mut dev.volume, piece, &mut ample_io()) {
                    Ok(count) if count == piece.len() => flight.taken += count,
                    Ok(count) => {
                        flight.taken += count;
                        break;
                    }
                    Err(_) => break,
                }
            }
            at += 1;
        }
        turn.advance_reads = reads.get() - before;
        turn.writes_submitted = dev.volume.report().writes_submitted - submitted;
        let before = reads.get();
        let _ = storage.service_fills(crate::index::ShardIndex(0), TRIES, &mut budget());
        let _ = storage.certify(&mut budget());
        let _ = storage.service(&mut budget());
        turn.service_reads = reads.get() - before;
        turn.platform_samples = storage.platform.samples_taken() - samples;
        turns.push(turn);
    }
    drop(flights);
    dev.volume.close();
    turns
}

fn holds_the_count(form: Form) {
    let turns = counted_turns(form);
    for (at, turn) in turns.iter().enumerate() {
        assert_eq!(
            turn.first_poll_reads,
            1 + u32::from(turn.first_poll_applied),
            "turn {at} of {form:?}: one read in the first deadline pass and one in the pass after terminal collection: {turn:?}"
        );
        assert_eq!(
            turn.prepared_poll_reads,
            u32::from(turn.prepared_poll_applied),
            "turn {at} of {form:?}: the prepared poll reads once, after it collected a terminal: {turn:?}"
        );
        assert_eq!(
            u64::from(turn.advance_reads),
            turn.writes_submitted + u64::from(turn.publications),
            "turn {at} of {form:?}: one read for each payload write and one for each publication: {turn:?}"
        );
        assert_eq!(
            turn.platform_samples,
            2 * turn.publications as usize,
            "turn {at} of {form:?}: two platform samples for each publication: {turn:?}"
        );
        assert_eq!(
            turn.service_reads, 0,
            "turn {at} of {form:?}: the service steps read no clock: {turn:?}"
        );
    }
    let publications: u32 = turns.iter().map(|turn| turn.publications).sum();
    let writes: u64 = turns.iter().map(|turn| turn.writes_submitted).sum();
    assert!(
        publications >= 24 && writes >= 2 * u64::from(publications),
        "premise: the turns publish fills of one write and of three: {publications} publications, {writes} writes"
    );
    assert!(
        turns.iter().any(|turn| turn.first_poll_applied)
            && turns.iter().any(|turn| !turn.first_poll_applied),
        "premise: some first polls apply a terminal and some find none"
    );
    if form == Form::Prepared {
        assert!(
            turns.iter().any(|turn| turn.prepared_poll_applied)
                && turns.iter().any(|turn| !turn.prepared_poll_applied),
            "premise: some prepared polls apply a terminal and some find none"
        );
    }
}

#[test]
fn a_whole_turn_of_fills_reads_the_clocks_once_for_each_pass_write_and_publication() {
    holds_the_count(Form::Whole);
}

#[test]
fn a_prepared_turn_of_fills_reads_the_clocks_once_for_each_pass_write_and_publication() {
    holds_the_count(Form::Prepared);
}
