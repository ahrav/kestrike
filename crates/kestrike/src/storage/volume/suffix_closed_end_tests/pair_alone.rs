//! What later loads do with an evicted and a replaced entry whose removals stand at a closed end, where no coverage
//! holds the entries and one load left them out by their stored pair.
//!
//! The cases hold the code to one sentence of `docs/durability-guarantees.md`, in the row "The unflushed tail of a
//! suffix": "An evicted or replaced entry whose removal stands at or above the end and that no coverage excludes is
//! omitted by its pair alone: a load omits it where the pair's deadline lies at or below the earliest bound of the
//! load's reading, less one second on a stepped scale, and a later load whose bound so taken lies below that deadline
//! restores it as a member that reads expired and holds its units."
//!
//! In each history the owner's checkpoint names [`EVICTED`] and [`REPLACED`], and the block at [`END`] holds the
//! eviction's REMOVE and the REPLACE. The owner is lost with that block unwritten. The next start omits both entries
//! under a reading whose bound, so taken, is their deadline, and records a suffix, which closes the owner's at `END`.
//! The block lands behind that start, so it stands whole at the closed end at every later load.

use super::*;
use crate::storage::portable::scripted::{ScriptedClock, TEST_EARLIEST};
use crate::storage::portable::{ClockScale, PhysicalClock};
use crate::storage::publication_tests::reserved;
use crate::storage::recovery::capture_tests::{drain, finish};
use crate::storage::recovery::delta::{Cause, identity_of};
use crate::storage::volume_fixture::{TICK, attach_under_clock, bootstrap};
use crate::storage::warm_sim::{attach_successor_with, checkpointed, placed, storage_changed};

const SECOND: i64 = 1_000_000_000;
/// The width of every reading. Each later reading's latest bound lies at or past the deadline, as that of a trusted
/// clock does behind a load that omitted the entry.
const WIDTH: u64 = 2_000_000;
/// The two entries whose removals the closed end cuts off.
const OLD: [u8; 2] = [EVICTED, REPLACED];

fn storage_on(scale: ClockScale) -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.clock.scale = scale)
}

fn clock_on(scale: ClockScale, earliest: u64) -> Box<dyn PhysicalClock> {
    let (clock, script) = ScriptedClock::on(scale);
    script.trusted(earliest, earliest + WIDTH);
    clock
}

fn publishes<'s, D: Disk>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut Volume<'s, '_, TestPlatform, D>,
    control: &SimControl,
    (n, content): (u8, Vec<u8>),
) {
    let key = object_key(n);
    let (_, filled) = fill_beside(storage, volume, control, &key, (&key, &content[4..]));
    assert_eq!(filled, Ok(()), "premise: object {n} is published");
}

/// The content of object `n`'s later insert, which differs from every earlier one in each byte of its body.
fn later(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n | 0x40; 40][..]].concat()
}

/// Publishes each of [`OLD`] again and lands the two inserts. A fill of another key of the same placement window is
/// reserved ahead of each and never published. It takes the slot and the unit that the old entry names, so the later
/// entry shares its key with the old one, and neither its slot nor its unit.
pub(super) fn refills<'s, D: Disk>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut Volume<'s, '_, TestPlatform, D>,
    control: &SimControl,
) {
    let ahead = OLD.map(|n| {
        let window = placed(storage, n).1;
        let twin = (LATER_FILL + 1..=u8::MAX).find(|twin| placed(storage, *twin).1 == window);
        let twin = object_key(twin.expect("premise: another key of the placement window"));
        reserved(storage, &twin, &[0; 40]).expect("premise: the fill reserves")
    });
    for n in OLD {
        publishes(storage, volume, control, (n, later(n)));
    }
    drop(ahead);
    lands(storage, volume, control);
}

/// What one load does with the entries of [`OLD`].
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// The answer of each key.
    answers: [Answer; 2],
    /// Whether a member stands in each old entry's slot, and whether a member holds its unit.
    holds: [(bool, bool); 2],
    installed: u64,
    /// The entries the load left out by their pair.
    expired: u64,
    /// The entries a later insert superseded.
    superseded: u64,
    /// The payload units that the pool's members hold, without those of omitted entries, which the load keeps back
    /// until the tenure's first journal block may be written.
    units: u64,
}

fn omitted() -> Seen {
    Seen {
        answers: [Answer::Missing, Answer::Missing],
        holds: [(false, false); 2],
        installed: 0,
        expired: 2,
        superseded: 0,
        units: 0,
    }
}

fn held_as_expired() -> Seen {
    let expired = || Answer::Other("Expired".to_string());
    Seen {
        answers: [expired(), expired()],
        holds: [(true, true); 2],
        installed: 2,
        expired: 0,
        superseded: 0,
        units: 2,
    }
}

/// The later inserts are the two members, and the old entries hold nothing.
fn superseded() -> Seen {
    Seen {
        answers: OLD.map(|n| Answer::Bytes(later(n))),
        holds: [(false, false); 2],
        installed: 2,
        expired: 0,
        superseded: 2,
        units: 2,
    }
}

impl Stage {
    /// The owner publishes [`OLD`] and [`BELOW`] under a clock on `scale`, its checkpoint names the three, and it
    /// publishes a second version of [`REPLACED`]. Block 0 of its suffix holds the REMOVE of `BELOW` and lands.
    /// Returns the stage with the block at [`END`], which has not landed.
    fn on(scale: ClockScale) -> (Self, Vec<u8>) {
        let storage = storage_on(scale);
        let buffers = arena_with(4, 9);
        let media = crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA);
        let authority = ServingAuthority::fixture_under(predecessor_session()).laid_out(layout());
        let clock = clock_on(scale, TEST_EARLIEST);
        let attached = attach_under_clock(&storage, &buffers, &media, authority, clock);
        let (mut volume, control) = attached.expect("premise: the cold attach");
        bootstrap(&mut volume, &control);
        for n in OLD.into_iter().chain([BELOW]) {
            publishes(&storage, &mut volume, &control, (n, content(n)));
        }
        let (pass, entries, named) =
            checkpointed(&storage, &mut volume, &control, shard(), None, None);
        publishes(&storage, &mut volume, &control, (REPLACED, replaced()));
        finish(&storage, pass).expect("premise: the checkpoint's pass ends");
        (storage.start_capture(1024, true, 1024)).expect("premise: a second pass");
        let second = (drain(&storage).into_iter()).find(|entry| entry.key == object_key(REPLACED));
        let first = entries
            .iter()
            .find(|entry| entry.key == object_key(REPLACED));
        let stage = Self {
            path: Path::Restart,
            media,
            records: shard_store(named, false),
            reservation: a_holds_c_registered(),
            named,
            replacement: Record::Replace {
                old: identity_of(first.expect("premise: the first version's entry")),
                cause: Cause::Evict,
                new: second.expect("premise: the second version's entry"),
            },
            owner: named.session,
            entries: entries.clone(),
        };
        let records = [
            removal_of(stage.entry(BELOW)),
            removal_of(stage.entry(EVICTED)),
            stage.replacement.clone(),
        ];
        let packed = |lsn: u64, held: std::ops::Range<usize>| {
            let block = Block {
                shard: shard(),
                session: stage.owner,
                lsn,
            };
            let packed = packed_at(block, (held.start as u64..).zip(&records[held]));
            assert_eq!(packed.len(), 1, "premise: the records fill one block");
            packed[0].to_vec()
        };
        let (below, cut) = (packed(START, 0..1), packed(END, 1..3));
        stage.reserves(BLOCKS);
        stage.land(START, &[below]);
        (stage, cut)
    }

    /// The deadline of the pair that both entries of [`OLD`] store.
    fn deadline(&self) -> u64 {
        let [evicted, replaced] = OLD.map(|n| self.entry(n)).map(|entry| entry.deadline_ns);
        assert!(
            evicted == replaced && evicted > TEST_EARLIEST,
            "premise: one portable deadline: {evicted} and {replaced}"
        );
        evicted
    }

    /// One start on `scale` that does `then` behind a load that opens under a reading whose earliest bound lies `past`
    /// nanoseconds behind the deadline of [`OLD`], and what the load does with the two entries.
    fn loads(&self, scale: ClockScale, past: i64, then: Then) -> (Shown, Seen) {
        let (authority, own) = self.tenure();
        let (storage, buffers) = (storage_on(scale), arena_with(4, 9));
        let earliest = self.deadline().saturating_add_signed(past);
        let clock = (clock_on(scale, earliest), TICK);
        let (mut volume, control, _) =
            attach_successor_with(&storage, &buffers, &self.media, (authority, own), clock);
        let reads = Reads::of(self, END, State::Whole);
        let shown = self.shown(&storage, (&mut volume, &control), reads, then);
        assert_eq!(
            shown.outcome,
            MetadataOutcome::Open,
            "{scale:?}, {past} ns behind the deadline: the load opens: {:?}",
            shown.warm
        );
        let mut facts = Vec::new();
        (storage.slot_facts_into(&mut facts)).expect("premise: a live pool");
        let pool = storage.live_pool().expect("premise: a live pool");
        let mut access = pool.lock().expect("premise: the pool's gate");
        let free = access.tables().free_units();
        drop(access);
        let payload = pool.descriptor().geometry.payload_units();
        let answer = |n: u8| {
            let mut answers = shown.answers.iter();
            let (_, answer) = (answers.find(|(of, _)| *of == n)).expect("an answer of each key");
            answer.clone()
        };
        let seen = Seen {
            answers: OLD.map(answer),
            holds: OLD.map(|n| {
                let (slot, unit) = (self.entry(n).slot(), payload_unit(self.entry(n)));
                let mut members = facts.iter().filter(|fact| fact.resident);
                let held = members.any(|fact| fact.device_unit == u64::from(unit));
                (facts[slot].resident, held)
            }),
            installed: shown.warm.installed,
            expired: shown.warm.expired,
            superseded: shown.warm.slot_superseded,
            units: payload - free - volume.left_units(),
        };
        (shown, seen)
    }

    /// [`Stage::loads`] for a later start, which reads no block at or above the closed end and then answers alone.
    fn loads_later(&self, scale: ClockScale, past: i64) -> Seen {
        let (shown, seen) = self.loads(scale, past, Then::Answers);
        assert_eq!(
            (shown.warm.suffix_closed, shown.above),
            (1, 0),
            "premise, {scale:?} {past}: the load stops the owner's suffix at its closed end: {seen:?}"
        );
        seen
    }
}

/// The stage behind the start that omits both entries of [`OLD`] by their pair and then does `then`. Its load finds the
/// owner's block at [`END`] unwritten, and its earliest bound lies `taken` nanoseconds behind their deadline, the second
/// that a stepped scale takes off or nothing. The owner's block lands behind that start.
fn behind_an_omission(scale: ClockScale, taken: i64, then: Then) -> Stage {
    let (stage, cut) = Stage::on(scale);
    let (shown, seen) = stage.loads(scale, taken, then);
    let warm = shown.warm;
    assert_eq!(
        (warm.expired, warm.omitted, warm.suffix_tails, &shown.ends),
        (2, 0, 1, &vec![(stage.owner, END)]),
        "premise, {scale:?}: the start takes the unwritten block for the tail, certifies the owner's suffix below \
         it and leaves both entries out by their pair: {seen:?}"
    );
    stage.land(END, &[cut]);
    stage
}

/// Both clauses of the module's sentence, of the row "The unflushed tail of a suffix", hold. On the stepped scale a
/// deadline that passed by less than a second leaves the entry a member that reads expired and holds its unit, and the
/// smeared scale takes nothing off. The bounds rise from load to load, and each reading is one that a true clock can
/// give behind the start that omitted the entries: a stepped label repeats one second at an inserted leap second.
#[test]
fn a_later_load_restores_an_entry_omitted_by_its_pair_where_its_bound_less_the_scale_s_second_lies_below_the_deadline()
 {
    // Each load's earliest bound, in nanoseconds behind the deadline.
    let bounds = [-1, 0, SECOND - 1, SECOND];
    type Scale = (ClockScale, i64, [fn() -> Seen; 4]);
    let scales: [Scale; 2] = [
        (
            ClockScale::UtcStepped,
            SECOND,
            [held_as_expired, held_as_expired, held_as_expired, omitted],
        ),
        (
            ClockScale::UtcSmeared,
            0,
            [held_as_expired, omitted, omitted, omitted],
        ),
    ];
    for (scale, taken, words) in scales {
        let stage = behind_an_omission(scale, taken, Then::Records);
        let seen = bounds.map(|past| (past, stage.loads_later(scale, past)));
        let words = [0, 1, 2, 3].map(|row| (bounds[row], words[row]()));
        assert_eq!(seen, words, "{scale:?}");
    }
}

/// Behind a later insert of the same key the code does other than the sentence of the row "The unflushed tail of a
/// suffix". Its clause "a later load whose bound so taken lies below that deadline restores it as a member that reads
/// expired and holds its units" is not kept: the applied insert supersedes the old entry by the key alone, at every
/// reading, so the old entry is no member and its unit is free. The key answers the later insert's bytes. In the two
/// other rows code and sentence agree: with no insert between, the same load keeps the clause, and under a bound at
/// the deadline, where the sentence asks for the omission, the old entry stays out as well.
#[test]
fn a_later_insert_of_the_same_key_keeps_an_entry_omitted_by_its_pair_out_of_a_load_whose_bound_lies_below_the_deadline()
 {
    // What the start that omitted the entries does, the later load's earliest bound in nanoseconds behind the
    // deadline, and what that load does.
    type Row = (Then, i64, fn() -> Seen);
    let rows: [Row; 3] = [
        (Then::Records, -1, held_as_expired),
        (Then::RecordsAndRefills, -1, superseded),
        (Then::RecordsAndRefills, 0, superseded),
    ];
    let scale = ClockScale::UtcSmeared;
    for (then, past, word) in rows {
        let seen = behind_an_omission(scale, 0, then).loads_later(scale, past);
        assert_eq!(seen, word(), "{then:?} {past}");
    }
}
