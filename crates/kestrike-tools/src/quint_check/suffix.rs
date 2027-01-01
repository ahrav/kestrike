//! The module declares suffix recovery and planned-exit checks.
//!
//! A run is a recipe of model actions that restricts the scheduler to one schedule. Its safety case checks
//! `safety` over the whole recipe and the run's outcome in its last state. Its `-reached` twin witnesses the
//! final outcome with a violating trace of exactly one more state than the recipe has actions. A mutant
//! replaces model text and declares a violating trace with one more state than its recipe has actions. A
//! case concatenates a recipe's parts in turn order, so related recipes share turns.
//!
//! A trace of a recipe's length plus one states holds the initial state and the state after each action.
//!
//! The replay case comes last and binds one committed trace for each run of [`RUNS`] and [`HANDOFF_RUNS`], the
//! recipe as the unchanged model takes it under the run's settings. The replay against the suffix log and its store
//! steps drives each trace's leading steps. A second replay binds one committed trace for each run of [`CLOSED_RUNS`],
//! over the module `suffixClosed` of the whole file, and drives every step of both, each trace against a fresh storage.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::dispatch::{InputTexts, Module, read_model_closing as read};
use super::tenure::prefixed;
use super::{
    Case, CaseFields, Command, Declaration, Depth, Expected, Family, Refusal, Settings, Trace,
    Traces, forms,
};
use crate::fixtures::case::{grouped, module};
use crate::fixtures::{self, close};
use crate::json::{self, Integer, Object, Value};

#[path = "suffix_attempt.rs"]
mod attempt;
#[cfg(test)]
#[path = "suffix_tests.rs"]
mod tests;

pub(super) const FAMILY: &str = "suffix";
const MODEL: &str = "suffix.qnt";
const FIXTURES: &str = "crates/kestrike/src/storage/suffix_replay_fixtures";
const REPLAY_TEST: &str = "storage::suffix_replay_tests::generated_suffix_traces_replay";
/// The seed of every replay trace.
const REPLAY_SEED: u64 = 0x5f00;
/// The actions the replay has a call for. It compares each trace up to its first step of another action, and the run of
/// [`LANDS_BEHIND_THE_FRONT`] up to an earlier one.
#[rustfmt::skip]
const DRIVEN: &[&str] = &["fill", "evict", "replace", "seal", "land", "complete", "certify", "extend", "publish",
                          "startPass", "publishPass"];
/// The run the replay stops ahead of a step of those actions, and the steps it drives of it: the next one lands a block
/// behind the front pending one, and the log hands its writer the front block alone.
const LANDS_BEHIND_THE_FRONT: (&str, usize) = ("frontierBehindHole", 8);

const CONSTANTS: &[(&str, &str)] = &[("BOUND", "12"), ("UNCERTIFIED", "4")];
const SEARCH_BOUND: usize = 9;

#[rustfmt::skip]
const INVARIANTS: &[&str] = &["OneOwner", "ReplayReflectsCut", "NoResurrection", "RecoveredIntact", "Retained",
                              "NoConflict", "HistoryNotReused", "InTenureCapacity", "RefusalChangesNothing",
                              "UncertifiedBounded", "DroppedNeverReturns", "UnnamedHoldsNothing", "ColdOpenIsEmpty",
                              "ClosedEndExact", "NoLateReturn", "DamageFromFault", "LostBlockReported",
                              "LandingsWithinRun"];

/// Two searches part the free scheduler's schedules by the unit of the run's first entry, so together they check
/// `safety` on every schedule up to the family's bound. `suffix-safety` checks it at [`SEARCH_BOUND`].
const HALVES: [(&str, &str, u8); 2] = [
    ("first-entry-on-unit-one-safety", "firstOnUnitOne", 1),
    ("first-entry-on-unit-two-safety", "firstOnUnitTwo", 2),
];

/// The searches that take a deadline of [`LARGER_SECONDS`] in the place of the runner's.
const LARGER: [&str; 6] = [
    "suffix-first-entry-on-unit-one-safety",
    "suffix-first-entry-on-unit-two-safety",
    "suffix-chain-one-safety",
    "suffix-chain-two-safety",
    "suffix-closed-first-entry-on-unit-one-safety",
    "suffix-closed-first-entry-on-unit-two-safety",
];
const LARGER_SECONDS: u64 = 5400;

/// A cap that binds inside one tenure.
const TIGHT: &[(&str, &str)] = &[("UNCERTIFIED", "2")];

const WITNESSES: &[&str] = &[
    "witnessRecovered",
    "witnessDamage",
    "witnessRefused",
    "witnessWrapped",
    "witnessFallBack",
    "witnessColdOpen",
    "witnessTwoLate",
];

/// The parts of a recipe in turn order.
type Recipe = &'static [&'static [&'static str]];
type Pairs = &'static [(&'static str, &'static str)];

const FILL_X: &str = "fill(1, 1, false)";
const FILL_Y: &str = "fill(2, 2, false)";
const COMPLETE: &str = "nondet b = pending.oneOf() complete(b)";
const EVICT_X: &str = "nondet r = live.filter(x => x.key == 1).oneOf() evict(r)";
const REPLACE_X: &str = "nondet r = live.oneOf() replace(r, 2, true)";
const LOAD_LATE: &str = "nondet b = pending.oneOf() load(Set(b))";
const LAND: &str = "nondet b = pending.oneOf() land(b)";
const LAND_1: &str = "nondet b = pending.filter(b => b.lsn == 1).oneOf() land(b)";
const LAND_2: &str = "nondet b = pending.filter(b => b.lsn == 2).oneOf() land(b)";
const LAND_3: &str = "nondet b = pending.filter(b => b.lsn == 3).oneOf() land(b)";
const PUBLISHED_X: &[&str] = &[FILL_X, "seal", COMPLETE, "publish"];
const EVICT_SEALED: &[&str] = &[EVICT_X, "seal"];

/// The recipe inserts X and replaces it on unit 2 by a record that spans LSNs 1 and 2; both blocks become
/// durable and certified, and a fill of key 2 takes X's released unit in the open block after an extension.
#[rustfmt::skip]
const SPLIT_TOMB: &[&str] = &[FILL_X, "seal", COMPLETE, REPLACE_X, "seal", COMPLETE, COMPLETE, "certify", "extend",
                              "fill(2, 1, false)"];
const SPLIT_TOMB_OUTCOME: &str =
    "damage and recovered.exists(r => r.id == 1 and payload.get(r.unit) != r.id)";
#[rustfmt::skip]
const WRAP_REFUSED: &[&str] = &[FILL_X, "seal", COMPLETE, "lose", "recover", FILL_Y, "seal", COMPLETE, EVICT_X];
const CAP_HEAD: &[&str] = &[FILL_X, "seal", COMPLETE, FILL_Y, "seal", COMPLETE, EVICT_X];
#[rustfmt::skip]
const COLD_ROOT: &[&str] = &[FILL_X, "seal", COMPLETE, FILL_Y, "seal", COMPLETE, "certify", "corrupt(1)", "lose"];
const LATE_REMOVE: &[&str] = &[FILL_X, "seal", COMPLETE, EVICT_X, "seal", "lose"];
const CLOSED_ON_LATE: Recipe = &[LATE_REMOVE, &[LOAD_LATE, "raiseEnd", "openSuffix"]];
#[rustfmt::skip]
const SPLIT_LATE: &[&str] = &["fill(1, 1, true)", "seal", "nondet b = pending.filter(b => b.lsn == 0).oneOf() land(b)",
                              "lose", LOAD_LATE, "raiseEnd", "openSuffix", LAND];
const TWO_UNCERTIFIED: &[&str] = &[FILL_X, "seal", COMPLETE, FILL_Y, "seal", COMPLETE];
/// X leaves, and a fill of its key takes the other unit while X's REMOVE waits in block 1: blocks 1 and 2 are pending.
#[rustfmt::skip]
const REFILLED_X: &[&str] = &[FILL_X, "seal", COMPLETE, EVICT_X, "seal", "fill(1, 2, false)", "seal"];
const COLD: Recipe = &[COLD_ROOT, &["fallBack", "recover"]];
#[rustfmt::skip]
const COLD_REMOVED: Recipe = &[PUBLISHED_X, &[EVICT_X, "seal", COMPLETE, FILL_Y, "seal", COMPLETE, "certify",
                                              "corrupt(2)", "lose", "fallBack", "recover"]];

/// The third field specifies the predicate each run's final state must satisfy.
#[rustfmt::skip]
const RUNS: &[(&str, Recipe, &str)] = &[
    ("tombLost", &[PUBLISHED_X, EVICT_SEALED, &["lose", "recover"]],
     "recovered.size() == 1 and recovered.forall(r => r.key == 1) and not(damage)"),
    ("replaceOther", &[PUBLISHED_X, &[REPLACE_X, "seal",
                                      "nondet b = pending.filter(b => b.recs.length() == 1).oneOf() land(b)", "lose", "recover"]],
     "recovered.size() == 1 and recovered.forall(r => r.key == 1 and r.unit == 1) and not(damage)"),
    ("replaceWhole", &[PUBLISHED_X, &[REPLACE_X, "seal", "nondet b = pending.filter(b => b.lsn == 1).oneOf() complete(b)",
                                      COMPLETE, "lose", "recover"]],
     r#"recovered.size() == 1 and recovered.forall(r => r.key == 1 and r.unit == 2 and r.kind == "rep")"#),
    ("removeLostInsertRetained", &[PUBLISHED_X, &[EVICT_X, "seal", COMPLETE, "certify", "fill(2, 1, false)", "seal",
                                                  COMPLETE, "corrupt(1)", "lose", "recover"]],
     "damage and recovered.size() == 1 and recovered.forall(r => r.key == 1) and not(conflict)"),
    ("splitCut", &[&["fill(1, 1, true)", "seal", "nondet b = pending.filter(b => b.lsn == 0).oneOf() land(b)", "lose",
                    "recover"]],
     "recovered.size() == 0 and not(damage)"),
    ("midRegion", &[&[FILL_X, "seal", COMPLETE, FILL_Y, "seal", COMPLETE, "publish",
                     "nondet r = live.filter(x => x.key == 2).oneOf() evict(r)", "seal", COMPLETE, "lose", "recover"]],
     "cut == 2 and recovered.size() == 1 and recovered.forall(r => r.key == 1) and supersededIds.size() == 0"),
    ("logFull", &[&[FILL_X, "seal", COMPLETE, FILL_Y, "seal", COMPLETE, EVICT_X, "seal", COMPLETE, FILL_X, "extend",
                   FILL_X]],
     r#"ev == "fill" and lsnHead == 3 and open.length() == 1 and reserved == 4 and live.size() == 2"#),
    ("chainABC", &[&[FILL_X, "seal", COMPLETE, "lose", "recover", FILL_Y, "seal", "lose", "recover"]],
     "recovered.size() == 1 and recovered.forall(r => r.key == 1) and session == 6 and chain.length() == 2"),
    ("ringReuse", &[PUBLISHED_X, &["lose", "recover", EVICT_X, "seal", COMPLETE, "fill(1, 2, false)", "seal", COMPLETE,
                                   "lose", "recover"]],
     "replaced == 0 and lsnHead == 5 and recovered.size() == 1 and recovered.forall(r => r.unit == 2)"),
    ("wrapRefused", &[WRAP_REFUSED],
     r#"ev == "refusedRange" and lsnHead == 4 and reserved == 4 and capacity == 4 and live.size() == 2"#),
    ("sameLevelDamage", &[&[FILL_X, "seal", COMPLETE, EVICT_X, "seal", COMPLETE, "certify", "fill(2, 1, false)", "seal",
                           COMPLETE, "corrupt(1)", "lose", "recover"]],
     "damage and recovered.size() == 1 and recovered.forall(r => r.key == 1) and droppedIds.size() == 1"),
    ("frontierBehindHole", &[PUBLISHED_X, &[FILL_Y, "seal", EVICT_X, "seal",
                                            "nondet b = pending.filter(b => b.lsn == 2).oneOf() land(b)", "lose", "recover"]],
     "not(damage) and recovered.size() == 1 and recovered.forall(r => r.id == 1) and excludedIds == Set() \
      and droppedIds == Set()"),
    ("crossLevelDamage", &[PUBLISHED_X, &[EVICT_X, "seal", COMPLETE, "certify", "lose", "recover", "fill(2, 1, false)",
                                          "seal", COMPLETE, "corrupt(1)", "lose", "recover"]],
     "recovered.size() == 1 and recovered.forall(r => r.key == 2) and supersededIds.size() == 1 and not(conflict)"),
    ("exhaustedSuccessor", &[&[FILL_X, "seal", COMPLETE, "extend", FILL_Y, "seal", COMPLETE, EVICT_X, "seal", COMPLETE,
                              "nondet r = live.oneOf() evict(r)", "seal", COMPLETE, "lose", "recover", FILL_X, "publish",
                              "extend", FILL_X]],
     r#"ev == "fill" and lsnHead == 4 and capacity == 8 and open.length() == 1"#),
    ("staleUnit", &[PUBLISHED_X, &[FILL_Y, "seal", "lose", "recover", FILL_Y, "seal", COMPLETE, "lose", "recover"]],
     "recovered.size() == 2 and recovered.forall(r => r.unit != 2 or r.id == 3)"),
    ("publishAfterRecordedRemoval", &[&[FILL_X, "seal", COMPLETE, "startPass", EVICT_X, "seal", COMPLETE,
                                       "fill(2, 1, false)", "seal", COMPLETE, "publishPass", "lose", "recover"]],
     "cut == 1 and base.exists(r => r.key == 1) and recovered.size() == 1 \
      and recovered.forall(r => r.key == 2 and r.unit == 1) and excludedIds == Set(1)"),
    ("uncertifiedCap", &[CAP_HEAD, &["certify", EVICT_X]],
     r#"ev == "evict" and certified == 2 and lsnHead == 2 and open.length() == 1"#),
    ("damagedTombReused", &[CLOSED_ON_LATE[0], CLOSED_ON_LATE[1],
                            &[LAND, "corrupt(1)", "publish", "lose", "recover", FILL_Y, "seal", COMPLETE,
                              "nondet r = live.filter(x => x.key == 2).oneOf() evict(r)", "seal", LAND, "lose", "recover"]],
     "replaced == 1 and not(damage) and recovered.size() == 1 and recovered.exists(r => r.key == 1 and payload.get(r.unit) == r.id)"),
    ("splitTombFirstDamaged", &[SPLIT_TOMB, &["corrupt(1)", "lose", "recover"]], SPLIT_TOMB_OUTCOME),
    ("splitTombLastDamaged", &[SPLIT_TOMB, &["corrupt(2)", "lose", "recover"]], SPLIT_TOMB_OUTCOME),
    ("removedAgain", &[CLOSED_ON_LATE[0], CLOSED_ON_LATE[1], &[LAND, EVICT_X, "seal", "lose", "recover"]],
     "witnessClosedBlock and not(damage) and recovered.size() == 1 and recovered.exists(r => r.id == 1 and payload.get(r.unit) == r.id)"),
    ("coldFallback", COLD,
     concat!(r#"ev == "coldOpen" and recovered.size() == 0 and live.size() == 0 and not(damage) "#,
             "and base.size() == 0 and chain.length() == 0 and not(named) and cut == 3 and dropFloor == 3 ",
             "and session == 6")),
    ("coldFallbackRemovedKey", COLD_REMOVED,
     r#"ev == "coldOpen" and recovered.size() == 0 and tombstoned(1) and dropFloor == 3"#),
    ("coldThenWarm", &[COLD_ROOT, &["fallBack", "recover", FILL_X, "seal", COMPLETE, "publish", "lose", "recover"]],
     concat!(r#"ev == "recover" and recovered.size() == 1 and recovered.forall(r => r.id == 3 and r.key == 1) "#,
             "and not(damage) and named and session == 8")),
    ("coldAgain", &[COLD_ROOT, &["fallBack", "recover", FILL_X, "seal", COMPLETE, "lose", "recover"]],
     concat!(r#"ev == "coldOpen" and recovered.size() == 0 and live.size() == 0 and chain.length() == 0 "#,
             "and not(named) and not(damage) and cut == 6 and dropFloor == 3 and session == 8")),
    ("fallBackUnnames", &[COLD_ROOT, &["fallBack"]],
     concat!(r#"ev == "fallBack" and phase == "dropped" and not(named) and base.size() == 0 "#,
             "and chain.length() == 0 and cut == 3 and session == 4")),
    ("stopBetweenWrites", &[LATE_REMOVE, &[LOAD_LATE, "raiseEnd", "lose", LAND, "recover"]],
     concat!("recovered.size() == 0 and excludedIds == Set(1) and not(damage) and session == 6 ",
             "and chain.length() == 1 and chain[0].certified == 2")),
    ("splitAtClosedEnd", &[SPLIT_LATE, &["lose", "recover"]],
     "witnessClosedBlock and not(damage) and recovered.size() == 0 and chain[0].certified == 1"),
    ("damageBelowClosedEnd", &[&[FILL_X, "seal", COMPLETE, "lose", "recover", "corrupt(0)", "lose", "recover"]],
     r#"damage and phase == "refused" and recovered.size() == 0 and live == Set() and chain.length() == 2"#),
    ("landBeforeRaise", &[LATE_REMOVE, &[LOAD_LATE, LAND, "raiseEnd", "openSuffix", "lose", "recover"]],
     "witnessClosedBlock and not(damage) and chain[0].certified == 1 and recovered.size() == 1 and recovered.forall(r => r.id == 1)"),
    ("wholeBehindDamage", &[TWO_UNCERTIFIED, &["corrupt(0)", "lose", "recover"]],
     r#"damage and phase == "refused" and live == Set() and chain.length() == 1 and chain[0].certified == 0"#),
    ("damagedTail", &[TWO_UNCERTIFIED, &["corrupt(1)", "lose", "recover"]],
     "not(damage) and chain[0].certified == 1 and recovered.size() == 1 and recovered.forall(r => r.id == 1)"),
    ("appenderWrap", &[&[FILL_X, "seal", COMPLETE, "certify", FILL_Y, "seal", COMPLETE, "publish", "lose", "recover",
                          EVICT_X, "seal", COMPLETE, FILL_X, "seal", COMPLETE, "lose", "recover"]],
     concat!(r#"ev == "recover" and replaced == 0 and cut == 2 and start == 6 and reserved == 6 and not(damage) "#,
             "and recovered.map(r => r.id) == Set(2, 3) and excludedIds == Set(1)")),
    ("refillTombLanded", &[REFILLED_X, &[LAND_1, "lose", "recover"]],
     r#"ev == "recover" and not(damage) and recovered == Set() and excludedIds == Set(1) and nextId == 3"#),
    ("refillNeitherLanded", &[REFILLED_X, &["lose", "recover"]],
     concat!(r#"ev == "recover" and not(damage) and recovered.map(r => (r.id, r.key, r.unit)) == Set((1, 1, 1)) "#,
             "and excludedIds == Set() and nextId == 3")),
];

const RUN_SETTINGS: &[(&str, Pairs)] = &[("uncertifiedCap", TIGHT)];

#[rustfmt::skip]
const SKIP_HOLES: (&str, &str) = (r#"lsns(ks._2).filter(l => l < firstHole(ks._2))).filter(r => r.kind != "rem")"#,
                                  r#"lsns(ks._2)).filter(r => r.kind != "rem")"#);
const LOADED: &str = "val loaded = candidates.filter(p => candidates.forall(q => q == p or q._2.unit != p._2.unit or q._1 < p._1))";
const EXCLUDED: &str = r#"acc.union(recordsOf(ks._2, lsns(ks._2)).filter(r => r.kind != "ins").map(r => (ks._1, r.old))))"#;
#[rustfmt::skip]
const RELEASE_EARLY: &[(&str, &str)] = &[("        held' = held.union(Set(r.unit)), removedIds' = removedIds.union(Set(r.id)),",
                                          "        held' = held, removedIds' = removedIds.union(Set(r.id)),")];
const DROP: &str = "base' = Set(), cut' = reserved, chain' = [],";
const KEEPS_CHAIN: &str = concat!(
    "base' = Set(), cut' = cut, ",
    "chain' = chain.append({ session: session, start: start, certified: certified, end: reserved }),"
);
const UNNAME: (&str, &str) = ("    named' = false,", "    named' = named,");
const TOMB_BLOCKS: &str = "damagedLsns.contains(t._1) or damagedLsns.contains(t._2)";
const OUTSTANDING: &str = "def outstanding(b: Block): bool = b.lsn < durable + RUN";
const LATER_COMMAND: &str = "l > hole and valid(sfx, l) and blockAt(l).command > hole";
/// Blocks 1, 2 and 3 are sealed behind the durable end 1: one more than a command carries.
const THREE_PENDING: &[&str] = &[FILL_Y, "seal", EVICT_X, "seal", "extend", EVICT_Y, "seal"];

/// Each mutant uses the second field's run settings and default recipe. The third field names the property
/// the mutant must violate.
#[rustfmt::skip]
const MUTANTS: &[(&str, &str, &str, Pairs)] = &[
    ("skip-holes", "sameLevelDamage", "NoConflict", &[SKIP_HOLES]),
    ("blind-skip", "sameLevelDamage", "OneOwner", &[SKIP_HOLES, (LOADED, "val loaded = candidates")]),
    ("partial-record", "replaceOther", "Retained",
     &[("ls.filter(l => whole(sfx, l))", "ls.filter(l => valid(sfx, l))")]),
    ("no-exclusion", "midRegion", "NoResurrection", &[(EXCLUDED, "acc)")]),
    ("frontier-before-hole", "frontierBehindHole", "NoResurrection",
     &[(EXCLUDED, r#"acc.union(recordsOf(ks._2, lsns(ks._2).filter(l => l < firstHole(ks._2))).filter(r => r.kind != "ins").map(r => (ks._1, r.old))))"#)]),
    ("withhold-across-levels", "crossLevelDamage", "Retained",
     &[("q._2.unit != p._2.unit or q._1 < p._1))", "q._2.unit != p._2.unit))")]),
    ("wrap-before-floor", "wrapRefused", "HistoryNotReused",
     &[("val capacityNext = (if (floor < reserved) floor else reserved) + J", "val capacityNext = reserved + J")]),
    ("rebase-past-start", "tombLost", "InTenureCapacity",
     &[("capacity' = room(lower(c, moved), durable)", "capacity' = c + J")]),
    ("recover-installs-nothing", "tombLost", "ReplayReflectsCut",
     &[(LOADED, "val loaded = candidates.filter(p => false)")]),
    ("drop-intact", "staleUnit", "Retained",
     &[(r#"recordsOf(ks._2, lsns(ks._2).filter(l => l < firstHole(ks._2))).filter(r => r.kind != "rem")"#,
        r#"recordsOf(ks._2, lsns(ks._2).filter(l => l < firstHole(ks._2) and l < 3)).filter(r => r.kind != "rem")"#)]),
    ("refusal-writes", "wrapRefused", "RefusalChangesNothing",
     &[("sameRecord, sameLive, phase' = phase }",
        "sameRecord, live' = Set(), ever' = ever, nextId' = nextId, held' = held, payload' = payload, \
         sameGhost, phase' = phase }")]),
    ("release-before-durable", "tombLost", "RecoveredIntact", RELEASE_EARLY),
    ("fallback-keeps-base", "coldFallbackRemovedKey", "NoResurrection",
     &[(DROP, "base' = base, cut' = reserved, chain' = [],"), UNNAME]),
    ("fallback-keeps-chain", "coldFallback", "DroppedNeverReturns", &[(DROP, KEEPS_CHAIN), UNNAME]),
    ("fallback-leaves-suffix", "fallBackUnnames", "UnnamedHoldsNothing", &[(DROP, KEEPS_CHAIN)]),
    ("cold-open-reloads-durable", "coldAgain", "ColdOpenIsEmpty",
     &[(RECOVERED_DAMAGE, "recovered' = if (cold) durableLive else loaded.map(p => p._2), damage' = damaged,"),
       ("live' = installed, ever' = ever,", "live' = if (cold) durableLive else installed, ever' = ever,")]),
    ("cut-at-publish", "publishAfterRecordedRemoval", "RecoveredIntact",
     &[("cut' = passCut, base' = passBase,", "cut' = lsnHead, base' = passBase,")]),
    ("cap-skipped", "uncertifiedCap", "UncertifiedBounded",
     &[("last < reserved and last < certified + UNCERTIFIED", "last < reserved")]),
    ("release-beside-damage", "tombLost", "RecoveredIntact", RELEASE_EARLY),
    ("tomb-first-block-unread", "splitTombFirstDamaged", "RecoveredIntact",
     &[(TOMB_BLOCKS, "damagedLsns.contains(t._2)")]),
    ("tomb-last-block-unread", "splitTombLastDamaged", "RecoveredIntact",
     &[(TOMB_BLOCKS, "damagedLsns.contains(t._1)")]),
    ("forgets-damaged-tombstone", "removedAgain", "RecoveredIntact",
     &[("tombAt.get(id)._2 < end", "tombAt.get(id)._2 < 0")]),
    ("open-tail", "removedAgain", "ClosedEndExact",
     &[("sfx.end else sfx.certified", "sfx.end else sfx.end")]),
    ("record-read-past-the-closed-end", "splitAtClosedEnd", "ClosedEndExact",
     &[("(lsns(sfx).contains(l + 1) and valid(sfx, l + 1))", "valid(sfx, l + 1)")]),
    ("own-suffix-with-no-raised-end", "removedAgain", "ClosedEndExact", &[("val paid = owed == 0", "val paid = true")]),
    ("end-past-hole", "chainABC", "ClosedEndExact",
     &[("else firstInvalid(last(suffixes))\n", "else firstInvalid(last(suffixes)) + 1\n")]),
    ("end-read-again-at-the-write", "removedAgain", "ClosedEndExact",
     &[("chain' = raised(chain, owed)", "chain' = raised(chain, firstInvalid(last(chain)))")]),
    ("closed-insert-skipped", "chainABC", "ClosedEndExact",
     &[(r#".filter(r => r.kind != "rem").map(r => (ks._1, r))"#,
        r#".filter(r => r.kind != "rem" and ks._1 == suffixes.length()).map(r => (ks._1, r))"#)]),
    ("load-ignores-its-damage", "damageBelowClosedEnd", "ClosedEndExact",
     &[("val refused = damaged", "val refused = false")]),
    ("refused-load-writes-an-end", "damageBelowClosedEnd", "ClosedEndExact",
     &[("chain' = if (opens and end > 0) raised(suffixes, end)", "chain' = if (writes and end > 0) raised(suffixes, end)")]),
    ("reader-by-distance", "wholeBehindDamage", "LostBlockReported",
     &[(LATER_COMMAND, "l >= hole + RUN and valid(sfx, l)")]),
    ("reader-takes-own-command", "frontierBehindHole", "DamageFromFault",
     &[("blockAt(l).command > hole", "blockAt(l).command >= hole")]),
    ("removals-behind-tail", "frontierBehindHole", "NoLateReturn",
     &[("lsns(sfx).filter(l => l < firstInvalid(sfx) or damagedAt(sfx))", "lsns(sfx)")]),
    ("command-past-run", "frontierBehindHole", "LandingsWithinRun", &[(OUTSTANDING, "def outstanding(b: Block): bool = b.lsn < durable + RUN + 1")]),
    ("block-names-itself", "frontierBehindHole", "DamageFromFault",
     &[("else { ...b, command: durable }", "else { ...b, command: b.lsn }")]),
];

/// A mutant listed here follows this recipe in place of its run's.
#[rustfmt::skip]
const MUTANT_RECIPES: &[(&str, Recipe)] = &[
    ("wrap-before-floor", &[WRAP_REFUSED, &["seal", COMPLETE]]),
    ("rebase-past-start", &[PUBLISHED_X]),
    ("cap-skipped", &[CAP_HEAD, &["seal"]]),
    ("release-before-durable", &[PUBLISHED_X, EVICT_SEALED, &["fill(2, 1, false)", "seal",
                                                              "nondet b = pending.filter(b => b.lsn == 2).oneOf() land(b)",
                                                              "lose", "recover"]]),
    ("release-beside-damage", &[&[FILL_X, "seal", COMPLETE, "certify", "publish", EVICT_X, "seal", "fill(1, 1, false)",
                                  "corrupt(0)", "lose", "recover"]]),
    ("forgets-damaged-tombstone", &[&[FILL_X, "seal", COMPLETE, EVICT_X, "seal", COMPLETE, "certify",
                                      "fill(2, 1, false)", "lose", "recover", "corrupt(1)", "lose", "recover"]]),
    ("open-tail", &[CLOSED_ON_LATE[0], CLOSED_ON_LATE[1], &[LAND, "lose", "recover"]]),
    ("record-read-past-the-closed-end", &[SPLIT_LATE, &["lose", "recover"]]),
    ("own-suffix-with-no-raised-end", &[&[FILL_X, "seal", COMPLETE, "lose", "load(Set())", "openSuffix", "lose",
                                          "recover"]]),
    ("end-past-hole", &[&[FILL_X, "seal", COMPLETE, "lose", "recover"]]),
    ("end-read-again-at-the-write", &[LATE_REMOVE, &[LOAD_LATE, LAND, "raiseEnd", "openSuffix", "lose", "recover"]]),
    ("closed-insert-skipped", &[&[FILL_X, "seal", COMPLETE, "lose", "recover", "lose", "recover"]]),
    ("refused-load-writes-an-end", &[&[FILL_X, "seal", COMPLETE, "lose", "recover", FILL_Y, "seal", COMPLETE, "corrupt(0)",
                                       "lose", "recover"]]),
    ("frontier-before-hole", &[PUBLISHED_X, &[FILL_Y, "seal", COMPLETE, "certify", EVICT_X, "seal", COMPLETE, "corrupt(1)",
                                              "lose", "recover"]]),
    ("removals-behind-tail", &[PUBLISHED_X, &[FILL_Y, "seal", EVICT_X, "seal", LAND_2, "lose", "recover", "lose",
                                              "recover"]]),
    ("command-past-run", &[PUBLISHED_X, THREE_PENDING, &[LAND_3]]),
];

#[rustfmt::skip]
const DRAINED: &[&str] = &[FILL_X, "seal", COMPLETE, FILL_Y, "seal", "stopFills", "publish", EVICT_X, "seal",
                           COMPLETE, COMPLETE, "certify", "stopMutations"];
#[rustfmt::skip]
const PENDING_REMOVE: &[&str] = &[FILL_X, "seal", COMPLETE, "certify", "stopFills", "publish", EVICT_X, "seal",
                                  "stopMutations"];

const SUFFIX_REPLAYED: &str = concat!(
    r#"ev == "handoffRecover" and recovered == prior._1 and not(damage) and cut == 1 "#,
    "and base.map(r => r.id) == Set(1) and recovered.map(r => r.id) == Set(2) and excludedIds == Set(1)"
);

/// The exit publishes X at cut 1 and seals X's REMOVE above it in block 1, whose write is pending.
const DRAIN_PUBLISHED: &[&str] = &[
    FILL_X,
    "seal",
    COMPLETE,
    "stopFills",
    "publish",
    EVICT_X,
    "seal",
];

#[rustfmt::skip]
const CERTIFIED_BEHIND_STOP: &[&str] = &[FILL_X, "seal", COMPLETE, "certify", FILL_Y, "seal", "extend", COMPLETE,
    "stopFills", "publish", EVICT_X, "seal", "stopMutations", COMPLETE, "certify"];
#[rustfmt::skip]
const HANDOFF_RUNS: &[(&str, Recipe, &str)] = &[
    ("handoffCutExact", &[DRAINED, &["transfer", "recover"]],
     r#"ev == "handoffRecover" and recovered == prior._1 and recovered.size() == 1 and recovered.forall(r => r.key == 2) and not(damage) and excludedIds == Set(1)"#),
    ("handoffCutDamageReported", &[DRAINED, &["transfer", "corrupt(2)", "recover"]],
     r#"ev == "handoffRecover" and damage and recovered != prior._1"#),
    ("handoffLostDuringDrain", &[DRAIN_PUBLISHED, &["lose", "recover"]],
     r#"ev == "recover" and recovered.size() == 1 and recovered.forall(r => r.key == 1)"#),
    ("handoffResumeAdmitsFill", &[&["stopFills", "resumeDrain", FILL_X]],
     r#"ev == "fill" and phase == "serving" and open.length() == 1"#),
    ("handoffSealed", &[CERTIFIED_BEHIND_STOP, &["transfer"]],
     concat!(r#"phase == "transferred" and cut == 2 and certified == 3 and base.map(r => r.id) == Set(1, 2) "#,
             "and live.map(r => r.id) == Set(2)")),
    ("handoffOnEarlierPublish", &[&[FILL_X, "seal", COMPLETE, "certify", "publish", FILL_Y, "seal", COMPLETE,
                                    "stopFills", EVICT_X, "seal", "stopMutations", COMPLETE, "certify", "transfer",
                                    "recover"]], SUFFIX_REPLAYED),
    ("handoffPassUnderWay", &[&[FILL_X, "seal", COMPLETE, "startPass", FILL_Y, "seal", COMPLETE, "stopFills", EVICT_X,
                                "seal", "publishPass", "stopMutations", COMPLETE, "certify", "transfer", "recover"]],
     SUFFIX_REPLAYED),
];

#[rustfmt::skip]
const UNSEALED: &[&str] = &[FILL_X, "seal", COMPLETE, "certify", "stopFills", "publish", EVICT_X, "stopMutations"];
const SEALS_OPEN: (&str, &str) = (
    "    val sealed = open.length() == 0",
    "    val sealed = true",
);
const STANDING: &str = r#"phase == "fillsStopped" and named and cut >= start and passCut < 0"#;
const ANY_CHECKPOINT: (&str, &str) = (
    STANDING,
    r#"phase == "fillsStopped" and named and passCut < 0"#,
);
const LEAVES_PASS: (&str, &str) = (
    STANDING,
    r#"phase == "fillsStopped" and named and cut >= start"#,
);
const CERTIFIED_HEAD: &str = "val certifiedThroughHead = certified == lsnHead";
const SKIPS_CERTIFY: (&str, &str) = (CERTIFIED_HEAD, "val certifiedThroughHead = true");
const RECOVERED_DAMAGE: &str = "recovered' = loaded.map(p => p._2), damage' = damaged,";

const STOPPED: &[&str] = &["stopFills", "stopMutations"];

/// The line of `transfer` that keeps the record, which stands once in the first module.
const KEEPS_RECORD: &str = "      sameRecord, sameLive,";
/// The writes of `sameRecord` with one chain, one cut and one checkpoint in place of the record's own.
macro_rules! record_writes {
    ($chain:literal, $cut:literal, $base:literal) => {
        concat!(
            "chain' = ",
            $chain,
            ", owed' = owed, applied' = applied, departed' = departed, cut' = ",
            $cut,
            ", base' = ",
            $base,
            ", passCut' = passCut, passBase' = passBase, recovered' = recovered, damage' = damage, ",
            "conflict' = conflict, excludedIds' = excludedIds, supersededIds' = supersededIds, ",
            "droppedIds' = droppedIds, session' = session, named' = named, ",
            "drainPublished' = drainPublished"
        )
    };
}
/// The line of `KEEPS_RECORD` with those writes.
macro_rules! transfer_writes {
    ($chain:literal, $cut:literal, $base:literal) => {
        concat!("      ", record_writes!($chain, $cut, $base), ", sameLive,")
    };
}
const MOVES_CUT: Pairs = &[(KEEPS_RECORD, transfer_writes!("chain", "lsnHead", "base"))];
const DROPS_CHECKPOINT: Pairs = &[(KEEPS_RECORD, transfer_writes!("chain", "cut", "Set()"))];
/// In its recipe the write lowers a standing cut after recovery. It leaves the exit's own publish unchanged.
const LOWERS_STANDING_CUT: Pairs = &[(
    KEEPS_RECORD,
    transfer_writes!(
        "chain",
        "if (origin > 0 and not(drainPublished)) start else cut",
        "base"
    ),
)];
/// The dropped suffix ends at or below the cut, so a recovery would skip it even if kept and load the same membership.
/// The model alone hands such a chain over: the code runs a pass of its own over a predecessor's checkpoint.
const DROPS_CHAIN: Pairs = &[(KEEPS_RECORD, transfer_writes!("[]", "cut", "base"))];
/// The fallback asks for no damage.
const DROPS_UNDAMAGED: Pairs = &[(
    r#"named, damaged, tick("fallBack")"#,
    r#"named, tick("fallBack")"#,
)];
const CERTIFY_MOVES_SEALED_CUT: Pairs = &[(
    r#"tick("certify"), phase' = phase, sameLog, sameRecord,"#,
    concat!(
        r#"tick("certify"), phase' = phase, sameLog, "#,
        record_writes!(
            "chain",
            r#"if (phase == "sealed") lsnHead else cut"#,
            "base"
        ),
        ","
    ),
)];

#[rustfmt::skip]
const HANDOFF_MUTANTS: &[(&str, &str, Recipe, Pairs)] = &[
    ("transfer-before-certify", "HandoffCutIsExact", &[PENDING_REMOVE, &["transfer", "recover"]], &[SKIPS_CERTIFY]),
    ("transfer-at-durable-head", "TransferAtCertifiedHead", &[PENDING_REMOVE, &[COMPLETE, "transfer"]],
     &[(CERTIFIED_HEAD, "val certifiedThroughHead = durable == lsnHead")]),
    ("transfer-below-head", "HandoffCutIsExact", &[PENDING_REMOVE, &["transfer", "recover"]],
     &[(CERTIFIED_HEAD, "val certifiedThroughHead = certified == durable")]),
    ("transfer-unsealed", "HandoffCutIsExact", &[UNSEALED, &["transfer", "recover"]], &[SEALS_OPEN]),
    ("transfer-with-open-block", "TransferAtCertifiedHead", &[UNSEALED, &["transfer"]], &[SEALS_OPEN]),
    ("transfer-before-publish", "TransferNamesOwnCheckpoint",
     &[&[FILL_X, "seal", COMPLETE, "lose", "recover", "stopFills", "stopMutations", "transfer"]], &[ANY_CHECKPOINT]),
    ("fill-after-stop", "TransferFollowsPublish",
     &[&["stopFills", "publish", FILL_X, "seal", COMPLETE, "certify", "stopMutations", "transfer"]],
     &[(r#"phase == "serving", open.length() == 0, not(owned.contains(u)), live.forall(x => x.key != k),"#,
        "appending, open.length() == 0, not(owned.contains(u)), live.forall(x => x.key != k),")]),
    ("transfer-before-certify-reports-damage", "HandoffCutIsExact", &[PENDING_REMOVE, &["transfer", "recover"]],
     &[SKIPS_CERTIFY, (RECOVERED_DAMAGE, "recovered' = loaded.map(p => p._2), damage' = true,")]),
    ("handoff-damage-unreported", "HandoffCutIsExact", &[DRAINED, &["transfer", "corrupt(2)", "recover"]],
     &[(RECOVERED_DAMAGE, "recovered' = loaded.map(p => p._2), damage' = false,")]),
    ("standing-insert-uncertified", "HandoffCutIsExact",
     &[&[FILL_Y, "seal", COMPLETE, "publish", FILL_X, "seal"], STOPPED, &["transfer", "recover"]], &[SKIPS_CERTIFY]),
    ("standing-removal-uncertified", "HandoffCutIsExact",
     &[PUBLISHED_X, EVICT_SEALED, STOPPED, &["transfer", "recover"]], &[SKIPS_CERTIFY]),
    ("standing-unsealed", "HandoffCutIsExact",
     &[PUBLISHED_X, &["certify", EVICT_X], STOPPED, &["transfer", "recover"]], &[SEALS_OPEN]),
    ("standing-leaves-pass", "TransferNamesOwnCheckpoint",
     &[PUBLISHED_X, &[FILL_Y, "seal", COMPLETE, "certify", "startPass"], STOPPED, &["transfer"]], &[LEAVES_PASS]),
    ("transfer-moves-cut", "HandoffCutIsExact", &[DRAINED, &["transfer", "recover"]], MOVES_CUT),
    ("transfer-moves-cut-at-transfer", "TransferKeepsRecord", &[DRAINED, &["transfer"]], MOVES_CUT),
    ("transfer-drops-checkpoint", "HandoffCutIsExact", &[DRAINED, &["transfer", "recover"]], DROPS_CHECKPOINT),
    ("transfer-drops-checkpoint-at-transfer", "TransferKeepsRecord", &[DRAINED, &["transfer"]], DROPS_CHECKPOINT),
    ("transfer-lowers-standing-cut", "TransferKeepsRecord",
     &[&["lose", "recover", FILL_X, "seal", COMPLETE, "certify", "publish"], STOPPED, &["transfer"]],
     LOWERS_STANDING_CUT),
    ("transfer-drops-chain", "TransferKeepsRecord",
     &[DRAIN_ROOT, &["fill(2, 2, true)", "seal", "publish", "lose", "recover"], STOPPED, &["transfer"]], DROPS_CHAIN),
    ("certify-moves-sealed-cut", "TransferKeepsRecord", &[CERTIFIED_BEHIND_STOP], CERTIFY_MOVES_SEALED_CUT),
    ("drain-loss-drop-without-damage", "DrainLossAccountsDamage", &[DRAIN_PUBLISHED, &["lose", "fallBack"]],
     DROPS_UNDAMAGED),
    ("drain-loss-drop-behind-older-damage", "DrainLossAccountsDamage",
     &[DRAIN_PUBLISHED, &["corrupt(0)", "lose", "fallBack"]], DROPS_UNDAMAGED),
    ("drain-loss-with-open-block", "DrainLossAccountsDamage", &[UNSEALED, &["lose", "recover"]], &[SEALS_OPEN]),
];

const CHAIN: &str = "suffix-chain-";
const CHAIN_TURNS: usize = 12;
const ONE_BLOCK_RESERVES: (&str, &str) = ("pure val RESERVE = 3", "pure val RESERVE = 1");

struct Chain {
    name: &'static str,
    root: &'static [&'static str],
    one_block_reserves: bool,
    witness: &'static str,
}

#[rustfmt::skip]
const CHAINS: &[Chain] = &[
    Chain {
        name: "one",
        root: &[FILL_X, "seal", COMPLETE, EVICT_X, "seal", FILL_Y, "seal", "lose"],
        one_block_reserves: false,
        witness: "witnessClosedBlock",
    },
    Chain {
        name: "two",
        root: &[FILL_X, "seal", COMPLETE, "lose", "recover", EVICT_X, "seal", "lose"],
        one_block_reserves: true,
        witness: "witnessFourSuffixes",
    },
];

const EVICT_Y: &str = "nondet r = live.filter(x => x.key == 2).oneOf() evict(r)";
const ABANDON: &str = "nondet b = pending.oneOf() abandon(b)";
const HIDE: &str = "nondet b = pending.oneOf() hide(b)";
/// A tenure whose ring turns publishes X at cut 1, so its capacity is 5 over a region of four blocks.
const TURNED: &[&str] = &["turnOn", FILL_X, "seal", COMPLETE, "publish"];
/// Blocks 1 and 2 complete, and the reserved end reaches the capacity 5.
#[rustfmt::skip]
const NEAR_WRAP: &[&str] = &[EVICT_X, "seal", COMPLETE, FILL_Y, "seal", COMPLETE, "certify", "extend", "extend"];
/// Blocks 3 and 4 complete: block 4 takes the unit of block 0.
const WRAP: &[&str] = &[EVICT_Y, "seal", COMPLETE, FILL_X, "seal", COMPLETE];
/// A tenure whose ring turns sends the Publish of a pass that cut at 1, and the store leaves it unanswered.
const ASKED: &[&str] = &["turnOn", FILL_X, "seal", COMPLETE, "startPass", "sendPass"];
const STRAYED: &[&str] = &["turnOn", FILL_X, "seal", ABANDON, COMPLETE, "publish"];
const HIDDEN: &[&str] = &["turnOn", FILL_X, "seal", HIDE, COMPLETE, "publish"];
/// A tenure whose ring turns publishes at cut 1 while block 0 is pending, which raises its start to 1 and leaves its
/// capacity at 4. The write of block 0 then ends with a made-up completion, blocks 0 to 3 complete, and the tenure
/// publishes at cut 4.
#[rustfmt::skip]
const ENDED_BEHIND_A_RAISE: &[&str] = &["turnOn", FILL_X, "seal", "publish", ABANDON, COMPLETE, EVICT_X, "seal",
                                        COMPLETE, FILL_Y, "seal", COMPLETE, "extend", EVICT_Y, "seal", COMPLETE,
                                        "publish"];

/// A tenure whose ring turns publishes X and Y at cut 2, so its capacity is 6. The removals of both are durable in
/// blocks 2 and 3, the certified end is 4 and the reserved end 6: blocks 4 and 5 take the units of blocks 0 and 1.
#[rustfmt::skip]
const SECOND_LAP: &[&str] = &["turnOn", FILL_X, "seal", COMPLETE, FILL_Y, "seal", COMPLETE, "publish", EVICT_X, "seal",
                              COMPLETE, "extend", EVICT_Y, "seal", COMPLETE, "certify", "extend", "extend"];
/// One command carries blocks 4 and 5, a fill each. Block 5 lands on the unit of block 1, block 4 does not land, and
/// the host is lost: the unit of block 4 holds block 0 of the same session.
#[rustfmt::skip]
const TORN_RUN: &[&str] = &[FILL_X, "seal", FILL_Y, "seal", "nondet b = pending.filter(b => b.lsn == 5).oneOf() land(b)",
                            "lose"];

#[rustfmt::skip]
const RING_RUNS: &[(&str, Recipe, &str)] = &[
    ("ringTurns", &[TURNED, NEAR_WRAP, WRAP, &["lose", "recover"]],
     concat!(r#"ev == "recover" and replaced == 0 and cut == 1 and recovered.size() == 1 "#,
             "and recovered.forall(r => r.id == 3 and r.unit == 1) and not(damage)")),
    ("strayEndsTheRing", &[STRAYED],
     r#"ev == "publish" and ring == "ended" and stray.size() == 1 and cut == 1 and start == 0 and capacity == 4"#),
    ("hiddenAttemptEndsAtItsCompletion", &[&["turnOn", FILL_X, "seal", HIDE, COMPLETE]],
     r#"ev == "complete" and hidden.size() == 0 and durable == 1"#),
    ("unansweredPublishLandsAndSettles", &[ASKED, &["landAsked", "settle"]],
     r#"ev == "settle" and cut == 1 and start == 1 and capacity == 5 and askedCut == -1"#),
    ("unansweredPublishRaisesNothing", &[ASKED, &["settle"]],
     r#"ev == "settle" and cut == 0 and start == 0 and capacity == 4 and askedCut == -1"#),
    ("takeoverBehindALandedPublish", &[ASKED, &["landAsked", "lose", "recover"]],
     r#"ev == "recover" and cut == 1 and recovered.size() == 1 and not(damage) and session == 4"#),
    ("takeoverAheadOfThePublish", &[ASKED, &["lose", "recover"]],
     r#"ev == "recover" and cut == 0 and recovered.size() == 1 and not(damage) and session == 4"#),
    ("endedRingRaisesNothing", &[ENDED_BEHIND_A_RAISE],
     r#"ev == "publish" and ring == "ended" and stray.size() == 1 and cut == 4 and start == 1 and capacity == 4"#),
    ("roomFollowsTheCompletion", &[&["turnOn", FILL_X, "seal", "publish", COMPLETE]],
     r#"ev == "complete" and ring == "turns" and prior._4 == 1 and cut == 1 and start == 1 and capacity == 5"#),
    ("roomAheadOfABadEndStays",
     &[TURNED, &[EVICT_X, "seal", ABANDON, COMPLETE, FILL_Y, "seal", COMPLETE, "certify", "extend", "extend"], WRAP,
       &["nondet b = stray.oneOf() landStray(b)"]],
     concat!(r#"ev == "landStray" and ring == "ended" and capacity == 5 and stray.size() == 0 and replaced == 0 "#,
             "and blockAt(4).lsn == 4 and blockAt(1).lsn == 1")),
    ("lateWriteOverATurnedRegion",
     &[TURNED, NEAR_WRAP, &[EVICT_Y, "seal", COMPLETE, FILL_X, "seal", "lose", LOAD_LATE, LAND, "raiseEnd",
                            "openSuffix", "lose", "recover"]],
     concat!(r#"ev == "recover" and session == 6 and replaced == 0 and not(damage) and recovered.size() == 1 "#,
             "and recovered.forall(r => r.id == 3)")),
    ("tornRunInTheSecondTurn", &[SECOND_LAP, TORN_RUN, &["recover"]],
     concat!(r#"ev == "recover" and not(damage) and phase == "serving" and replaced == 1 and recovered.size() == 0 "#,
             "and excludedIds == Set(1, 2) and droppedIds == Set() and chain[0].certified == 4 ",
             "and blockAt(4).lsn == 0 and blockAt(4).session == chain[0].session and blockAt(5).lsn == 5")),
    ("tornRunLandsLate", &[SECOND_LAP, TORN_RUN, &[LOAD_LATE, LAND, "openSuffix", "lose", "recover"]],
     concat!(r#"ev == "recover" and session == 6 and replaced == 0 and not(damage) "#,
             "and recovered.map(r => r.id) == Set(3, 4) and missed == Set(1, 2) and gone == Set()")),
    ("healedBlockIsRead",
     &[SECOND_LAP, DAMAGED_RETRY, &["nondet b = stray.oneOf() landStray(b)", "lose", "recover"]],
     concat!(r#"ev == "recover" and not(damage) and phase == "serving" and recovered.map(r => r.id) == Set(3) "#,
             "and chain[0].certified == 5 and damagedLsns == Set(4) and blockAt(4).lsn == 4 ",
             "and not(blockAt(4).damaged)")),
];

/// The write of block 4 ends with a made-up completion, its retry's attempt lands unseen and a fault damages that
/// copy.
const DAMAGED_RETRY: &[&str] = &[FILL_X, "seal", ABANDON, LAND, "corrupt(0)"];
const ROOM_WHILE_TURNING: &str = "if (ring == \"turns\") done else origin";

/// The first five mutants weaken the conditions for ring reuse, allowing a late landing to replace a block at or
/// above the cut. Under `lap-block-is-damage`, a load treats the previous lap's same-session block at the hole as a
/// checked block of the suffix and reports damage.
#[rustfmt::skip]
const RING_MUTANTS: &[(&str, &str, Recipe, Pairs)] = &[
    ("stray-keeps-the-ring", "HistoryNotReused",
     &[STRAYED, NEAR_WRAP, WRAP, &["nondet b = stray.oneOf() landStray(b)"]],
     &[("    origin' = origin, ring' = \"ended\",", "    origin' = origin, ring' = ring,")]),
    ("reuse-ahead-of-the-publication", "HistoryNotReused", &[ASKED, NEAR_WRAP, WRAP],
     &[("    start' = start, capacity' = capacity, askedCut' = passCut,\n",
        "    start' = raisedStart(passCut, true), capacity' = room(passCut, durable), askedCut' = passCut,\n")]),
    ("completed-lands-later", "HistoryNotReused",
     &[HIDDEN, NEAR_WRAP, WRAP, &["nondet b = hidden.oneOf() landHidden(b)"]],
     &[("    sameAsked, sameReach, stray' = stray,\n    hidden' = hidden.filter(h => h.lsn != b.lsn),\n",
        "    sameAsked, sameReach, stray' = stray,\n    hidden' = hidden,\n")]),
    ("ended-ring-raises-at-a-publication", "HistoryNotReused",
     &[ENDED_BEHIND_A_RAISE,
       &["certify", "extend", FILL_X, "seal", COMPLETE, "nondet b = stray.oneOf() landStray(b)"]],
     &[(ROOM_WHILE_TURNING, "if (ring != \"once\") done else origin")]),
    ("room-over-a-pending-block", "HistoryNotReused",
     &[&["turnOn", FILL_X, "seal", "publish", ABANDON, COMPLETE], NEAR_WRAP, WRAP,
       &["nondet b = stray.oneOf() landStray(b)"]],
     &[(ROOM_WHILE_TURNING, "if (ring == \"turns\") f else origin")]),
    ("lap-block-is-damage", "DamageFromFault", &[SECOND_LAP, TORN_RUN, &["recover"]],
     &[("hole < sfx.certified or lsns(sfx).exists(",
        "hole < sfx.certified or blockAt(hole).session == sfx.session or lsns(sfx).exists(")]),
    ("load-reads-a-damaged-block", "ClosedEndExact", &[SECOND_LAP, DAMAGED_RETRY, &["lose", "recover"]],
     &[("blockAt(l).lsn == l and blockAt(l).session == sfx.session and not(blockAt(l).damaged)",
        "blockAt(l).lsn == l and blockAt(l).session == sfx.session")]),
];

/// One command carries blocks 0 and 1. Block 1 lands, block 0 completes, and a fault damages block 0: the load
/// finds a block of the hole's own command behind it. In the second run one command carries blocks 1 and 2, the
/// host is lost with neither landed, and both land behind the successor's load.
#[rustfmt::skip]
const COMMAND_RUNS: &[(&str, Recipe, &str)] = &[
    ("lostBlockInsideItsCommand",
     &[&[FILL_X, "seal", FILL_Y, "seal", "nondet b = pending.filter(b => b.lsn == 1).oneOf() land(b)", COMPLETE,
         "corrupt(0)", "lose", "recover"]],
     concat!(r#"not(damage) and phase == "serving" and recovered.size() == 0 and droppedIds == Set() "#,
             "and blockAt(1).command == 0 and chain[0].certified == 0 and before.size() == 1 and gone == Set(1, 2)")),
    ("twoLateBlocksLand",
     &[PUBLISHED_X, &[FILL_Y, "seal", EVICT_X, "seal", "lose", "load(pending)", LAND, LAND, "raiseEnd", "openSuffix",
                      "lose", "recover"]],
     concat!(r#"ev == "recover" and not(damage) and session == 6 and recovered.map(r => r.id) == Set(1) "#,
             "and gone == Set(2) and blockAt(1).lsn == 1 and blockAt(2).lsn == 2 and chain[0].certified == 1")),
];

/// A fault damages X's certified REMOVE and the host is lost behind the exit's own publish: the successor drops the
/// record, and the next incarnation opens cold. [`replayed`] asks no committed trace of a run in this table.
#[rustfmt::skip]
const DRAIN_LOSS_RUNS: &[(&str, Recipe, &str)] = &[
    ("handoffLostDuringDrainDamaged",
     &[DRAIN_PUBLISHED, &[COMPLETE, "certify", "corrupt(1)", "lose", "fallBack", "recover"]],
     concat!(r#"ev == "coldOpen" and recovered == Set() and live == Set() and not(named) "#,
             r#"and drainLoss.phase == "published""#)),
];

const RING_TURNS: usize = 7;
const RING_WITNESSES: &[&str] = &["witnessTurned", "witnessSettledRaise"];

/// One terminal ends the command of blocks 4 and 5, a fill each, and both are durable under the name 4.
const COMPLETED_RUN: &[&str] = &[FILL_X, "seal", FILL_Y, "seal", "completeRun(2)"];
/// A fault damages block 4 of the completed command, whose block 5 stands behind it. The certified end is 4, so the
/// load takes the hole for the tail and leaves the durable block 5 out.
#[rustfmt::skip]
const COMPLETED_RUNS: &[(&str, Recipe, &str)] = &[
    ("completedRunLosesItsFirstBlock", &[SECOND_LAP, COMPLETED_RUN, &["corrupt(0)", "lose", "recover"]],
     concat!(r#"ev == "recover" and not(damage) and phase == "serving" and recovered.size() == 0 "#,
             "and excludedIds == Set(1, 2) and droppedIds == Set() and before.size() == 2 ",
             "and chain[0].certified == 4 and blockAt(4).damaged and blockAt(5).lsn == 5 ",
             "and blockAt(5).command == 4 and not(blockAt(5).damaged)")),
    ("failedRunLandsInPart",
     &[SECOND_LAP, FAILED_RUN, &["nondet b = stray.filter(s => s.lsn == 5).oneOf() landStray(b)", "lose", "recover"]],
     concat!(r#"ev == "recover" and not(damage) and phase == "serving" and recovered.size() == 0 "#,
             "and excludedIds == Set(1, 2) and chain[0].certified == 4 and blockAt(4).lsn == 0 ",
             "and blockAt(5).lsn == 5 and blockAt(5).command == 4")),
];
/// The terminal of the command of blocks 4 and 5 is no posted completion. The attempt of block 5 then lands, block 4
/// does not, and the host is lost: the load takes the hole at 4 for the tail.
const FAILED_RUN: &[&str] = &[FILL_X, "seal", FILL_Y, "seal", "abandonRun(2)"];
/// The same command is sent again and completes, the tenure publishes at cut 6 and certifies, and blocks 6 to 8
/// follow: block 8 takes the unit of block 4, whose first attempt can still land.
#[rustfmt::skip]
const SECOND_USE_BEHIND_A_FAILED_RUN: &[&str] = &["completeRun(2)", "publish", "certify", "extend", "extend", "extend",
                                                  EVICT_X, "seal", COMPLETE, EVICT_Y, "seal", COMPLETE, FILL_X, "seal",
                                                  COMPLETE,
                                                  "nondet b = stray.filter(s => s.lsn == 4).oneOf() landStray(b)"];
/// The terminal of a command that carried block 4 alone counts block 5 as well, which no command wrote: the
/// certified end passes it, and the next load finds a hole below that end where no fault was.
#[rustfmt::skip]
const COMPLETED_MUTANTS: &[(&str, &str, Recipe, Pairs)] = &[
    ("terminal-counts-an-uncarried-block", "DamageFromFault",
     &[SECOND_LAP, &[FILL_X, "seal", "completeRun(2)", "certify", "lose", "recover"]],
     &[("carried.size() == n, (durable + 1)", "carried.size() >= 1, (durable + 1)")]),
    ("failed-run-keeps-the-ring", "HistoryNotReused",
     &[SECOND_LAP, FAILED_RUN, SECOND_USE_BEHIND_A_FAILED_RUN],
     &[("ring' = \"ended\", origin' = origin, seenFloor' = seenFloor,",
        "ring' = ring, origin' = origin, seenFloor' = seenFloor,")]),
];
/// The free turns behind the second lap. Six of them take a split fill, its seal, the terminal of its two blocks, a
/// fault, the loss of the host and the load.
const COMPLETED_TURNS: usize = 7;
const COMPLETED_WITNESSES: &[&str] = &["witnessRunTurned"];

const FALLBACK_TURNS: usize = 7;
const FALLBACK_WITNESSES: &[&str] = &["witnessWarmBehindDrop", "witnessColdAgain"];
const DRAIN_ROOT: &[&str] = &[FILL_X, "seal", COMPLETE, "certify"];
const STANDING_ROOT: &[&str] = &[FILL_X, "seal", COMPLETE, "publish", FILL_Y, "seal"];
const PASS_ROOT: &[&str] = &[FILL_X, "seal", COMPLETE, "startPass", FILL_Y, "seal"];
const ROAD_WITNESSES: &[&str] = &[
    "witnessHandoffInsertLoaded",
    "witnessHandoffInsertAndRemoval",
];
const DRAIN_TURNS: usize = 10;
const HANDOFF_WITNESSES: &[&str] = &[
    "witnessHandoffRecovered",
    "witnessHandoffDamage",
    "witnessHandoffSuffixReplayed",
    "witnessDrainLostDamaged",
];

const CLOSED: &str = "suffix-closed-";
const CLOSED_PROPERTY: &str = "ClosedReleaseUnclaimed";
/// Two searches part the schedules by the unit of the run's first entry, so together they take every schedule up to the
/// bound.
const CLOSED_HALVES: [(&str, &str); 2] = [
    ("first-entry-on-unit-one-safety", "firstOnUnitOne"),
    ("first-entry-on-unit-two-safety", "firstOnUnitTwo"),
];
const CLOSED_WITNESSES: &[&str] = &[
    "neverClosedReleaseRecovered",
    "neverDrainedReleaseRecovered",
];
const DURABLE_X: &[&str] = &[FILL_X, "seal", "complete"];
const REMOVED_X: &[&str] = &[FILL_X, "seal", "complete", "evict(1)"];
const SAMPLED: &str = r#"begin("sampled")"#;
const PROMISED: &str = r#"begin("promised")"#;
const PLACED: &[&str] = &["service(1)", "place(1)", "grant"];
const GATE_UNREAD: (&str, &str) = (
    "val closedUnderGate = closed",
    "val closedUnderGate = false",
);
const GRANT_UNREAD: (&str, &str) = ("val closedAtGrant = closed", "val closedAtGrant = false");
const RECEIVE_UNREAD: (&str, &str) = (
    "val closedAtReceive = closed",
    "val closedAtReceive = false",
);
#[rustfmt::skip]
const CLOSED_MUTANTS: &[(&str, &str, Recipe, Pairs)] = &[
    ("close-read-ahead-of-the-gate-alone", "ClosedReturnUntaken",
     &[REMOVED_X, &[SAMPLED, "close", "service(1)", "take(1)"]], &[GATE_UNREAD]),
    ("placement-granted-with-the-close-unread", "ClosedReturnUngranted",
     &[DURABLE_X, &[PROMISED, "close", "drain(1)"], PLACED], &[GRANT_UNREAD]),
    ("placement-writes-with-the-close-unread", CLOSED_PROPERTY,
     &[REMOVED_X, &[PROMISED, "close"], PLACED, &["write"]], &[GRANT_UNREAD, RECEIVE_UNREAD]),
    ("capture-starts-behind-the-drain", "DrainedEntryRetained",
     &[DURABLE_X, &["close", "drain(1)", "publish", "lose", "recover"]],
     &[("action publish = { val barred = drainMarked", "action publish = { val barred = false")]),
];
/// The drain runs between the pass's proof and its store write.
#[rustfmt::skip]
const PROVED_CUT: Recipe = &[DURABLE_X, &["startPass", "prove", "close", "drain(1)", "publishPass", "lose", "recover"]];
/// Each case checks `ClosedReleaseUnclaimed` with either `closedUnderGate` or `closedAtGrant` fixed to `false`.
const CLOSED_BARRED: &[(&str, (&str, &str))] = &[
    ("gate-unread-writes-nothing", GATE_UNREAD),
    ("grant-unread-writes-nothing", GRANT_UNREAD),
];
const CLOSED_BOUND: (&str, &str) = ("pure val BOUND = 12", "pure val BOUND = 10");
const CLOSED_REPLAY: &str = "suffix-closed-replay";
const CLOSED_FIXTURES: &str = "crates/kestrike/src/storage/closed_replay_fixtures";
const CLOSED_REPLAY_TEST: &str =
    "storage::join_replay_tests::closed::generated_closed_traces_replay";
/// Each run that a trace replays, by its witness: its recipe, whose last step brings the first state at which the witness
/// holds.
#[rustfmt::skip]
const CLOSED_RUNS: &[(&str, Recipe)] = &[
    ("witnessClosedReleaseRecovered", &[REMOVED_X, &["close", "service(1)", "lose", "recover"]]),
    ("witnessDrainedReleaseRecovered", &[DURABLE_X, &["close", "drain(1)", "service(1)", "lose", "recover"]]),
];

pub(super) const SUFFIX: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs,
    argv: command,
    binds_traces: Traces::Bound(|case| match case.fields().name.as_str() {
        CLOSED_REPLAY => closed_declaration(),
        _ => declaration(),
    }),
};

/// A run that a trace replays: its name, its recipe and the settings its case binds.
type Replayed = (&'static str, Vec<&'static str>, Settings);

/// Each run of [`RUNS`] and [`HANDOFF_RUNS`] with its settings, which [`recipe_settings`] checks as it does the
/// registered run's: one replay trace a run. The other tables' runs have none.
fn replayed() -> Result<Vec<Replayed>, Refusal> {
    let runs = RUNS.iter().chain(HANDOFF_RUNS);
    runs.map(|&(name, recipe, _)| {
        let recipe = recipe.concat();
        let settings = recipe_settings(name, recipe.len(), run_settings(name))?;
        Ok((name, recipe, settings))
    })
    .collect()
}

/// The model's `UNCERTIFIED` under a run's `settings`, the value its case text binds. A trace records it beside its
/// recipe, and the replay opens its log under that limit.
fn uncertified(settings: &Settings) -> Value {
    constant(settings, "UNCERTIFIED")
}

/// The value of the family's constant `name` under `settings`.
fn constant(settings: &Settings, name: &str) -> Value {
    let bound = Settings::overlaid(CONSTANTS, settings);
    let held = bound.entries().iter().find(|(held, _)| held == name);
    let (_, value) = held.expect("the constants bind the name");
    Value::Integer(Integer::from_digits(false, value).expect("a constant is a count"))
}

/// # Panics
///
/// Where [`replayed`] refuses a run, as the listing of the family's cases does.
pub(crate) fn writer_traces() -> Vec<fixtures::Trace> {
    let runs = replayed().unwrap_or_else(|refusal| panic!("{refusal}"));
    runs.into_iter()
        .map(|(name, recipe, settings)| {
            let case = case_text(&settings, "", &recipe);
            let meta = vec![("uncertified", uncertified(&settings))];
            let recipe = recipe.into_iter().map(String::from).collect();
            fixtures::Trace::directed(name.into(), REPLAY_SEED, recipe, case, meta)
        })
        .collect()
}

/// The leading actions of `recipe`, the one of the run `name`, that the replay drives. A recipe's entry may pick
/// arguments ahead of its action.
fn driven(name: &str, recipe: &[&str]) -> usize {
    let taken = |entry: &&&str| {
        let call = entry
            .rsplit_once(".oneOf() ")
            .map_or(**entry, |(_, call)| call);
        let action = call.split_once('(').map_or(call, |(action, _)| action);
        DRIVEN.contains(&action)
    };
    let (run, stop) = LANDS_BEHIND_THE_FRONT;
    let most = if name == run { stop } else { recipe.len() };
    recipe.iter().take(most).take_while(taken).count()
}

/// What each trace of `declared` ran under, by its name: the bound its case text binds, which is its recipe's length where
/// the trace records no bound, and its uncertified limit, beside the count of `driven` that the replay drives of it.
pub(super) fn trace_bounds(declared: &Declaration, driven: &[Integer]) -> Object {
    let mut bounds = Object::new();
    for (trace, driven) in declared.traces().iter().zip(driven) {
        let bound = trace.metadata().get("bound").cloned();
        let bound = bound.unwrap_or_else(|| Value::Integer(trace.steps().clone()));
        let limit = trace.metadata().get("uncertified");
        let limit = limit.expect("the declaration gives each trace its limit");
        let mut own = Object::new();
        own.insert("BOUND", bound);
        own.insert("UNCERTIFIED", limit.clone());
        own.insert("driven", Value::Integer(driven.clone()));
        bounds.insert(trace.name(), Value::Object(own));
    }
    bounds
}

/// Each committed trace binds by its recipe, its count of steps, its uncertified limit and the model's digest, and
/// declares the steps the replay drives of it.
fn declaration() -> Result<Declaration, Refusal> {
    let traces = replayed()?
        .into_iter()
        .map(|(name, recipe, settings)| {
            let steps = match name {
                "handoffSealed"
                | "handoffOnEarlierPublish"
                | "handoffPassUnderWay"
                | "appenderWrap" => recipe.len(),
                _ => driven(name, &recipe),
            };
            let limit = [("uncertified", uncertified(&settings))];
            recorded(name, &recipe, limit)?.driven(steps)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Declaration::new(FIXTURES, FAMILY, traces)
}

/// The declaration of the trace `name`, which records `recipe`, its count of steps and `bounds`.
fn recorded(
    name: &str,
    recipe: &[&str],
    bounds: impl IntoIterator<Item = (&'static str, Value)>,
) -> Result<Trace, Refusal> {
    let actions = recipe.iter().map(|&action| Value::String(action.into()));
    let mut metadata = Object::new();
    metadata.insert("recipe", Value::Array(actions.collect()));
    metadata.insert("steps", Value::Integer(Integer::from(recipe.len())));
    for (name, bound) in bounds {
        metadata.insert(name, bound);
    }
    Trace::new(name, MODEL, metadata)
}

/// What `suffixClosed` binds for itself, under the names that each of its traces records them by. They are the family's
/// own constants, and no recipe's length.
fn closed_bounds() -> [(&'static str, Value); 2] {
    let own = Settings::default();
    [
        ("bound", constant(&own, "BOUND")),
        ("uncertified", uncertified(&own)),
    ]
}

/// The writer's traces of [`CLOSED_RUNS`], each over the whole text of the model.
pub(crate) fn closed_writer_traces() -> Vec<fixtures::Trace> {
    let trace = |&(witness, recipe): &(&str, Recipe)| {
        let recipe = recipe.concat();
        let case = closed_text("", &recipe);
        let recipe = recipe.into_iter().map(String::from).collect();
        fixtures::Trace::directed(
            witness.into(),
            REPLAY_SEED,
            recipe,
            case,
            closed_bounds().into(),
        )
    };
    CLOSED_RUNS.iter().map(trace).collect()
}

/// What Quint checks in every state of the run of `trace`, one of [`closed_writer_traces`]: the module's safety, that
/// the witness the trace is named for holds at the last state and at no earlier one, and that the module, and the suffix
/// model as it imports it, are bound to the [`closed_bounds`] that the trace records.
pub(crate) fn closed_reached(trace: &fixtures::Trace) -> String {
    let steps = trace.recipe().map_or(0, <[String]>::len);
    let [bound, limit] = closed_bounds().map(|(_, value)| json::text(&value));
    format!(
        "closedSafety and ({} iff turn == {steps}) and (BOUND == {bound}) and (S::BOUND == {bound}) \
         and (S::UNCERTIFIED == {limit})",
        trace.name()
    )
}

/// Each trace binds by its recipe, its count of steps, the module's two bounds and the digest of the whole model file.
fn closed_declaration() -> Result<Declaration, Refusal> {
    let traces = CLOSED_RUNS
        .iter()
        .map(|&(witness, recipe)| recorded(witness, &recipe.concat(), closed_bounds()));
    let traces = traces.collect::<Result<Vec<_>, _>>()?;
    Ok(Declaration::new(CLOSED_FIXTURES, FAMILY, traces)?.beside(&[]))
}

fn settings(bound: usize, more: &[(&str, &str)]) -> Settings {
    let mut settings = Settings::default();
    settings.insert("BOUND".into(), bound.to_string());
    for &(name, value) in more {
        settings.insert(name.into(), value.into());
    }
    settings
}

fn recipe_settings(name: &str, len: usize, more: Pairs) -> Result<Settings, Refusal> {
    if more.iter().any(|&(key, _)| key == "BOUND") {
        return Err(Refusal(format!(
            "{name}: BOUND comes from the recipe's length"
        )));
    }
    if len == 0 {
        return Err(Refusal(format!("{name}: a recipe holds an action")));
    }
    Ok(settings(len, more))
}

fn run_settings(run: &str) -> Pairs {
    RUN_SETTINGS
        .iter()
        .find(|(name, _)| *name == run)
        .map_or(&[], |&(_, settings)| settings)
}

/// # Errors
///
/// `cases` returns `Refusal` for an unknown mutant run name or a case validation failure.
fn cases(_witness_model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let whole = CaseFields {
        settings: settings(SEARCH_BOUND, &[]),
        ..forms::safety(FAMILY)?.fields().clone()
    };
    let mut cases = vec![forms::typecheck(FAMILY)?, Case::try_from(whole)?];
    let (_, bound) = CONSTANTS[0];
    let bound = Integer::from_digits(false, bound).expect("a bound is a count of steps");
    for (name, step, unit) in HALVES {
        cases.push(Case::try_from(CaseFields {
            invariant: Some("safety".into()),
            depth: Some(Depth::after(&bound)),
            step: Some(step.into()),
            extra: format!(
                "  action {step} = all {{ ever.forall(r => r.id != 1 or r.unit == {unit}), step }}\n"
            ),
            ..forms::declaration(FAMILY, format!("{FAMILY}-{name}"))
        })?);
    }
    for &name in INVARIANTS {
        let mut f = forms::declaration(FAMILY, format!("{FAMILY}-{name}"));
        f.invariant = Some(name.into());
        let tight = if name == "UncertifiedBounded" {
            TIGHT
        } else {
            &[]
        };
        f.settings = settings(SEARCH_BOUND, tight);
        cases.push(Case::try_from(f)?);
    }
    for &witness in WITNESSES {
        let mut f = forms::reach(FAMILY, witness)?.fields().clone();
        f.settings = settings(SEARCH_BOUND, &[]);
        cases.push(Case::try_from(f)?);
    }
    for &(name, recipe, outcome) in RUNS {
        let recipe = recipe.concat();
        cases.extend(run_cases(name, &recipe, outcome, run_settings(name))?);
    }
    for &(name, run, property, mutations) in MUTANTS {
        let Some(&(_, run_recipe, _)) = RUNS.iter().find(|row| row.0 == run) else {
            return Err(Refusal(format!(
                "{FAMILY}-mutant-{name}: no run is named {run}"
            )));
        };
        let recipe = MUTANT_RECIPES
            .iter()
            .find(|row| row.0 == name)
            .map_or(run_recipe, |row| row.1);
        cases.push(mutant(
            name,
            property,
            recipe,
            mutations,
            run_settings(run),
        )?);
    }
    handoff_cases(&mut cases)?;
    fallback_cases(&mut cases)?;
    chain_cases(&mut cases)?;
    closed_cases(&mut cases)?;
    cases.extend(attempt::cases()?);
    ring_cases(&mut cases)?;
    for &(name, recipe, outcome) in COMMAND_RUNS.iter().chain(DRAIN_LOSS_RUNS) {
        cases.extend(run_cases(name, &recipe.concat(), outcome, &[])?);
    }
    completed_cases(&mut cases)?;
    let replay = CaseFields {
        command: Command::Replay,
        family: FAMILY.into(),
        ..CaseFields::new("suffix-replay")
    };
    cases.push(Case::try_from(replay)?);
    cases.into_iter().map(under_its_deadline).collect()
}

fn under_its_deadline(case: Case) -> Result<Case, Refusal> {
    if !LARGER.contains(&case.fields().name.as_str()) {
        return Ok(case);
    }
    Case::try_from(CaseFields {
        deadline: Some(LARGER_SECONDS.into()),
        ..case.fields().clone()
    })
}

fn chain_cases(cases: &mut Vec<Case>) -> Result<(), Refusal> {
    for Chain {
        name,
        root,
        witness,
        ..
    } in CHAINS
    {
        let root: Vec<_> = root.iter().copied().map(String::from).collect();
        let bound = root.len() + CHAIN_TURNS;
        let common = CaseFields {
            step: Some("prefixed".into()),
            settings: settings(bound, &[]),
            extra: prefixed(&root, Some("step")),
            ..forms::declaration(FAMILY, format!("{CHAIN}{name}-safety"))
        };
        cases.push(Case::try_from(CaseFields {
            invariant: Some("safety".into()),
            depth: Some(Depth::after(&Integer::from(bound))),
            ..common.clone()
        })?);
        cases.push(Case::try_from(CaseFields {
            name: format!("{CHAIN}{name}-reach-{witness}"),
            invariant: Some("unreached".into()),
            expected: Expected::Violation,
            after: Some(Integer::from(root.len() + 1)),
            extra: format!("{}  val unreached = not({witness})\n", common.extra),
            ..common
        })?);
    }
    Ok(())
}

fn fallback_cases(cases: &mut Vec<Case>) -> Result<(), Refusal> {
    let root: Vec<_> = COLD_ROOT.iter().copied().map(String::from).collect();
    let bound = COLD_ROOT.len() + FALLBACK_TURNS;
    let common = CaseFields {
        step: Some("prefixed".into()),
        settings: settings(bound, &[]),
        extra: prefixed(&root, Some("step")),
        ..forms::declaration(FAMILY, "suffix-fallback-safety".into())
    };
    cases.push(Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        depth: Some(Depth::after(&Integer::from(bound))),
        ..common.clone()
    })?);
    for witness in FALLBACK_WITNESSES {
        cases.push(Case::try_from(CaseFields {
            name: format!("suffix-fallback-reach-{witness}"),
            invariant: Some("unreached".into()),
            expected: Expected::Violation,
            after: Some(Integer::from(COLD_ROOT.len() + 1)),
            extra: format!("{}  val unreached = not({witness})\n", common.extra),
            ..common.clone()
        })?);
    }
    Ok(())
}

/// The free scheduler `ringStep` for `turns` steps behind `root`, as the search `suffix-<name>-safety`, and its
/// witnesses.
fn ring_search(
    cases: &mut Vec<Case>,
    name: &str,
    root: &[&str],
    turns: usize,
    witnesses: &[&str],
) -> Result<(), Refusal> {
    let bound = root.len() + turns;
    let prefix: Vec<_> = root.iter().copied().map(String::from).collect();
    let common = CaseFields {
        step: Some("prefixed".into()),
        settings: settings(bound, &[]),
        extra: prefixed(&prefix, Some("ringStep")),
        ..forms::declaration(FAMILY, format!("suffix-{name}-safety"))
    };
    cases.push(Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        depth: Some(Depth::after(&Integer::from(bound))),
        ..common.clone()
    })?);
    for witness in witnesses {
        cases.push(Case::try_from(CaseFields {
            name: format!("suffix-{name}-reach-{witness}"),
            invariant: Some("unreached".into()),
            expected: Expected::Violation,
            after: Some(Integer::from(root.len() + 1)),
            extra: format!("{}  val unreached = not({witness})\n", common.extra),
            ..common.clone()
        })?);
    }
    Ok(())
}

/// The cases of a command of two blocks that one terminal ends: the free scheduler `ringStep` behind a root on the
/// tenure's second lap, where such a command writes units that the tenure wrote before, its witness, the directed run
/// and the mutant.
fn completed_cases(cases: &mut Vec<Case>) -> Result<(), Refusal> {
    ring_search(
        cases,
        "completed",
        SECOND_LAP,
        COMPLETED_TURNS,
        COMPLETED_WITNESSES,
    )?;
    for &(name, recipe, outcome) in COMPLETED_RUNS {
        cases.extend(run_cases(name, &recipe.concat(), outcome, &[])?);
    }
    for &(name, property, recipe, mutations) in COMPLETED_MUTANTS {
        cases.push(mutant(name, property, recipe, mutations, &[])?);
    }
    Ok(())
}

/// The cases of a tenure whose ring turns: the free scheduler `ringStep` behind a root that stands two blocks short
/// of the tenure's first second use, its witnesses, the directed runs and the mutants.
fn ring_cases(cases: &mut Vec<Case>) -> Result<(), Refusal> {
    let root = [TURNED, NEAR_WRAP].concat();
    ring_search(cases, "ring", &root, RING_TURNS, RING_WITNESSES)?;
    for &(name, recipe, outcome) in RING_RUNS {
        let recipe = recipe.concat();
        cases.extend(run_cases(name, &recipe, outcome, &[])?);
    }
    for &(name, property, recipe, mutations) in RING_MUTANTS {
        cases.push(mutant(name, property, recipe, mutations, &[])?);
    }
    Ok(())
}

// The safety depth counts the initial state and all drain turns.
fn drain_cases(
    cases: &mut Vec<Case>,
    name: &str,
    root: &[&str],
    witnesses: &[&str],
) -> Result<(), Refusal> {
    let after = Integer::from(root.len() + 1);
    let bound = root.len() + DRAIN_TURNS;
    let root: Vec<_> = root.iter().copied().map(String::from).collect();
    let common = CaseFields {
        step: Some("prefixed".into()),
        settings: settings(bound, &[]),
        extra: prefixed(&root, Some("drainStep")),
        ..forms::declaration(FAMILY, format!("suffix-{name}-safety"))
    };
    cases.push(Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        depth: Some(Depth::after(&Integer::from(bound))),
        ..common.clone()
    })?);
    for witness in witnesses {
        cases.push(Case::try_from(CaseFields {
            name: format!("suffix-{name}-reach-{witness}"),
            invariant: Some("unreached".into()),
            expected: Expected::Violation,
            after: Some(after.clone()),
            extra: format!("{}  val unreached = not({witness})\n", common.extra),
            ..common.clone()
        })?);
    }
    Ok(())
}

fn handoff_cases(cases: &mut Vec<Case>) -> Result<(), Refusal> {
    drain_cases(cases, "handoff", DRAIN_ROOT, HANDOFF_WITNESSES)?;
    drain_cases(cases, "standing", STANDING_ROOT, ROAD_WITNESSES)?;
    drain_cases(cases, "pass", PASS_ROOT, ROAD_WITNESSES)?;
    for &(name, recipe, outcome) in HANDOFF_RUNS {
        let recipe = recipe.concat();
        cases.extend(run_cases(name, &recipe, outcome, run_settings(name))?);
    }
    for &(name, property, recipe, mutations) in HANDOFF_MUTANTS {
        cases.push(mutant(name, property, recipe, mutations, &[])?);
    }
    Ok(())
}

fn mutant(
    name: &str,
    property: &str,
    recipe: Recipe,
    mutations: Pairs,
    more: Pairs,
) -> Result<Case, Refusal> {
    let recipe = recipe.concat();
    let mut f = forms::declaration(FAMILY, format!("{FAMILY}-mutant-{name}"));
    f.invariant = Some(property.into());
    f.expected = Expected::Violation;
    f.settings = recipe_settings(&f.name, recipe.len(), more)?;
    f.trace = Some(Integer::from(recipe.len() + 1));
    f.recipe = recipe.into_iter().map(String::from).collect();
    f.mutations = mutations
        .iter()
        .map(|&(old, new)| (old.into(), new.into()))
        .collect();
    Case::try_from(f)
}

/// A run's safety case and its `-reached` twin share the recipe and settings. The twin checks `unreached`.
/// A trace shorter than the twin's declared length ends before the recipe's last action.
fn run_cases(
    name: &str,
    recipe: &[&str],
    outcome: &str,
    more: Pairs,
) -> Result<[Case; 2], Refusal> {
    let len = recipe.len();
    let mut run = forms::declaration(FAMILY, format!("{FAMILY}-run-{name}"));
    run.recipe = recipe.iter().map(|&action| action.into()).collect();
    run.settings = recipe_settings(&run.name, len, more)?;
    let mut reached = run.clone();
    run.invariant = Some("runSafety".into());
    run.extra = format!("  val runSafety = safety and (turn == {len} implies ({outcome}))\n");
    reached.name.push_str("-reached");
    reached.invariant = Some("unreached".into());
    reached.expected = Expected::Violation;
    reached.trace = Some(Integer::from(len + 1));
    reached.extra = format!("  val unreached = not(turn == {len} and ({outcome}))\n");
    Ok([Case::try_from(run)?, Case::try_from(reached)?])
}

/// The text of `case.qnt`: the model with each constant bound to its entry of `settings` or to its default, then
/// `extra`, then the action `recipe` where `recipe` holds an action. An entry that names no constant is left out.
fn case_text(settings: &Settings, extra: &str, recipe: &[&str]) -> String {
    let bindings = CONSTANTS
        .iter()
        .map(|&(name, default)| {
            let set = settings.entries().iter().find(|(key, _)| key == name);
            format!("{name} = {}", set.map_or(default, |(_, value)| value))
        })
        .collect::<Vec<_>>()
        .join(", ");
    let extra = extra.to_owned() + &grouped(Some(recipe));
    module("suffixCase", FAMILY, &bindings, &extra)
}

fn closed_cases(cases: &mut Vec<Case>) -> Result<(), Refusal> {
    let named = |name: &str| forms::declaration(FAMILY, format!("{CLOSED}{name}"));
    cases.push(Case::try_from(CaseFields {
        command: Command::Typecheck,
        ..named("typecheck")
    })?);
    let (_, bound) = CONSTANTS[0];
    let bound = Integer::from_digits(false, bound).expect("a bound is a count of steps");
    for (name, step) in CLOSED_HALVES {
        cases.push(Case::try_from(CaseFields {
            invariant: Some("closedSafety".into()),
            depth: Some(Depth::after(&bound)),
            step: Some(step.into()),
            ..named(name)
        })?);
    }
    let owned = |(old, new): (&str, &str)| (old.to_owned(), new.to_owned());
    for &witness in CLOSED_WITNESSES {
        cases.push(Case::try_from(CaseFields {
            invariant: Some(witness.into()),
            expected: Expected::Violation,
            ..named(&format!("reach-{witness}"))
        })?);
    }
    let recipe = PROVED_CUT.concat();
    cases.push(Case::try_from(CaseFields {
        invariant: Some("neverDrainedEntryInCheckpoint".into()),
        expected: Expected::Violation,
        trace: Some(Integer::from(recipe.len() + 1)),
        recipe: recipe.into_iter().map(String::from).collect(),
        ..named("proved-cut-reach-neverDrainedEntryInCheckpoint")
    })?);
    for &(name, property, recipe, mutations) in CLOSED_MUTANTS {
        let recipe = recipe.concat();
        cases.push(Case::try_from(CaseFields {
            invariant: Some(property.into()),
            expected: Expected::Violation,
            trace: Some(Integer::from(recipe.len() + 1)),
            recipe: recipe.into_iter().map(String::from).collect(),
            mutations: mutations.iter().copied().map(owned).collect(),
            ..named(&format!("mutant-{name}"))
        })?);
    }
    for &(name, unread) in CLOSED_BARRED {
        cases.push(Case::try_from(CaseFields {
            invariant: Some(CLOSED_PROPERTY.into()),
            settings: settings(10, &[]),
            depth: Some(Depth::after(&Integer::from(10u64))),
            mutations: vec![owned(CLOSED_BOUND), owned(unread)],
            ..named(name)
        })?);
    }
    cases.push(Case::try_from(CaseFields {
        command: Command::Replay,
        ..forms::declaration(FAMILY, CLOSED_REPLAY.into())
    })?);
    Ok(())
}

fn closed_text(extra: &str, recipe: &[&str]) -> String {
    let recipe = grouped(Some(recipe));
    format!("module suffixCase {{\n  import suffixClosed.* from \"./suffix\"\n{extra}{recipe}}}\n")
}

/// `inputs` relies on the caller to trust `source` when opening `source/suffix.qnt`.
pub(super) fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let f = case.fields();
    let path = forms::pure_joined(source, MODEL);
    let mut model =
        read(&path, close).map_err(|e| Refusal(format!("{}: {}: {e}", f.name, path.display())))?;
    let recipe: Vec<&str> = f.recipe.iter().map(String::as_str).collect();
    if attempt::owns(case) {
        model.truncate(forms::opening_end(model.as_bytes()));
        return attempt::inputs(case, source, model);
    }
    let text = if f.name.starts_with(CLOSED) {
        closed_text(&f.extra, &recipe)
    } else {
        model.truncate(forms::opening_end(model.as_bytes()));
        let reads = |chain: &&Chain| f.name.starts_with(&format!("{CHAIN}{}-", chain.name));
        if CHAINS
            .iter()
            .find(reads)
            .is_some_and(|chain| chain.one_block_reserves)
        {
            let (old, new) = ONE_BLOCK_RESERVES;
            model = forms::mutated(&f.name, model, [&(old.into(), new.into())])?;
        }
        case_text(&f.settings, &f.extra, &recipe)
    };
    let model = forms::mutate(case, model)?;
    Ok(vec![(MODEL.into(), model), ("case.qnt".into(), text)])
}

/// # Errors
///
/// `command` returns an error when a suffix command other than a typecheck or a replay has invariant `None`.
fn command(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    _witness_model: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    if f.command == Command::Typecheck {
        let model = if attempt::owns(case) {
            attempt::MODEL
        } else {
            MODEL
        };
        return Ok(forms::typecheck_argv(quint, model));
    }
    if f.command == Command::Replay {
        let test = match f.name.as_str() {
            CLOSED_REPLAY => CLOSED_REPLAY_TEST,
            _ => REPLAY_TEST,
        };
        return Ok(forms::replay_argv(test));
    }
    let Some(invariant) = f.invariant.as_deref() else {
        return Err(Refusal(format!(
            "{}: a {FAMILY} command needs an invariant",
            f.name
        )));
    };
    let step = if f.recipe.is_empty() {
        f.step.as_deref().filter(|step| !step.is_empty())
    } else {
        Some("recipe")
    };
    Ok(forms::verify_argv(
        quint,
        directory,
        port,
        "suffixCase",
        invariant,
        step,
    ))
}
