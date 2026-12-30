//! These tests measure how a volume full of small residents handles larger uploads.

use std::sync::atomic::Ordering;

use super::{
    Exit, LAB, LARGEST, LIMITS, PUTS, Role, Round, SLOTS, SOURCES, Status, Stepping, Upload,
    UploadOutcome, Volume, WINDOW, configured, holding_mib, numbered, on_threads, planned, put_for,
    shard_commits, tenure_under, turning_key,
};
use crate::host::config::Config;
use crate::host::serve::loop_tests::ROUND_US;
use crate::net::owner_tests::OWNER;
use crate::storage::seeded::SplitMix64;
use crate::storage::{IO_UNIT, WorkBudget};

const SECOND: u64 = 1_000_000 / ROUND_US;

const EACH: usize = 16;

const REST: u64 = 2_000;

#[derive(Clone, Copy)]
struct Full {
    keys: u64,
    units: u64,
    resident: usize,
    read: u64,
    store_us: u64,
    sources: u32,
}

#[derive(Debug, Clone, Copy)]
struct Stands {
    slots: usize,
    members: usize,
    evicted: u64,
    free_units: u64,
    low_units: u64,
}

impl Full {
    fn serves(
        &self,
        script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>, u64, &Volume) -> bool,
    ) -> Stands {
        let sized = |volume_bytes| Config {
            endpoint: OWNER.endpoint,
            volume_bytes,
            keys_max: self.keys,
            volume_iops: Some(16_000),
            volume_bytes_per_sec: Some(4_000 << 20),
            ..configured()
        };
        let prefix = planned(&sized(8 << 30)).expect("the keys plan");
        let config = sized((prefix.layout().units + self.units) * IO_UNIT as u64);
        let plan = planned(&config).expect("the configuration plans");
        let volume = Volume::fresh(&plan, config.volume_bytes);
        LIMITS.set(Some(config.limits));
        SLOTS.set(Some(EACH as u32));
        SOURCES.set(Some(self.sources));
        WINDOW.set(Some(4));
        let (mut laid, mut open, mut stands) = (0, 0_u64, None);
        let owner = &mut |round: &mut Round<'_, '_>| {
            if laid == 0 {
                laid = self.lay(round);
                return;
            }
            if round.storage.with_suffix(|log| log.is_open()) != Ok(true) {
                return;
            }
            open += 1;
            volume.blank_behind(&plan.layout(), round.now);
            let Some(since) = open.checked_sub(REST) else {
                return;
            };
            stands.get_or_insert_with(|| {
                let domain = round.storage.domain_report().expect("the domain reads");
                Stands {
                    slots: plan.storage.volume().slot_count,
                    members: domain.members,
                    evicted: round.storage.maintain_totals().evicted,
                    free_units: domain.free_units,
                    low_units: domain.low_units,
                }
            });
            if script(round, since, &volume) {
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let stepping = Stepping {
            store_us: self.store_us,
            ..LAB
        };
        let (fresh, serving) = ((Role::Fresh, &volume), (2, Some(stepping)));
        let (exit, _) = tenure_under(&plan, config.volume_bytes, fresh, serving, owner);
        LIMITS.set(None);
        SLOTS.set(None);
        SOURCES.set(None);
        WINDOW.set(None);
        assert_eq!(exit, Exit::Stopped);
        let stands = stands.expect("the journal opened");
        assert!(
            stands.evicted > 0 && stands.free_units <= 2 * stands.low_units,
            "premise: the volume is full: {stands:?}"
        );
        stands
    }

    fn lay(&self, round: &Round<'_, '_>) -> u64 {
        let work = || WorkBudget::new(1 << 16);
        let mut laid = 0;
        while let Ok(claim) = (round.storage).reserve(Some(0), Some(self.resident), &mut work()) {
            let Ok(bound) = claim.complete(numbered(laid), u64::MAX, &mut work()) else {
                panic!("resident {laid} binds");
            };
            assert!(bound.publish(4, &mut work()).is_ok(), "resident {laid}");
            laid += 1;
        }
        let mut reader = round.storage.register().expect("a second reader");
        let mut stream = SplitMix64::new(14);
        for n in (0..laid).filter(|_| stream.below(100) < self.read) {
            let read = reader.lookup(&numbered(n), 4, &mut work());
            assert!(read.is_ok(), "resident {n} is read");
        }
        laid
    }
}

struct Lanes {
    uploads: Vec<(Upload, Option<(u32, usize)>)>,
    opened: u32,
    body: Vec<u8>,
}

impl Lanes {
    fn new() -> Self {
        Self {
            uploads: vec![(None, None); 2 * EACH],
            opened: 0,
            body: vec![0x5A; LARGEST],
        }
    }

    fn open(&self) -> usize {
        (self.uploads.iter())
            .filter(|(_, named)| named.is_some())
            .count()
    }

    fn round(
        &mut self,
        round: &mut Round<'_, '_>,
        offer: impl Fn(u32) -> Option<usize>,
        mut ended: impl FnMut(usize, UploadOutcome),
    ) {
        let lanes = self.uploads.len();
        let first = (round.now / ROUND_US) as usize;
        for turn in 0..lanes {
            let at = (first + turn) % lanes;
            let (upload, named) = &mut self.uploads[at];
            if named.is_none() {
                *named = offer(self.opened).map(|bytes| (self.opened, bytes));
                self.opened += u32::from(named.is_some());
            }
            let Some((key, bytes)) = *named else {
                continue;
            };
            let client = &mut round.clients[at % 2];
            let (key, body) = ((turning_key(key), 0), (&self.body[..bytes], 3_600_000));
            if let Some(outcome) = put_for(client, upload, key, body, round.now).0 {
                *named = None;
                ended(bytes, outcome);
            }
        }
    }
}

#[derive(Debug, Default)]
struct Turned {
    ended: [(u64, u64, u64); 4],
    waited: u32,
    steps: u64,
    evicted: u64,
    evicted_units: u64,
}

fn turned<const N: usize>(full: &Full, ahead: u64, sizes: &[usize]) -> (Stands, [Turned; N]) {
    let mut lanes = Lanes::new();
    let (mut seconds, mut at) = (std::array::from_fn(|_| Turned::default()), (0, 0, 0));
    let stands = full.serves(&mut |round, since, volume| {
        let behind = since.checked_sub(ahead);
        let second = behind.map(|behind| (behind / SECOND) as usize);
        if behind.is_some_and(|behind| behind.is_multiple_of(SECOND)) {
            let totals = round.storage.maintain_totals();
            let read = (shard_commits(volume), totals.evicted, totals.evicted_units);
            if let Some(ended) = second.and_then(|second| second.checked_sub(1)) {
                let ended: &mut Turned = &mut seconds[ended];
                ended.steps = read.0 - at.0;
                ended.evicted = read.1 - at.1;
                ended.evicted_units = read.2 - at.2;
            }
            at = read;
        }
        if second == Some(N) {
            return true;
        }
        let offer = |key: u32| {
            Some(match second {
                None => full.resident,
                Some(_) => sizes[key as usize % sizes.len()],
            })
        };
        let mut second = second.map(|second| &mut seconds[second]);
        if let Some(second) = &mut second {
            second.waited = (second.waited).max(PUTS.get().map_or(0, |puts| puts.run_waiters));
        }
        lanes.round(round, offer, |bytes, outcome| {
            let size = sizes.iter().position(|size| *size == bytes);
            if let Some((second, size)) = second.as_deref_mut().zip(size) {
                let (published, refused, otherwise) = &mut second.ended[size];
                *match outcome {
                    UploadOutcome::Published => published,
                    UploadOutcome::Failed(Status::StoragePressure) => refused,
                    _ => otherwise,
                } += 1;
            }
        });
        false
    });
    (stands, seconds)
}

const ONE_UNIT: Full = Full {
    keys: 150_000,
    units: 99_344,
    resident: 1_000,
    read: 33,
    store_us: 20_000,
    sources: 6,
};

#[test]
fn the_first_second_of_large_puts_at_a_store_of_20_milliseconds_publishes_two_thirds_of_that_at_one_that_answers_at_once()
 {
    let [at_once, slow] = on_threads([0, 20_000], |store_us| {
        let _memory = holding_mib(230);
        turned::<1>(
            &Full {
                store_us,
                ..ONE_UNIT
            },
            0,
            &[LARGEST],
        )
    });
    let stated = format!("at once {at_once:?}; at 20 ms {slow:?}");
    println!("{stated}");
    let (at_once, slow) = (&at_once.1[0], &slow.1[0]);
    assert_eq!(
        slow.waited, 22,
        "premise: an upload waits for its run in each of the plan's large places: {stated}"
    );
    assert!(
        (1..=50).contains(&slow.steps) && at_once.steps > 50,
        "premise: a second holds 50 calls of 20 ms: {stated}"
    );
    assert!(3 * slow.ended[0].0 >= 2 * at_once.ended[0].0, "{stated}");
}

/// The largest body occupies `RUN` units, so one span can yield at most `RUN` one-unit residents per put.
const RUN: u64 = 63;

const QUIET: usize = 5;

const BURST: std::ops::Range<u64> = SECOND..SECOND + SECOND / 2;

#[test]
fn one_large_put_evicts_what_one_span_holds_and_the_quiet_seconds_behind_a_burst_evict_nothing_further()
 {
    let full = Full {
        read: 66,
        ..ONE_UNIT
    };
    let mut lanes = Lanes::new();
    let (mut evicted, mut alone, mut burst) = (0, 0, 0);
    let (mut waits, mut published, mut waited) = (0, 0_u64, 0);
    let mut ends = Vec::new();
    let (mut quiet, mut lacks, mut stretch) = (None, 0, Vec::new());
    let mut steps = 0;
    let stands = full.serves(&mut |round, since, volume| {
        if since == BURST.start {
            steps = shard_commits(volume);
        } else if since == BURST.end {
            steps = shard_commits(volume) - steps;
        }
        let units = round.storage.maintain_totals().evicted_units;
        let puts = PUTS.get().expect("the owner reported its PUTs");
        if since == 0 {
            (evicted, waits) = (units, puts.run_waits);
        }
        if since == SECOND {
            (alone, evicted) = (units - evicted, units);
            waits = puts.run_waits - waits;
        }
        if since > BURST.end && lanes.open() == 0 && quiet.is_none() {
            quiet = Some(since);
            (burst, evicted) = (units - evicted, units);
            let domain = round.storage.domain_report().expect("the domain reads");
            let counted = domain.free_units + domain.in_flight_units;
            lacks = domain.low_units.saturating_sub(counted);
        }
        if let Some(quiet) = quiet {
            let behind = since - quiet;
            if behind > 0 && behind.is_multiple_of(SECOND) {
                stretch.push(units - evicted);
                evicted = units;
            }
            return stretch.len() == QUIET;
        }
        waited = waited.max(puts.run_waiters);
        let offer = |key: u32| {
            let opens = match since {
                0 => key == 0,
                _ => BURST.contains(&since),
            };
            opens.then_some(LARGEST)
        };
        lanes.round(round, offer, |_, outcome| match outcome {
            UploadOutcome::Published => published += 1,
            UploadOutcome::Failed(Status::RequestPressure | Status::StoragePressure) => {
                ends.push(outcome);
            }
            other => panic!("an upload ended {other:?}"),
        });
        false
    });
    let stated = format!(
        "{stands:?}: {alone} units for the upload alone in {waits} waits; {burst} units for {published} uploads beside \
         {} refused, {waited} waiting at the most, in {steps} steps; the marks lacked {lacks} at the last end, and the \
         quiet seconds took {stretch:?}",
        ends.len()
    );
    println!("{stated}");
    assert!(
        waits > 0 && waited == 22 && published >= 300,
        "premise: the upload alone waits for its run, and so does one in each large place of the burst: {stated}"
    );
    assert!(
        (1..=(BURST.end - BURST.start) * ROUND_US / full.store_us).contains(&steps),
        "premise: the burst holds no more steps than calls of 20 ms: {stated}"
    );
    assert!((1..=RUN).contains(&alone), "{stated}");
    assert!(stretch[0] <= lacks + 22 * RUN, "{stated}");
    assert_eq!(stretch[1..], [0; QUIET - 1], "{stated}");
}

const FOUR_SIZES: [usize; 4] = [8_076, 8_192, 15_743, 241_011];

const SMALL: Full = Full {
    keys: 270_000,
    units: 550_000,
    resident: 8_076,
    read: 66,
    store_us: 4_000,
    sources: 64,
};

fn refuses_at_most_one_in_a_hundred(full: &Full, sizes: &[usize]) {
    let (stands, seconds) = turned::<2>(full, SECOND / 5, sizes);
    let stated = format!("{stands:?}, second by second: {seconds:?}");
    println!("{stated}");
    assert!(
        stands.slots >= 262_144 && stands.members >= 250_000,
        "premise: {stated}"
    );
    for second in &seconds {
        assert!(
            second.waited >= 16,
            "premise: half of the uploads wait for a run at once: {stated}"
        );
        assert!(
            (1..=1_000_000 / full.store_us).contains(&second.steps),
            "premise: a second holds no more steps than calls of {} us: {stated}",
            full.store_us
        );
        for (published, refused, otherwise) in &second.ended[..sizes.len()] {
            let refused = refused + otherwise;
            assert!(
                *published >= 1_000 && 100 * refused <= published + refused,
                "{stated}"
            );
        }
    }
}

#[test]
fn a_volume_of_262_144_slots_full_of_small_objects_and_turned_to_four_sizes_refuses_at_most_one_put_in_a_hundred()
 {
    let _memory = holding_mib(470);
    refuses_at_most_one_in_a_hundred(&SMALL, &FOUR_SIZES);
}

#[test]
fn a_volume_of_262_144_slots_full_of_small_objects_and_turned_to_bodies_of_15_743_bytes_refuses_at_most_one_put_in_a_hundred()
 {
    let _memory = holding_mib(350);
    refuses_at_most_one_in_a_hundred(&SMALL, &[15_743]);
}

#[test]
fn a_volume_of_262_144_slots_full_of_objects_of_20_000_bytes_and_turned_to_four_sizes_refuses_at_most_one_put_in_a_hundred()
 {
    let _memory = holding_mib(440);
    let full = Full {
        units: 1_370_000,
        resident: 20_000,
        ..SMALL
    };
    refuses_at_most_one_in_a_hundred(&full, &FOUR_SIZES);
}
