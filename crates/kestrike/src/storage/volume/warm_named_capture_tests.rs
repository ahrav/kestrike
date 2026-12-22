//! A recovery restores no entry its cut never captured.
//!
//! Tenure A publishes fifty objects, captures them and writes its checkpoint, capture 9, through its own
//! unit commands; the fifty rows span two data units of the named slot. The same tenure's capture 8 held
//! the same entries except that its last row names another key, object 200, which capture 9 never
//! captured. The first run lands capture 8's second data unit over the named slot
//! (`warm_sim::stale_landing`) and records the landing as a damage row on that device unit. A is lost
//! with its host, the standby C takes the volume over through the store and attaches warm, and the run
//! ticks the attach itself. It then records what production answered: the activation, one Restore row for
//! every entry the successor's index holds, and a lookup of every object with the bytes read back. The
//! oracle's `preserved` judges that history, in groups of `MAX_KEYS` objects beside the damage row and the
//! activation, as `net::takeover_history_tests` does.
//!
//! The reader refuses the landed unit, because its identity names capture 8: the attach counts one failed
//! unit, restores no entry for object 200, loses the nine entries with a row on that unit and serves the
//! other forty-one. A second run makes the same takeover with no landing and serves the whole cut. A third
//! test adds a Restore row of object 200 to that run's recorded history and reads the rule's own refusal,
//! so the judgment is seen to fail on a restored entry the cut never captured.
//!
//! Each run decides its observations into a value and lets the volume and storage go before a test
//! asserts.

use crate::failover::records::FIRST_SLOT_UNIT;
use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, stored_c, takeover_of,
};
use crate::oracle::{
    CutId, Failure, History, Hypothesis, KeyId, Label, MAX_KEYS, NoInformation, Outcome, Recorder,
    Script, Tenure, Verdict, preserved,
};
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::store_tests::client;
use crate::storage::volume_fixture::read_back;
use crate::storage::warm_sim::{
    attach_successor, layout, object_key, payload_unit, row_unit, shard_store, stale_landing,
    storage, tenure_a_with, tick,
};
use crate::storage::{MetadataOutcome, Operation, ReadStatus, Readiness, ServingAuthority};

use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;

/// The objects tenure A publishes and captures: more than one data unit of rows.
const COUNT: u8 = 50;
/// The object the earlier capture's last row names, which the cut never captured.
const FOREIGN: u8 = 200;
/// The hypothesis the recovery rows are recorded under.
const EVIDENCE: Hypothesis = Hypothesis("warm-takeover");
/// The retained cut: tenure A's capture 9.
const CUT: CutId = CutId(9);
const METADATA: u32 = 4;
const BODY: u64 = 40;
/// The rule, as the oracle states it.
const RULE: &str = "a recovery restored an entry its cut never captured";

/// The label tenure A published object `n` under.
fn label(n: u8) -> Label {
    Label(u64::from(n))
}

/// Object `n`'s bytes under its label, from the oracle's generator.
fn content(n: u8) -> Vec<u8> {
    Recorder::content(KeyId(n), label(n), METADATA, BODY)
}

/// What a lookup of one object at `Live` answered.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Answer {
    /// The index held the key and the read completed with these bytes.
    Hit(Vec<u8>),
    /// The index held the key and the record's header failed the read's checks.
    Unreadable,
    Missing,
    /// Any other outcome; no byte was surfaced.
    Refused,
}

/// One activation's account over every group, with the excused objects ascending.
#[derive(Debug, PartialEq, Eq)]
struct Account {
    tenure: Tenure,
    members: u32,
    served: u32,
    served_bytes: u64,
    excused: Vec<u8>,
}

/// What one takeover showed, and the rows of its history.
struct Seen {
    /// The named checkpoint's units: unit 0 and its data units.
    slot_units: u32,
    /// The data unit of the named slot that holds the last captured row, and its device unit.
    data_unit: u32,
    row: u32,
    /// Each captured object in capture order, with its row's and its payload's device units.
    captured: Vec<(u8, (u32, u32))>,
    /// Whether the scenario landed the earlier capture's unit on `row`.
    landed: bool,
    /// The successor's fencing reports every page fenced.
    fenced: bool,
    /// The successor's tenure.
    tenure: Tenure,
    /// How the warm load ended, the units its reader failed, and the device writes it issued.
    outcome: MetadataOutcome,
    failed: u32,
    writes: usize,
    /// Whether the volume reached `Live`.
    live: bool,
    /// The objects whose entry the successor's index holds after the attach, ascending.
    restored: Vec<u8>,
    /// Resident slots whose fingerprint no object of the history routes to.
    unknown: usize,
    /// What a lookup of each object answered at `Live`, in capture order, then object 200.
    reads: Vec<(u8, Answer)>,
}

impl Seen {
    #[unit_fixture]
    /// The captured objects with their row on device unit `self.row`, ascending.
    fn on_landed_unit(&self) -> Vec<u8> {
        let mut on: Vec<u8> = (self.captured.iter())
            .filter(|(_, (row, _))| *row == self.row)
            .map(|(n, _)| *n)
            .collect();
        on.sort_unstable();
        on
    }

    #[unit_fixture]
    /// The captured objects with their row on another unit, ascending.
    fn off_landed_unit(&self) -> Vec<u8> {
        let mut off: Vec<u8> = (self.captured.iter())
            .filter(|(_, (row, _))| *row != self.row)
            .map(|(n, _)| *n)
            .collect();
        off.sort_unstable();
        off
    }

    /// The objects whose lookup returned their exact bytes, ascending.
    fn served(&self) -> Vec<u8> {
        let mut served: Vec<u8> = (self.reads.iter())
            .filter(|(n, answer)| *answer == Answer::Hit(content(*n)))
            .map(|(n, _)| *n)
            .collect();
        served.sort_unstable();
        served
    }

    /// The history of the objects of `group` beside the damage row and the activation: A's publications
    /// and captures, the landing's damage row, the acknowledged publication of object 200 that capture 9
    /// never captured, the successor's activation from the cut when its attach wrote nothing, a Restore
    /// row for each object of `restored`, and the lookups.
    fn history(&self, group: &[u8], restored: &[u8]) -> History {
        let mut script = Script::new();
        let captured = || (self.captured.iter()).filter(|(n, _)| group.contains(n));
        for (n, _) in captured() {
            script.publish_sized(KeyId(*n), label(*n), METADATA, BODY);
        }
        for (n, units) in captured() {
            script.captured(EVIDENCE, (KeyId(*n), label(*n)), CUT, *units);
        }
        if self.landed {
            script.damaged(EVIDENCE, Some(self.row));
        }
        if group.contains(&FOREIGN) {
            script.publish_sized(KeyId(FOREIGN), label(FOREIGN), METADATA, BODY);
        }
        let cut = (self.writes == 0).then_some(CUT);
        script.activate(EVIDENCE, Some(self.tenure), cut);
        for n in restored.iter().filter(|n| group.contains(n)) {
            script.in_tenure(Some(self.tenure));
            script.restore(KeyId(*n), label(*n), CUT);
            script.in_tenure(None);
        }
        for (n, answer) in self.reads.iter().filter(|(n, _)| group.contains(n)) {
            script.in_tenure(Some(self.tenure));
            let (key, lengths) = (KeyId(*n), (METADATA, BODY));
            match answer {
                Answer::Hit(bytes) => {
                    let op = script.lookup(key, Outcome::Hit, Some(label(*n)));
                    let (complete, bytes) = (Outcome::Complete, bytes.clone());
                    script.deliver_sized(op, key, label(*n), lengths, complete, bytes);
                }
                Answer::Unreadable => {
                    let op = script.lookup(key, Outcome::Hit, Some(label(*n)));
                    let damaged = Outcome::Damaged(Failure::HeaderMismatch);
                    script.deliver_sized(op, key, label(*n), lengths, damaged, Vec::new());
                }
                Answer::Missing => {
                    script.lookup(key, Outcome::Missing, None);
                }
                Answer::Refused => {
                    let refused = Outcome::NoInformation(NoInformation::Refused);
                    script.lookup(key, refused, None);
                }
            }
            script.in_tenure(None);
        }
        script.finish()
    }

    /// The oracle's judgment of the history with a Restore row for each object of `restored`: for each
    /// group of `MAX_KEYS` objects the verdict of `preserved`, the one activation's accounts summed over
    /// the groups. A violation gives its obligation and rule; any other failure gives the verdict.
    fn judged(&self, restored: &[u8]) -> Result<Account, String> {
        let numbers: Vec<u8> = (self.captured.iter().map(|(n, _)| *n))
            .chain([FOREIGN])
            .collect();
        let judged: Vec<_> = (numbers.chunks(MAX_KEYS))
            .map(|group| preserved(&self.history(group, restored)))
            .collect();
        let violation = (judged.iter()).find(|judged| matches!(judged, Err(Verdict::Violation(_))));
        if let Some(Err(verdict)) = violation.or_else(|| judged.iter().find(|j| j.is_err())) {
            return Err(match verdict.violated() {
                Some((obligation, rule)) => format!("{obligation:?}: {rule}"),
                None => format!("{verdict:?}"),
            });
        }
        let mut total = Account {
            tenure: self.tenure,
            members: 0,
            served: 0,
            served_bytes: 0,
            excused: Vec::new(),
        };
        for accounts in judged.into_iter().flatten() {
            if accounts.len() != 1 || accounts[0].tenure != self.tenure {
                return Err(format!("not one activation of the cut: {accounts:?}"));
            }
            total.members += accounts[0].members;
            total.served += accounts[0].served;
            total.served_bytes += accounts[0].served_bytes;
            (total.excused).extend(accounts[0].excused.iter().map(|(key, _)| key.0));
        }
        total.excused.sort_unstable();
        Ok(total)
    }
}

#[unit_fixture]
/// Tenure A's capture 9, the landing of capture 8's unit over the last row's data unit when `landing`,
/// host loss, C's takeover and warm attach, the entries the successor's index then holds, and a lookup
/// of every captured object and of object 200 at `Live`.
fn recovered(landing: bool) -> Seen {
    let a = tenure_a_with(COUNT, content);
    let number = |key: &[u8; 32]| {
        let n = (1..=u8::MAX).find(|&n| object_key(n) == *key);
        n.expect("a published key")
    };
    let captured: Vec<(u8, (u32, u32))> = (a.entries.iter().enumerate())
        .map(|(index, entry)| {
            let units = (row_unit(a.named, index), payload_unit(entry));
            (number(&entry.key), units)
        })
        .collect();
    let last = a.entries.len() - 1;
    let row = captured[last].1.0;
    let data_unit = row - FIRST_SLOT_UNIT as u32 - a.named.slot * layout().slot_units;
    let mut earlier = a.entries.clone();
    earlier[last].key = object_key(FOREIGN);
    if landing {
        stale_landing(&a.media, a.named, &earlier, data_unit);
    }

    let records = shard_store(a.named, false);
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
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
    let buffers = arena_with(4, 9);
    let (mut volume, control, _) = attach_successor(&storage, &buffers, &a.media, authority, own);
    PARK.with(|park| park.set(true));
    for _ in 0..128 {
        if !volume.readiness().initializing() {
            break;
        }
        tick(&mut volume, &control);
    }
    let outcome = volume.metadata_outcome();
    let failed = volume.recovery_report().warm.failed_units;
    let writes = control.accepted(Operation::Write);

    let known: Vec<u8> = (captured.iter().map(|(n, _)| *n))
        .chain([FOREIGN])
        .collect();
    let (mut restored, mut unknown) = (Vec::new(), 0);
    let mut facts = Vec::new();
    if outcome == MetadataOutcome::Open && storage.slot_facts_into(&mut facts).is_ok() {
        for fact in facts.iter().filter(|fact| fact.resident) {
            let routed = |n: &u8| {
                let route = storage.fingerprint_of(&object_key(*n));
                route.is_some_and(|route| route.2 == fact.fingerprint)
            };
            match known.iter().copied().find(routed) {
                Some(n) => restored.push(n),
                None => unknown += 1,
            }
        }
    }
    restored.sort_unstable();

    let live = outcome == MetadataOutcome::Open
        && match volume.begin_replay(storage.feed_contract(), 0) {
            Ok(Readiness::Replaying) => volume.complete_replay() == Ok(Readiness::Live),
            began => began == Ok(Readiness::Live),
        };
    let mut reads = Vec::new();
    if live {
        let mut reader = storage.register().expect("a registration");
        for &n in &known {
            let answer = match lookup(&mut reader, &object_key(n), 4) {
                Ok(lease) => {
                    let delivered = read_back(&mut volume, &control, &lease);
                    match delivered.status {
                        ReadStatus::Complete => Answer::Hit(delivered.bytes),
                        ReadStatus::HeaderMismatch(_) => Answer::Unreadable,
                        _ => Answer::Refused,
                    }
                }
                Err(LookupError::Missing) => Answer::Missing,
                Err(_) => Answer::Refused,
            };
            reads.push((n, answer));
        }
    }
    PARK.with(|park| park.set(false));
    Seen {
        slot_units: a.named.units,
        data_unit,
        row,
        captured,
        landed: landing,
        fenced,
        tenure,
        outcome,
        failed,
        writes,
        live,
        restored,
        unknown,
        reads,
    }
}

#[unit_fixture]
/// The premises both runs share: the cut's rows span two data units, the last row lies on the second
/// with eight others, and the successor fenced every page, opened its warm load with no device write
/// and reached `Live` with every resident slot routed to an object of the history.
fn premises(seen: &Seen) {
    assert_eq!(seen.captured.len(), usize::from(COUNT));
    assert_eq!(
        (seen.slot_units, seen.data_unit),
        (3, 2),
        "unit 0 and two data units, the last row on the second"
    );
    assert_eq!(
        seen.on_landed_unit().len(),
        9,
        "rows on the second data unit"
    );
    assert!(seen.fenced, "every page is fenced");
    assert_eq!(
        (seen.outcome, seen.writes, seen.live, seen.unknown),
        (MetadataOutcome::Open, 0, true, 0)
    );
    assert_eq!(seen.reads.len(), usize::from(COUNT) + 1);
}

/// The successor's tenure: A's is `(3, 8)` and a takeover's `(3, 10)`.
const SUCCESSOR: Tenure = Tenure { g: 3, a: 10 };

/// A unit of capture 8 landed on the named slot fails the reader, so the successor restores no
/// entry for the key capture 9 never captured. The history passes `preserved` with only the landed
/// unit's entries excused, the attach counts one failed unit, and exactly the entries with a row on
/// another unit are restored and serve their bytes.
#[test]
fn a_landed_unit_of_an_earlier_capture_fails_the_reader_and_restores_no_uncaptured_entry() {
    let seen = recovered(true);
    premises(&seen);
    let (lost, kept) = (seen.on_landed_unit(), seen.off_landed_unit());
    assert_eq!(
        seen.judged(&seen.restored),
        Ok(Account {
            tenure: SUCCESSOR,
            members: u32::from(COUNT),
            served: kept.len() as u32,
            served_bytes: kept.len() as u64 * (u64::from(METADATA) + BODY),
            excused: lost.clone(),
        }),
        "{RULE}"
    );
    assert_eq!(
        seen.failed, 1,
        "the reader rejects the earlier capture's unit"
    );
    assert!(
        !seen.restored.contains(&FOREIGN),
        "the index holds an entry of object {FOREIGN}, which the cut never captured"
    );
    assert_eq!(
        seen.restored, kept,
        "the entries with a row on another unit"
    );
    assert_eq!(seen.served(), kept, "every restored entry serves its bytes");
    let missing =
        |n: &u8| (seen.reads.iter()).any(|(of, answer)| of == n && *answer == Answer::Missing);
    assert!(
        lost.iter().chain([&FOREIGN]).all(missing),
        "the landed unit's objects and object {FOREIGN} are missing: {:?}",
        seen.reads
            .iter()
            .filter(|(n, _)| !kept.contains(n))
            .collect::<Vec<_>>()
    );
}

/// With no landing the same takeover fails no unit, restores every entry of the cut and
/// serves it, and the history passes with nothing excused.
#[test]
fn with_no_landing_the_successor_restores_and_serves_the_whole_cut() {
    let seen = recovered(false);
    premises(&seen);
    let mut all: Vec<u8> = seen.captured.iter().map(|(n, _)| *n).collect();
    all.sort_unstable();
    assert_eq!(all, (1..=COUNT).collect::<Vec<u8>>());
    assert_eq!(
        seen.judged(&seen.restored),
        Ok(Account {
            tenure: SUCCESSOR,
            members: u32::from(COUNT),
            served: u32::from(COUNT),
            served_bytes: u64::from(COUNT) * (u64::from(METADATA) + BODY),
            excused: Vec::new(),
        })
    );
    assert_eq!(seen.failed, 0);
    assert_eq!(seen.restored, all);
    assert_eq!(seen.served(), all);
    assert_eq!(
        seen.reads.last(),
        Some(&(FOREIGN, Answer::Missing)),
        "object {FOREIGN} is no entry of the cut"
    );
}

/// The judgment reads the Restore rows: the history of the run with no landing, with one more Restore
/// row, of object 200 from the cut, fails the rule, and without that row it passes. No unit is landed, so this
/// test reads the rule alone and the reader's identity check decides nothing in it.
#[test]
fn a_restore_row_of_the_uncaptured_key_fails_the_rule() {
    let seen = recovered(false);
    premises(&seen);
    assert!(seen.judged(&seen.restored).is_ok());
    let with_foreign: Vec<u8> = (seen.restored.iter().copied()).chain([FOREIGN]).collect();
    assert_eq!(seen.judged(&with_foreign), Err(format!("Restart: {RULE}")));
}
