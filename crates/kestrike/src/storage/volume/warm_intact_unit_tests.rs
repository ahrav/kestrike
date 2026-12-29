//! A warm load refuses no intact unit of the named slot as a stale write.
//!
//! The history oracle refuses "a recovery-time stale refusal stood in for a recorded eviction". A warm load
//! that refuses an intact unit of the named slot as a stale write loses the entries with a row on that unit;
//! recorded as their eviction, that loss excuses nothing, because no fault damaged the unit. A load with no
//! fault injected must refuse no unit: its loss report is empty and every retained entry serves.
//!
//! Every run takes one shard through the same steps. Tenure A publishes objects 1..=count, captures them
//! and writes its checkpoint (`storage::warm_sim::tenure_a_with`), and is lost without quiesce. Nothing
//! damages the media. The named standby C takes the volume over by the production sequence
//! (`fence_owner` fences A's attach, then C runs `Takeover::run` over the store double and C's reservation
//! card), attaches A's media warm under the
//! authority the takeover reached, loads, replays and looks every captured key up, reading each hit back
//! through the volume. The run then records the history the oracle judges: A's publications and captures,
//! C's activation from the cut, one eviction row in C's tenure for each captured entry C's storage does
//! not hold when the recovery's loss report counts a failed unit, one Restore row for each slot the
//! storage holds resident, and each lookup with the bytes its read delivered.
//!
//! - `a_warm_load_refuses_no_intact_full_unit_and_every_retained_entry_serves`: 44 entries, so the named
//!   slot's first data unit holds its 41 rows, the unit's capacity, and its second holds 3. The loss
//!   report must be empty, every entry restored and read back exactly, and `oracle::preserved` must count
//!   every member of the retained set served. A load that refuses the full unit reports one failed unit
//!   and drops its 41 entries; the oracle then refuses the history with the rule.
//! - `a_warm_load_of_one_short_unit_serves_every_retained_entry`: 40 entries in one data unit that is one
//!   row short of full, through the same steps and the same judgment.
//! - `the_oracle_refuses_a_stale_eviction_recorded_in_place_of_a_restore`: the first test's recorded
//!   history with one entry's Restore row and lookup taken out and the report counting one failed unit, as
//!   a load that refused the entry's intact unit would leave it. The oracle refuses it with the rule, so
//!   the judgment the first test relies on can fail.
//!
//! The oracle judges at most `MAX_KEYS` keys a history, so the objects are judged in groups of that many,
//! each group beside the activation, as `net/takeover_history_tests.rs` does.
//!
//! Each test decides what it saw into plain values, lets its fixtures go, and asserts last.

use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, fence_owner, stored_c, takeover_of,
};
use crate::oracle::{
    CutId, Hypothesis, KeyId, Label, MAX_KEYS, Obligation, Outcome, Recorder, Script, Tenure,
    Verdict, preserved,
};
use crate::storage::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use crate::storage::lookup_tests::lookup;
use crate::storage::store_tests::client;
use crate::storage::volume_fixture::read_back;
use crate::storage::warm_sim::{
    attach_successor, object_key, payload_unit, row_unit, shard_store, storage, tenure_a_with,
};
use crate::storage::{
    INLINE_RECOVERY, LookupError, MetadataOutcome, ReadStatus, Readiness, ServingAuthority,
};

/// The rule `oracle/retention.rs` raises over a retained entry with no Restore row.
const RULE: &str = "a recovery-time stale refusal stood in for a recorded eviction";

/// The hypothesis the recovery rows are recorded under.
const EVIDENCE: Hypothesis = Hypothesis("warm-takeover");
/// The retained cut: tenure A's capture.
const CUT: CutId = CutId(9);
const METADATA: u32 = 4;
const BODY: u64 = 40;
/// The rows one data unit of the slot holds.
const ROWS: usize = crate::failover::records::UNIT_ENTRIES as usize;
/// Entries that fill the slot's first data unit and leave its second short.
const FULL: u8 = 44;
/// Entries that leave the slot's one data unit a row short of full.
const SHORT: u8 = 40;

/// The label tenure A published object `n` under.
fn label(n: u8) -> Label {
    Label(u64::from(n))
}

/// Object `n`'s bytes: four metadata bytes, then the body.
fn content(n: u8) -> Vec<u8> {
    Recorder::content(KeyId(n), label(n), METADATA, BODY)
}

/// The warm bootstrap's loss record, without its installed count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Loss {
    failed_units: u32,
    unread_units: u32,
    damage_named: bool,
    suffix_damage: u32,
    suffix_tails: u32,
    suffix_dropped: u64,
    suffix_unread: u64,
    slot_superseded: u64,
    slot_withheld: u64,
    omitted: u64,
    expired: u64,
}

/// What the oracle's positive-preservation judgment counted over every group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Account {
    members: u32,
    served: u32,
    served_bytes: u64,
    excused: usize,
}

/// What one takeover showed, in plain values.
#[derive(Debug, Clone)]
struct Seen {
    count: u8,
    /// The takeover fenced every coverage page.
    fenced: bool,
    /// The successor's tenure, from the session the takeover reached.
    tenure: Tenure,
    /// The outcome of the successor's warm bootstrap.
    outcome: MetadataOutcome,
    /// The bootstrap's loss record and the entries it installed.
    loss: Loss,
    installed: u64,
    /// Whether the successor reached `Live` after its replay.
    live: bool,
    /// The row and payload device units of each object's captured entry, in capture order.
    units: Vec<(u8, (u32, u32))>,
    /// The object of each resident slot of the successor's storage; 0 for a slot of no captured object.
    restored: Vec<u8>,
    /// The objects whose lookup hit, each with the bytes a complete read delivered, `None` when the read
    /// did not complete.
    served: Vec<(u8, Option<Vec<u8>>)>,
    /// The objects whose lookup missed, and those whose lookup ended another way.
    misses: Vec<u8>,
    refused: Vec<u8>,
}

impl Seen {
    /// The entries on each data unit of the slot, in unit order.
    fn rows(&self) -> Vec<usize> {
        let mut rows: Vec<(u32, usize)> = Vec::new();
        for &(_, (row, _)) in &self.units {
            match rows.last_mut() {
                Some((unit, entries)) if *unit == row => *entries += 1,
                _ => rows.push((row, 1)),
            }
        }
        rows.into_iter().map(|(_, entries)| entries).collect()
    }

    /// The captured objects the successor's storage does not hold, in capture order.
    fn dropped(&self) -> Vec<u8> {
        (self.units.iter().map(|(n, _)| *n))
            .filter(|n| !self.restored.contains(n))
            .collect()
    }

    /// What a load that refused object `n`'s intact unit as a stale write would have left of this run: one
    /// failed unit in the report, no slot for the object and no hit of its key.
    fn refusing(mut self, n: u8) -> Self {
        self.loss.failed_units = 1;
        self.restored.retain(|restored| *restored != n);
        self.served.retain(|(served, _)| *served != n);
        self.misses.push(n);
        self
    }

    /// The recorded history of the objects of `group`, beside the activation.
    fn history(&self, group: &[u8]) -> crate::oracle::History {
        let mut script = Script::new();
        let within = |n: &u8| group.contains(n);
        script.in_tenure(None);
        for &(n, _) in self.units.iter().filter(|(n, _)| within(n)) {
            script.publish_sized(KeyId(n), label(n), METADATA, BODY);
        }
        for &(n, units) in self.units.iter().filter(|(n, _)| within(n)) {
            script.captured(EVIDENCE, (KeyId(n), label(n)), CUT, units);
        }
        let opened = self.outcome == MetadataOutcome::Open;
        script.activate(EVIDENCE, Some(self.tenure), opened.then_some(CUT));
        script.in_tenure(Some(self.tenure));
        // The recovery's stale-write loss is the eviction of the entries it dropped: no damage row is
        // recorded, because the run injected no fault.
        if self.loss.failed_units > 0 {
            for n in self.dropped().into_iter().filter(within) {
                script.evict(KeyId(n), label(n));
            }
        }
        for &n in self.restored.iter().filter(|n| within(n)) {
            script.restore(KeyId(n), label(n), CUT);
        }
        for (n, bytes) in self.served.iter().filter(|(n, _)| within(n)) {
            let op = script.lookup(KeyId(*n), Outcome::Hit, Some(label(*n)));
            if let Some(bytes) = bytes {
                let lengths = (METADATA, BODY);
                script.deliver_sized(
                    op,
                    KeyId(*n),
                    label(*n),
                    lengths,
                    Outcome::Complete,
                    bytes.clone(),
                );
            }
        }
        for &n in self.misses.iter().filter(|n| within(n)) {
            script.lookup(KeyId(n), Outcome::Missing, None);
        }
        script.finish()
    }

    /// The oracle's judgment of each group of `MAX_KEYS` objects, summed: the first group's refusal, or what
    /// the one activation of every group preserved.
    fn judged(&self) -> Result<Account, Verdict> {
        let numbers: Vec<u8> = (1..=self.count).collect();
        let mut total = Account::default();
        for group in numbers.chunks(MAX_KEYS) {
            for account in preserved(&self.history(group))? {
                total.members += account.members;
                total.served += account.served;
                total.served_bytes += account.served_bytes;
                total.excused += account.excused.len();
            }
        }
        Ok(total)
    }
}

/// Tenure A's shard with objects `1..=count` captured, A's loss, C's takeover by `Takeover::run`, C's warm
/// attach of A's undamaged media, its bootstrap and its replay, and what C's storage holds and serves.
fn taken_over(count: u8) -> Seen {
    let a = tenure_a_with(count, content);
    let records = shard_store(a.named, false);
    let number = |key: &[u8; 32]| (1..=count).find(|&n| object_key(n) == *key).unwrap_or(0);
    let units: Vec<(u8, (u32, u32))> = (a.entries.iter().enumerate())
        .map(|(index, entry)| {
            (
                number(&entry.key),
                (row_unit(a.named, index), payload_unit(entry)),
            )
        })
        .collect();

    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    fence_owner(&records);
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the named standby's takeover");
    let own = taken.fenced().own();
    let session = taken.session().get();
    let tenure = Tenure {
        g: session >> 32,
        a: session & 0xFFFF_FFFF,
    };
    let (authority, fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    let fenced = fencing.coverage().is_some();

    let storage = storage(1);
    let buffers = arena_with(16, 9);
    // The recovery helpers the bootstrap starts run inline, so its ticks do not depend on thread timing.
    let inline = INLINE_RECOVERY.with(|inline| inline.replace(true));
    let (mut volume, control, _) = attach_successor(&storage, &buffers, &a.media, authority, own);
    let mut events = Vec::with_capacity(16);
    for _ in 0..2_000 {
        if !volume.readiness().initializing() {
            break;
        }
        control.tick(64);
        let _ = volume.poll_storage(0, &mut events);
    }
    let outcome = volume.metadata_outcome();
    let warm = volume.recovery_report().warm;
    let loss = Loss {
        failed_units: warm.failed_units,
        unread_units: warm.unread_units,
        damage_named: warm.first_damage.is_some(),
        suffix_damage: warm.suffix_damage,
        suffix_tails: warm.suffix_tails,
        suffix_dropped: warm.suffix_dropped,
        suffix_unread: warm.suffix_unread,
        slot_superseded: warm.slot_superseded,
        slot_withheld: warm.slot_withheld,
        omitted: warm.omitted,
        expired: warm.expired,
    };

    // One Restore row for each slot the successor's storage holds resident.
    let mut facts = Vec::new();
    let listed = storage.slot_facts_into(&mut facts).is_ok();
    let object_of = |fingerprint: u64| {
        (1..=count)
            .find(|&n| {
                (storage.fingerprint_of(&object_key(n))).is_some_and(|route| route.2 == fingerprint)
            })
            .unwrap_or(0)
    };
    let mut restored: Vec<u8> = (facts.iter().filter(|fact| fact.resident))
        .map(|fact| object_of(fact.fingerprint))
        .collect();
    restored.sort_unstable();
    if !listed {
        restored.push(0);
    }

    let live = outcome == MetadataOutcome::Open
        && match volume.begin_replay(storage.feed_contract(), 0) {
            Ok(Readiness::Replaying) => volume.complete_replay() == Ok(Readiness::Live),
            began => began == Ok(Readiness::Live),
        };
    let (mut served, mut misses, mut refused) = (Vec::new(), Vec::new(), Vec::new());
    if live {
        let mut reader = storage.register().expect("a registration");
        for n in 1..=count {
            match lookup(&mut reader, &object_key(n), 4) {
                Ok(lease) => {
                    let delivered = read_back(&mut volume, &control, &lease);
                    let complete = delivered.status == ReadStatus::Complete;
                    served.push((n, complete.then_some(delivered.bytes)));
                }
                Err(LookupError::Missing) => misses.push(n),
                Err(_) => refused.push(n),
            }
        }
    }
    INLINE_RECOVERY.with(|flag| flag.set(inline));

    // Let the fixtures go.
    drop(events);
    drop(volume);
    drop(control);
    drop(buffers);
    drop(storage);
    Seen {
        count,
        fenced,
        tenure,
        outcome,
        loss,
        installed: warm.installed,
        live,
        units,
        restored,
        served,
        misses,
        refused,
    }
}

/// Asserts the premises of a run of `count` objects: the takeover fenced the coverage and reached the
/// successor's tenure, tenure A captured each object once, and the slot's data units hold `rows` entries.
fn assert_premises(seen: &Seen, rows: &[usize]) {
    assert!(seen.fenced, "the takeover fenced every coverage page");
    assert_eq!(
        seen.tenure,
        Tenure { g: 3, a: 10 },
        "the successor's tenure"
    );
    let mut captured: Vec<u8> = seen.units.iter().map(|(n, _)| *n).collect();
    captured.sort_unstable();
    assert_eq!(
        captured,
        (1..=seen.count).collect::<Vec<u8>>(),
        "tenure A captured each object once"
    );
    assert_eq!(
        seen.rows(),
        rows,
        "the entries on each data unit of the named slot"
    );
}

/// Asserts what a run with no fault injected must show: the load opened and reached `Live`, its loss
/// report is empty, the storage holds every captured entry, each serves its exact bytes, and the oracle
/// counts every member of the retained set served.
fn assert_nothing_lost(seen: &Seen, judged: Result<Account, Verdict>) {
    let all: Vec<u8> = (1..=seen.count).collect();
    let count = u32::from(seen.count);
    assert_eq!(seen.outcome, MetadataOutcome::Open, "the warm load opened");
    let whole = Account {
        members: count,
        served: count,
        served_bytes: u64::from(count) * (u64::from(METADATA) + BODY),
        excused: 0,
    };
    assert_eq!(
        judged,
        Ok(whole),
        "the oracle counts every member of the retained set served, none excused (failed units {}, dropped {:?})",
        seen.loss.failed_units,
        seen.dropped()
    );
    assert_eq!(
        seen.loss,
        Loss::default(),
        "with no fault injected the recovery's loss report is empty; a failed unit here is an \
         intact unit refused as a stale write (dropped: {:?})",
        seen.dropped()
    );
    assert_eq!(
        seen.installed,
        u64::from(count),
        "the commit installed every captured entry"
    );
    assert_eq!(seen.restored, all, "the storage holds every captured entry");
    assert!(seen.live, "the successor reached Live");
    let exact: Vec<(u8, Option<Vec<u8>>)> = all.iter().map(|&n| (n, Some(content(n)))).collect();
    assert_eq!(
        seen.served, exact,
        "every captured entry serves its exact bytes"
    );
    assert!(
        seen.misses.is_empty() && seen.refused.is_empty(),
        "a lookup missed {:?} or was refused {:?}",
        seen.misses,
        seen.refused
    );
}

#[test]
fn a_warm_load_refuses_no_intact_full_unit_and_every_retained_entry_serves() {
    let seen = taken_over(FULL);
    let judged = seen.judged();

    assert_premises(&seen, &[ROWS, usize::from(FULL) - ROWS]);
    assert_nothing_lost(&seen, judged);
}

#[test]
fn a_warm_load_of_one_short_unit_serves_every_retained_entry() {
    let seen = taken_over(SHORT);
    let judged = seen.judged();

    assert_premises(&seen, &[usize::from(SHORT)]);
    assert_nothing_lost(&seen, judged);
}

#[test]
fn the_oracle_refuses_a_stale_eviction_recorded_in_place_of_a_restore() {
    let seen = taken_over(FULL);
    let intact = seen.judged();
    // The last entry of the full unit, in capture order.
    let lost = seen.units[ROWS - 1].0;
    let refused = seen.clone().refusing(lost).judged();

    assert_premises(&seen, &[ROWS, usize::from(FULL) - ROWS]);
    assert_nothing_lost(&seen, intact);
    assert_eq!(
        refused.map_err(|verdict| verdict.violated()),
        Err(Some((Obligation::Restart, RULE))),
        "the oracle refuses the history of a load that dropped object {lost} with a failed-unit report"
    );
}
