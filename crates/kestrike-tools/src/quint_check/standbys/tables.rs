//! The standbys family's directed runs, mutants and recipe reach cases, each table in the family
//! script's order. A row holds at most one instance.

use std::sync::LazyLock;

use super::roots::*;
use crate::quint_check::Settings;

/// Each check pairs a turn of the recipe, counted from 1, with the text the state at that turn
/// must satisfy. A turn is signed, so a row can name a turn outside its recipe on either side.
pub(super) type Checks = &'static [(i64, &'static str)];

/// A run's name, recipe, outcome at its last turn, checks and instance.
pub(super) type RunRow = (
    &'static str,
    Vec<String>,
    &'static str,
    Checks,
    Option<Settings>,
);

/// A mutant's name, the property it violates, its recipe, its ordered `(old, new)` replacements
/// and its instance.
pub(super) type MutantRecipeRow = (
    &'static str,
    &'static str,
    Vec<String>,
    &'static [(&'static str, &'static str)],
    Option<Settings>,
);

/// A recipe reach case's name, recipe, the outcome its last action reaches and its instance.
pub(super) type RecipeRow = (&'static str, Vec<String>, &'static str, Option<Settings>);

#[rustfmt::skip]
pub(super) static RUNS: LazyLock<Vec<RunRow>> = LazyLock::new(|| vec![
    ("capRefusesSecond", chain(&[&DESIGNATED, &op(1, "reserve", 2, 3, 2)]),
        r#"ev.res == "full" and procs.get(1).ss == 0 and st.census.get(1).ver == 1 and listed(st.census.get(1)) == 1 and st.shards.get(1).standby == 2 and st.shards.get(2).standby == 0"#,
        &[], None),
    ("racingReservations", chain(&[&acts(&[r#"begin(0, "reserve", 1, 2)"#, r#"begin(1, "reserve", 2, 3)"#]),
        &times(&["request(0)", "request(1)"], 3), &op(1, "reserve", 2, 3, 2)]),
        r#"ev.res == "full" and procs.get(1).ss == 0 and st.census.get(1).ver == 1 and st.census.get(1).slots.get(1).on and not(st.census.get(1).slots.get(2).on)"#,
        &[(7, r#"ev.res == "reserved" and ev.note == "created""#),
        (8, r#"ev.act == "write" and ev.key == "census" and ev.res == "condition" and procs.get(1).ss == 0"#)], None),
    // Reconciler 0's reservation reads shard 1's record before the owner's bump and decides after
    // reconciler 1's reservation at the new tenure created the census: its write, an entry at the
    // first tenure, loses its condition.
    ("earlierTenureLosesCondition", chain(&[&BUMPED, &acts(&["request(1)", "request(0)", "request(0)"])]),
        r#"ev.act == "write" and ev.key == "census" and ev.res == "condition" and ev.proc == 0 and procs.get(0).ss == 0 and st.census.get(1).ver == 1 and st.census.get(1).slots.get(1) == {on: true, g: 1, owner: 1, e: 2, host: 2}"#,
        &[(7, r#"ev.res == "reserved" and ev.note == "created" and st.census.get(1).slots.get(1).e == 2"#),
        (8, "witnessEarlierTenurePending and procs.get(0).put == {on: true, g: 1, owner: 1, e: 1, host: 2}")], None),
    ("staleReconcilerRefused", chain(&[&RESERVED, &op(1, "reserve", 1, 3, 2), &acts(&["lose(2)", "learn(1, 2)"]),
        &reserve(1, 1, 3), &designate(1, 1, 3), &op(0, "designate", 1, 2, 2), &op(0, "reserve", 1, 2, 2)]),
        r#"ev.res == "taken" and procs.get(0).ss == 0 and st.shards.get(1).standby == 3 and st.shards.get(1).ver == 2 and st.census.get(1).ver == 2 and st.census.get(1).slots.get(1).host == 3"#,
        &[(7, r#"ev.res == "taken" and procs.get(1).ss == 0 and st.census.get(1).ver == 1"#),
        (13, r#"ev.note == "movedOnLoss""#), (17, r#"ev.res == "designated""#), (20, r#"ev.res == "conflict""#)], None),
    ("designateReadsCensusAfterShard", chain(&[&RACING, &designate(1, 1, 3), &acts(&["request(0)"])]),
        r#"ev.res == "conflict" and st.shards.get(1).standby == 3 and st.shards.get(1).ver == 2 and st.census.get(1).slots.get(1).host == 3"#,
        &[(11, r#"ev.note == "movedOnSuspicion""#), (15, r#"ev.res == "designated""#)], None),
    ("releaseReadsShardAfterCensus", chain(&[&RESERVED, &op(1, "release", 1, 1, 0), &acts(&["bump(1)"]),
        &reserve(0, 1, 2), &acts(&["suspect(1, 2)"]), &times(&["request(1)"], 3)]),
        r#"ev.res == "condition" and st.census.get(1).ver == 2 and st.census.get(1).slots.get(1) == {on: true, g: 1, owner: 1, e: 2, host: 2}"#,
        &[(10, r#"ev.res == "reserved" and st.census.get(1).slots.get(1).e == 2"#),
        (12, "procs.get(1).had.e == 1 and procs.get(1).rec.e == 2")], None),
    ("restartConverges", chain(&[&op(0, "reserve", 1, 2, 2), &acts(&[r#"unknown(0, "commit")"#]),
        &op(0, "reserve", 1, 2, 2), &acts(&["crash(0)"]), &op(1, "reserve", 1, 2, 2), &designate(1, 1, 2)]),
        r#"ev.res == "designated" and st.census.get(1).ver == 1 and listed(st.census.get(1)) == 1 and st.census.get(1).slots.get(1).host == 2 and st.shards.get(1).standby == 2 and st.shards.get(1).ver == 2 and procs.get(0) == IDLE and st.orphan == {s: 1, r: 0}"#,
        &[(4, r#"ev.act == "commit" and ev.note == "created" and ev.res == "unknown" and procs.get(0).ss == 0"#),
        (7, r#"ev.res == "listed" and procs.get(0).ss == 1"#), (11, r#"ev.res == "listed""#)], None),
    ("flipReleasesEntry", chain(&[&RESERVED, &acts(&["flip(1, 3)"]), &release(0, 1)]),
        r#"ev.res == "released" and not(st.census.get(1).slots.get(1).on) and st.shards.get(1).g == 2"#, &[], None),
    // One shard's standby from reservation to designation, with no Register step.
    ("enrollOne", chain(&[&reserve(0, 1, 3), &attach(0, 1, 3), &designate(0, 1, 3)]),
        r#"ev.res == "designated" and listed(st.census.get(1)) == 1 and st.volumes.get(1).live == Set(1, 3) and st.volumes.get(1).enrolled == Set(1, 3) and st.shards.get(1).standby == 3"#,
        &[(8, r#"ev.res == "recorded""#), (13, r#"ev.res == "enrolled""#)], Some(S2E.clone())),
    // Host 1 owned shard 1 and stood by shard 2; after its loss host 2 owns both, and host 3's one
    // free slot takes one reservation and refuses the other.
    ("hostInTwoRolesLost", chain(&[&CLAIMED, &op(1, "reserve", 2, 3, 2)]),
        r#"ev.res == "headroom" and procs.get(1).ss == 0 and st.census.get(1).ver == 2 and st.census.get(1).slots.get(1).host == 3 and st.census.get(1).slots.get(2).host == 1"#,
        &[(4, "roles(st, 2) == 2 and st.census.get(1).slots.get(1).host == 2 and st.shards.get(1).owner == 2"),
        (8, r#"ev.res == "reserved""#)], Some(S2H.clone())),
    ("ownerAtRoleLimit", chain(&[&op(0, "reserve", 2, 2, 2), &op(0, "reserve", 2, 2, 0), &acts(&["takeover(2)"]),
        &times(&["request(0)"], 3)]), r#"ev.note == "movedFromOwner" and roles(st, 2) == 2"#,
        &[(3, r#"ev.res == "ineligible""#)], Some(S2H.clone())),
    // After host 2's takeover of shard 1, host 3 is reserved, recorded, enrolled and designated
    // under the new owner.
    ("reEnrollAfterTakeover", chain(&[&CLAIMED, &attach(0, 1, 3), &designate(0, 1, 3)]),
        r#"ev.res == "designated" and st.shards.get(1) == {g: 1, owner: 2, e: 2, standby: 3, ver: 3} and st.volumes.get(1).live == Set(1, 2, 3) and st.volumes.get(1).enrolled == Set(1, 2, 3)"#,
        &[(8, r#"ev.res == "reserved""#), (12, r#"ev.res == "recorded""#), (17, r#"ev.res == "enrolled""#)],
        Some(S2H.clone())),
    // Host 3 takes shard 1 over between a reservation's census read and its volume read: the
    // current report lists shard 1 as owned, so its still-listed entry counts as pending and the
    // reservation refuses Headroom.
    ("headroomAfterTakeoverBetweenReads", chain(&[&LOST_1, &acts(&[r#"begin(1, "reserve", 2, 3)"#, "takeover(1)",
        "request(1)", "request(1)"])]),
        r#"ev.res == "headroom" and procs.get(1) == IDLE and st.shards.get(1).owner == 3 and st.census.get(1).ver == 1 and st.census.get(1).slots.get(2).host == 1"#,
        &[], Some(CROSS_BOTH.clone())),
    // Host 3 enrolls on shard 1 between a reservation's census read and its volume read: the
    // current report lists shard 1 in the standby role, so the reservation of shard 2 commits.
    ("reservedAfterEnrollBetweenReads", chain(&[&reserve(0, 1, 3), &op(0, "record", 1, 3, 3),
        &acts(&["attachEnds(1, 3, true)", r#"begin(1, "reserve", 2, 3)"#]), &op(0, "enroll", 1, 3, 3),
        &times(&["request(1)"], 3)]),
        r#"ev.res == "reserved" and st.census.get(1).slots.get(2).host == 3 and st.volumes.get(1).enrolled == Set(1, 3)"#,
        &[(14, r#"ev.res == "enrolled""#)], Some(overlay(&S2E, &[("USED", "Map(1 -> 0, 2 -> 0, 3 -> 1)")]))),
    // Reconciler 1 renews host 3's entry at the next attempt while reconciler 0 records host 3's
    // attach under the earlier slot; after another bump the release keeps the renewed entry, and
    // the attach stays charged.
    ("renewedEntryKeptWhileRecording", chain(&[&reserve(0, 1, 3), &op(0, "record", 1, 3, 1), &acts(&["bump(1)"]),
        &reserve(1, 1, 3), &acts(&["bump(1)"]), &op(1, "release", 1, 1, 2), &acts(&["request(0)", "request(0)"])]),
        r#"ev.res == "recorded" and st.census.get(1).slots.get(1) == {on: true, g: 1, owner: 1, e: 2, host: 3} and st.volumes.get(1).live == Set(1, 3)"#,
        &[(11, r#"ev.res == "reserved" and st.census.get(1).slots.get(1).e == 2"#),
        (15, r#"ev.res == "keptRecording""#)], Some(overlay(&S2E, &[("USED", "Map(1 -> 0, 2 -> 0, 3 -> 2)")]))),
    // Shard 1's owner and standby are lost; host 3 is reserved, recorded, enrolled and designated.
    ("freshHostAfterDoubleLoss", chain(&[&DOUBLE_LOSS, &reserve(0, 1, 3), &attach(0, 1, 3), &designate(0, 1, 3)]),
        r#"ev.res == "designated" and st.shards.get(1).standby == 3 and st.shards.get(1).g == 1 and st.volumes.get(1) == {live: Set(1, 2, 3), enrolled: Set(1, 2, 3), ver: 3}"#,
        &[(8, r#"ev.res == "reserved""#), (12, r#"ev.res == "recorded""#), (17, r#"ev.res == "enrolled""#)],
        Some(DOUBLE.clone())),
    // Shard 1's owner transfers it to host 2, its named standby, which clears the standby;
    // reconciler 0 moves the census entry off the new owner to host 3 and designates host 3.
    ("transferThenRedesignate", chain(&[&DESIGNATED, &acts(&["transfer(1)"]), &reserve(0, 1, 3), &designate(0, 1, 3)]),
        r#"ev.res == "designated" and st.shards.get(1).owner == 2 and st.shards.get(1).e == 2 and st.shards.get(1).standby == 3 and st.census.get(1).slots.get(1).host == 3 and listed(st.census.get(1)) == 1"#,
        &[(9, r#"ev.act == "transfer" and st.shards.get(1).standby == 0"#), (13, r#"ev.note == "movedFromOwner""#)],
        None),
    // Host 2's recorded attach of shard 1's volume fails for good; the slot moves to host 3 on that
    // evidence.
    ("attachFailedMovesSlot", chain(&[&reserve(0, 1, 2), &op(0, "record", 1, 2, 3), &acts(&["attachEnds(1, 2, false)"]),
        &reserve(1, 1, 3), &attach(1, 1, 3), &designate(1, 1, 3)]),
        r#"ev.res == "designated" and st.shards.get(1).standby == 3 and st.census.get(1).slots.get(1).host == 3 and st.volumes.get(1).live == Set(1, 2, 3) and st.volumes.get(1).enrolled == Set(1, 3)"#,
        &[(9, r#"ev.res == "failed" and st.volumes.get(1).live == Set(1, 2) and st.volumes.get(1).enrolled == Set(1) and st.failed.contains((1, 2)) and not(st.attached.contains((1, 2)))"#),
        (13, r#"ev.note == "movedOnFailedAttach""#)], Some(S2E.clone())),
    // The host that owned two shards and stood by the third is lost. Reconciler 0 re-reserves shard
    // 1 for host 3, which attaches, enrolls and is designated; then the cap refuses shard 2's
    // reservation for host 4 while shards 1 and 3 name standbys.
    ("stormOwnerOfTwo", chain(&[&STORM_CLAIMED, &attach(0, 1, 3), &designate(0, 1, 3), &op(1, "reserve", 2, 4, 2)]),
        r#"ev.res == "full" and procs.get(1).ss == 0 and st.census.get(1).ver == 2 and listed(st.census.get(1)) == 2 and st.shards.get(1).standby == 3 and st.shards.get(3).standby == 1 and st.shards.get(2).standby == 0"#,
        &[(7, r#"ev.note == "movedFromOwner""#), (20, r#"ev.res == "designated""#)], Some(S3.clone())),
    // The housekeeping release runs before the re-reservation: shard 2 takes the slot shard 1's
    // takeover freed, and the cap refuses shard 1.
    ("slotTakenAfterTakeover", chain(&[&STORM_FREED, &reserve(1, 2, 4), &op(0, "reserve", 1, 3, 2)]),
        r#"ev.res == "full" and procs.get(0).ss == 0 and st.census.get(1).ver == 3 and st.census.get(1).slots.get(2).on and not(st.census.get(1).slots.get(1).on)"#,
        &[(7, r#"ev.res == "released""#), (11, r#"ev.note == "newEntry""#)], Some(S3.clone())),
    // The loop's order for a standby contender: the re-reservation runs first, shard 1 keeps its
    // slot, and the cap refuses shard 2.
    ("slotKeptUnderLoopOrder", chain(&[&STORM_CLAIMED, &op(0, "release", 1, 1, 2), &op(1, "reserve", 2, 4, 2)]),
        r#"ev.res == "full" and procs.get(1).ss == 0 and st.census.get(1).ver == 2 and st.census.get(1).slots.get(1).host == 3 and not(st.census.get(1).slots.get(2).on)"#,
        &[(7, r#"ev.note == "movedFromOwner""#), (10, r#"ev.res == "keptCurrent""#)], Some(S3.clone())),
    // The loop's order for a fresh contender: shard 2's owner is lost with no standby, so its fresh
    // need withholds shard 1's re-reservation; the release drops the entry shard 1's takeover left,
    // shard 2 takes the slot and names host 4, and the cap refuses shard 1's re-reservation.
    ("freshTakesStaleEntry", chain(&[&STORM_FREED, &reserve(0, 2, 4), &attach(0, 2, 4), &designate(0, 2, 4),
        &op(1, "reserve", 1, 3, 2)]),
        r#"ev.res == "full" and procs.get(1).ss == 0 and listed(st.census.get(1)) == 2 and st.census.get(1).slots.get(2).host == 4 and not(st.census.get(1).slots.get(1).on) and st.shards.get(2).standby == 4 and st.shards.get(1).standby == 0"#,
        &[(7, r#"ev.res == "released""#), (11, r#"ev.note == "newEntry""#), (15, r#"ev.res == "recorded""#),
        (20, r#"ev.res == "enrolled""#), (24, r#"ev.res == "designated""#)], Some(S3.clone())),
    // Reconciler 0's reservation of shard 2 for host 2 commits with no reply, leaving host 2 at the
    // role limit and neither reconciler holding the slot; reconciler 1's reservation of the same
    // shard and host finds it listed.
    ("listedAfterUnknownAtLimit", chain(&[&STORM_FREED, &op(0, "reserve", 2, 2, 2), &acts(&[r#"unknown(0, "commit")"#]),
        &op(1, "reserve", 2, 2, 2)]),
        r#"ev.res == "listed" and procs.get(1).ss == 2 and procs.get(1).slot == st.census.get(1).slots.get(2) and procs.get(0).ss == 0 and st.census.get(1).ver == 3 and roles(st, 2) == ROLES"#,
        &[(11, r#"ev.act == "commit" and ev.note == "newEntry" and procs.get(0).ss == 0 and procs.get(1).ss == 0"#)],
        Some(S3.clone())),
    // Host 3, at the role limit with shard 1's entry, has its attach recorded; after the owner's
    // bump reconciler 1 renews host 3's entry at the new attempt.
    ("renewedAtLimitAfterBump", chain(&[&STORM_CLAIMED, &op(0, "record", 1, 3, 3), &acts(&["bump(1)"]),
        &reserve(1, 1, 3)]),
        r#"ev.act == "write" and ev.note == "entry" and st.census.get(1).ver == 3 and roles(st, 3) == ROLES and st.census.get(1).slots.get(1) == {on: true, g: 1, owner: 2, e: 3, host: 3} and st.volumes.get(1).live.contains(3)"#,
        &[(11, r#"ev.res == "recorded""#)], Some(S3.clone())),
    // Host 2's end is decided; reconciler 0's designation of host 3 writes next, reconciler 1 moves
    // the slot to host 2 on its false suspicion of host 3, and its designation of host 2 reads the
    // volume record before the end lands. Host 3's designation commits, and host 2's then reads the
    // new shard record and replaces it: the record names host 2, whose attach ended after the
    // designation's volume read.
    ("designationBehindRivalRacesEnd", chain(&[&acts(&["endRead(1, 2)"]), &reserve(0, 1, 3),
        &op(0, "designate", 1, 3, 2), &acts(&["suspect(1, 3)"]), &reserve(1, 1, 2),
        &acts(&[r#"begin(1, "designate", 1, 2)"#, "endWrite(1, 2)", "request(0)"]), &times(&["request(1)"], 3)]),
        r#"ev.note == "replaced" and st.shards.get(1).standby == 2 and not(st.volumes.get(1).live.contains(2)) and en.raced == Set((1, 2))"#,
        &[(16, r#"ev.note == "named" and st.shards.get(1).standby == 3 and en.raced == Set()"#)], None),
]);

#[rustfmt::skip]
pub(super) static MUTANTS: LazyLock<Vec<MutantRecipeRow>> = LazyLock::new(|| vec![
    ("admit-ignores-cap", "CensusUnderCap", chain(&[&RESERVED, &reserve(1, 2, 3)]), &[(FULL_LINE, "")], None),
    ("census-write-ignores-version", "CensusUnderCap", both_reserve(2), IGNORES_CENSUS_VERSION, None),
    // Both reservations of shard 1 read the empty census, and the second write takes host 2's new
    // slot.
    ("census-write-ignores-version-one-shard", "SlotMovesOnlyOnEvidence", both_reserve(1), IGNORES_CENSUS_VERSION,
        None),
    // Reconciler 1's release prepares to drop host 2's entry on its learned loss; reconciler 0 then
    // moves the slot to host 3, and the release's write drops host 3's entry.
    ("census-write-ignores-version-stale-release", "SlotMovesOnlyOnEvidence", chain(&[&RESERVED, &acts(&["bump(1)",
        "lose(2)", "learn(1, 2)", "learn(0, 2)"]), &op(1, "release", 1, 1, 2), &reserve(0, 1, 3),
        &acts(&["request(1)"])]), IGNORES_CENSUS_VERSION, None),
    ("release-at-current-target", "StandbyCovered", UNCOVERED.clone(), &[(CURRENT_LINE, "")], None),
    ("release-at-current-target-two-shards", "StandbysUnderCap", chain(&[&UNCOVERED, &reserve(1, 2, 3),
        &designate(1, 2, 3)]), &[(CURRENT_LINE, "")], None),
    ("release-ignores-standby", "StandbyCovered", chain(&[&DESIGNATED, &acts(&["bump(1)", "suspect(1, 2)"]),
        &release(1, 1)]), &[(STANDBY_LINE, "")], None),
    // The release's shard read precedes a bump, a reservation and a designation at the new tenure.
    ("release-reads-shard-first", "StandbyCovered", chain(&[&RENEWED, &acts(&["suspect(1, 2)"]),
        &times(&["request(1)"], 3)]), RELEASE_FIRST, None),
    // After the owner's bump, the release drops host 2's entry while host 2 holds a live attach.
    ("release-ignores-live", "SlotMovesOnlyOnEvidence", chain(&[&RESERVED, &acts(&["bump(1)"]), &release(1, 1)]),
        &[(LIVE_LINE, "")], None),
    // Under the shortened order a designation makes two requests after its start.
    ("designate-skips-census", "NewerDesignationStands", chain(&[&RESERVED, &MOVE, &op(1, "designate", 1, 3, 2),
        &op(0, "designate", 1, 2, 2)]), SKIPS_CENSUS, None),
    ("designate-reads-census-first", "NewerDesignationStands", chain(&[&RACING, &designate(1, 1, 3),
        &acts(&["request(0)", "request(0)"])]), CENSUS_FIRST, None),
    ("designate-skips-stale", "FeasibleSlot", chain(&[&DESIGNATED, &acts(&["takeover(1)"]), &designate(0, 1, 2)]),
        SKIPS_STALE, None),
    // Reconciler 0's designation of host 2 at the first attempt passes its shard read after the
    // owner's bump, and its write names host 2 after a release dropped the entry.
    ("stale-ignores-attempt", "StandbyCovered", chain(&[&RESERVED, &acts(&["bump(1)"]), &op(0, "designate", 1, 2, 2),
        &OVERTAKEN]),
        &[(STALE_CHECK, r#"not(q.rec.g == q.slot.g and q.rec.owner == q.slot.owner)) ended(q, "stale")"#)], None),
    // Reconciler 0's designation reads the volume record before host 2's takeover, a flip back to
    // host 1 and its fresh acquisition, then passes its shard read at the second generation; a
    // release drops the entry before its write.
    ("stale-ignores-generation", "StandbyCovered", chain(&[&DESIGNATED, &acts(&[r#"begin(0, "designate", 1, 2)"#,
        "takeover(1)", "flip(1, 1)", "fresh(1)", "request(0)", "request(0)"]), &release(1, 1), &acts(&["request(0)"])]),
        &[(STALE_CHECK, r#"not(q.rec.owner == q.slot.owner and q.rec.e == q.slot.e)) ended(q, "stale")"#)], None),
    // Reconciler 0's pending designation of host 2 lands after reconciler 1 moved the slot and
    // designated host 3.
    ("designate-write-ignores-version", "NewerDesignationStands", chain(&[&DESIGNATING, &MOVE, &designate(1, 1, 3),
        &acts(&["request(0)"])]),
        &[(r#"else if (w.key == "shard") s.shards.get(w.s).ver == w.expect"#, r#"else if (w.key == "shard") true"#)],
        None),
    ("reserve-moves-live-incumbent", "SlotMovesOnlyOnEvidence", chain(&[&RESERVED, &reserve(1, 1, 3)]),
        &[(TAKEN_LINE, "")], None),
    // Under the reversed order the reservation's start reads the shard record.
    ("reserve-reads-shard-first", "EntryTargetAdvances", chain(&[&op(0, "reserve", 1, 2, 0), &acts(&["bump(1)"]),
        &reserve(1, 1, 2), &times(&["request(0)"], 3)]),
        &[(RESERVE_ORDER, r#"if (op == "reserve") ["shard", "census", "volume", "write"]"#)], None),
    ("owner-as-candidate", "FeasibleSlot", reserve(0, 1, 1),
        &[(r#"if (p.rec.e == 0 or p.h == p.rec.owner) ended(p, "ineligible")"#, r#"if (p.rec.e == 0) ended(p, "ineligible")"#)],
        None),
    // A release drops host 3's entry while reconciler 0 records host 3's attach under that slot,
    // and the slot the entry held goes to an attachment outside the census.
    ("release-ignores-recording", "HostAttachmentsWithinLimit", chain(&[&CLAIMED, &op(0, "record", 1, 3, 1),
        &acts(&["bump(1)"]), &release(1, 1), &acts(&["request(0)", "request(0)", "occupy(3)",
        "attachEnds(1, 3, true)"])]), IGNORES_RECORDING, Some(S2H.clone())),
    // Reconciler 0's attach record write is held when a release drops host 3's entry; the write
    // lands later, and its live event lets a new reservation of host 3 skip Headroom after an
    // outside attachment fills the host.
    ("release-ignores-held-record", "HostAttachmentsWithinLimit", chain(&[&CLAIMED, &op(0, "record", 1, 3, 1),
        &acts(&[r#"unknown(0, "hold")"#, "bump(1)"]), &release(1, 1), &acts(&["deliver", "occupy(3)"]),
        &reserve(0, 1, 3)]), IGNORES_HELD_RECORD, Some(S2H.clone())),
    // Reconciler 0, idle and holding host 3's slot, begins the attach record after a release
    // decided to drop the entry and before that drop commits.
    ("record-after-drop-decision", "HostAttachmentsWithinLimit", chain(&[&CLAIMED, &acts(&["bump(1)"]),
        &op(1, "release", 1, 1, 2), &acts(&[r#"begin(0, "record", 1, 3)"#, "request(1)"]), &times(&["request(0)"], 3),
        &acts(&["occupy(3)", "attachEnds(1, 3, true)"])]), &[(DROP_GUARD, "")], Some(S2H.clone())),
    // Reconciler 1's release decides to drop host 3's entry and its census write is held;
    // reconciler 0, idle and holding host 3's slot, begins the attach record, and the held drop
    // lands before the record's volume write.
    ("record-after-held-drop", "HostAttachmentsWithinLimit", chain(&[&CLAIMED, &acts(&["bump(1)"]),
        &op(1, "release", 1, 1, 2), &acts(&[r#"unknown(1, "hold")"#, r#"begin(0, "record", 1, 3)"#, "deliver"]),
        &times(&["request(0)"], 3), &acts(&["occupy(3)", "attachEnds(1, 3, true)"])]), &[(HELD_DROP, "")],
        Some(S2H.clone())),
    // Reconciler 0, holding host 3's slot, begins the attach record after a release dropped the
    // entry; an attachment outside the census takes the slot the entry held, and the attach
    // completes.
    ("record-ignores-listing", "HostAttachmentsWithinLimit", chain(&[&CLAIMED, &acts(&["bump(1)"]), &release(1, 1),
        &op(0, "record", 1, 3, 3), &acts(&["occupy(3)", "attachEnds(1, 3, true)"])]), IGNORES_LISTING,
        Some(S2H.clone())),
    ("pending-uncounted", "HostAttachmentsWithinLimit", chain(&[&CLAIMED, &reserve(1, 2, 3)]), PENDING_UNCOUNTED,
        Some(S2H.clone())),
    // Reconciler 0 holds the census write of shard 1's reservation for host 3; an attachment
    // outside the census takes a slot on host 3 before the held census write lands.
    ("occupy-during-held-reservation", "HostAttachmentsWithinLimit", chain(&[&LOST_1, &acts(&["takeover(1)"]),
        &op(0, "reserve", 1, 3, 2), &acts(&[r#"unknown(0, "hold")"#, "occupy(3)", "deliver"])]), &[OCCUPY_HELD],
        Some(S2H.clone())),
    // Host 3 enrolls before its attach completes, so shard 1's entry stops counting as pending
    // while the attach is not yet counted as used, and the second reservation commits past the
    // limit.
    ("enroll-before-attach", "HostAttachmentsWithinLimit", chain(&[&CLAIMED, &op(0, "record", 1, 3, 3),
        &op(0, "enroll", 1, 3, 3), &reserve(1, 2, 3)]), ENROLL_BEFORE_ATTACH, Some(S2H.clone())),
    // A reconciler that holds no slot records host 2's attach of shard 1's volume.
    ("attach-before-reservation", "AttachFollowsReservation", op(0, "record", 1, 2, 2), &[(RECORD_GUARD, "")],
        Some(S2E.clone())),
    // Host 1's enrollment on shard 2 reads the volume record before a flip, and its write lands on
    // the new volume's record; after the fresh acquisition host 1 is reserved and designated there
    // with no live attach.
    ("volume-write-ignores-version", "DesignatedIsEnrolled", chain(&[&reserve(0, 2, 1), &op(0, "record", 2, 1, 3),
        &acts(&["attachEnds(2, 1, true)"]), &acts(&[r#"begin(0, "enroll", 2, 1)"#, "request(0)", "flip(2, 3)",
        "request(0)", "request(0)", "fresh(2)"]), &reserve(1, 2, 1), &designate(1, 2, 1)]),
        &[("    else s.volumes.get(w.s).ver == w.expect\n", "    else true\n")], None),
    // The premise control of true loss evidence: reconciler 0 falsely suspects host 2 and takes
    // shard 1's slot for host 3, and reconciler 1 falsely suspects host 3 and moves the slot off it
    // while host 3's recorded attach is in flight, so that attach is counted nowhere until it
    // completes.
    ("false-suspicion-headroom", "HostAttachmentsWithinLimit", chain(&[&acts(&["suspect(0, 2)"]), &reserve(0, 1, 3),
        &op(0, "record", 1, 3, 3), &acts(&["suspect(1, 3)"]), &reserve(1, 1, 2), &acts(&["lose(1)", "learn(0, 1)"]),
        &reserve(0, 2, 3), &acts(&["attachEnds(1, 3, true)"])]), &[], Some(overlay(&S2H, &[("SUSPECTS", "2"),
        ("OCCUPY", "0")]))),
    // The transfer keeps the standby it named owner, so the record names one host owner and
    // standby.
    ("transfer-keeps-standby", "FeasibleSlot", chain(&[&DESIGNATED, &acts(&["transfer(1)"])]),
        &[("{...r, e: r.e + 1, owner: r.standby, standby: 0, ver: r.ver + 1}", "{...r, e: r.e + 1, owner: r.standby, standby: r.standby, ver: r.ver + 1}")],
        None),
    // The transfer makes a named standby owner though its attach ended in a race with its
    // designation.
    ("transfer-ignores-target-attach", "OwnerHoldsItsAttach", chain(&[&acts(&["endRead(1, 2)"]), &DESIGNATING,
        &acts(&["endWrite(1, 2)", "request(0)", "transfer(1)"])]),
        &[("r.e + 1 < EMAX, targetReady,", "r.e + 1 < EMAX,")], None),
    // After the owner's bump, the transfer takes the last attempt, which the new owner needs for
    // its own bump.
    ("transfer-spends-last-attempt", "TransferLeavesBump", chain(&[&DESIGNATED, &acts(&["bump(1)", "transfer(1)"])]),
        &[("r.e + 1 < EMAX, targetReady,", "r.e < EMAX, targetReady,")], None),
    // The takeover makes a named standby owner though its attach ended in a race with its
    // designation.
    ("takeover-ignores-end", "OwnerHoldsItsAttach", chain(&[&acts(&["endRead(1, 2)"]), &DESIGNATING,
        &acts(&["endWrite(1, 2)", "request(0)", "takeover(1)"])]), &[("r.e < EMAX, ready,", "r.e < EMAX,")], None),
    // The end lands while a designation of host 2 writes next, and that write is lost. A second
    // designation, begun after the end with no enrollment check, names host 2: its volume read
    // showed no live attach, so the record names a standby whose attach ended in no race with that
    // designation.
    ("designate-unenrolled-after-race", "DesignatedIsEnrolled", chain(&[&acts(&["endRead(1, 2)"]), &DESIGNATING,
        &acts(&["endWrite(1, 2)", r#"unknown(0, "lost")"#]), &designate(0, 1, 2)]), &[(UNENROLLED_LINE, "")], None),
    // A landed end clears the failure of an attach that failed for good: host 3's entry stopped
    // owing a slot when its attach failed, an attachment outside the census took that slot, and
    // after the end the entry owes an attach again.
    ("end-clears-failed", "HostAttachmentsWithinLimit", chain(&[&LOST_1, &reserve(0, 2, 3), &op(0, "record", 2, 3, 2),
        &acts(&["attachEnds(2, 3, false)", "occupy(3)", "endRead(2, 3)", "endWrite(2, 3)"])]),
        &[("attached: if (owner) st.attached else st.attached.exclude(Set((s, h)))},", "attached: if (owner) st.attached else st.attached.exclude(Set((s, h))), failed: st.failed.exclude(Set((s, h)))},")],
        Some(S2H.clone())),
    // A landed end keeps the ended attach's enrolled pair: a later designation of the host passes
    // its enrollment check and names a standby with no live attach.
    ("end-keeps-enrolled", "DesignatedIsEnrolled", chain(&[&acts(&["endRead(1, 2)"]), &RESERVED,
        &acts(&["endWrite(1, 2)"]), &designate(0, 1, 2)]),
        &[("enrolled: v.enrolled.exclude(Set(h)),", "enrolled: v.enrolled,")], None),
    // The enrollment of a host with a completed attach and no live attach writes its pair: deposed
    // owner 2, whose end left it its attachment, enrolls with no attach record, and the volume
    // record enrolls a pair with no live attach.
    ("enroll-unattached", "EnrolledIsLive", chain(&[&DEPOSED, &op(0, "enroll", 1, 2, 2)]), &[(UNATTACHED_LINE, "")],
        None),
    // The premise control of the attach call following its record: the control plane completes host
    // 3's attach of both volumes before any attach record or census entry names host 3.
    ("attach-before-record", "HostAttachmentsWithinLimit", acts(&["attachEnds(1, 3, true)", "attachEnds(2, 3, true)"]),
        ATTACH_BEFORE_RECORD, Some(S2H.clone())),
    // The premise control of a final failure: host 3's recorded attach fails for good, so its entry
    // stops owing a slot; an attachment outside the census takes that slot, and the attach then
    // completes.
    ("failed-attach-completes", "HostAttachmentsWithinLimit", chain(&[&CLAIMED, &op(0, "record", 1, 3, 3),
        &acts(&["attachEnds(1, 3, false)", "occupy(3)", "attachEnds(1, 3, true)"])]), FAILED_ATTACH_COMPLETES,
        Some(S2H.clone())),
    // The premise control of no answer after an end: host 3's recorded attach ends before the
    // control plane answers it, a release drops its entry on the ended record, an attachment
    // outside the census takes the slot the entry owed, and the attach then completes.
    ("ended-attach-completes", "HostAttachmentsWithinLimit", chain(&[&CLAIMED, &op(0, "record", 1, 3, 3),
        &acts(&["endRead(1, 3)", "endWrite(1, 3)", "bump(1)"]), &release(1, 1), &acts(&["occupy(3)",
        "attachEnds(1, 3, true)"])]), ENDED_ATTACH_COMPLETES, Some(S2H.clone())),
    // The premise control of no flip where the attachment limit binds: two flips make host 3, with
    // one free attachment slot, the owner of both shards on volumes it attaches.
    ("flip-at-attach-limit", "HostAttachmentsWithinLimit", acts(&["flip(1, 3)", "flip(2, 3)"]), &[],
        Some(overlay(&S2H, &[("GMAX", "2")]))),
    // After a census write loses its condition, the reservation retries with the host it planned,
    // past the role limit.
    ("retry-without-replan", "StandbyRolesWithinHostLimit", chain(&[&STORM_RACING, &acts(&["request(0)", "request(1)"]),
        &times(&["request(1)"], 4)]), RETRY_WITHOUT_REPLAN, Some(S3.clone())),
    // A fresh contender takes a live named standby's entry: after shard 1 names host 3 and the
    // owner bumps, the release drops the entry with neither the standby nor the live-attach guard,
    // and shard 2's fresh host is designated, so three shards name standbys under a cap of two.
    ("fresh-takes-live-standby-entry", "StandbysUnderCap", chain(&[&STORM_CLAIMED, &attach(0, 1, 3),
        &designate(0, 1, 3), &acts(&["bump(1)"]), &release(1, 1), &reserve(1, 2, 4), &attach(1, 2, 4),
        &designate(1, 2, 4)]), &[(STANDBY_LINE, ""), (LIVE_LINE, "")], Some(S3.clone())),
    // Reconciler 1 maps shard 2 to another zone, whose census it reserves and designates under.
    ("zones-disagree", "StandbysUnderCap", chain(&[&STORM, &reserve(1, 2, 4), &attach(1, 2, 4), &designate(1, 2, 4)]),
        &[("pure def zoneOf(r: int, s: int): int = ZONE", "pure def zoneOf(r: int, s: int): int = if (r == 1 and s == 2) 2 else ZONE")],
        Some(S3.clone())),
    // With a one-role limit, reconciler 0 falsely suspects host 2 and moves shard 1's slot to host
    // 4; host 2, shard 1's named standby, then takes shard 1 over while reconciler 1's entry for
    // shard 3 names it, two roles.
    ("false-suspicion-roles", "StandbyRolesWithinHostLimit", chain(&[&STORM, &acts(&["suspect(0, 2)"]),
        &reserve(0, 1, 4), &reserve(1, 3, 2), &acts(&["takeover(1)"])]), &[], Some(overlay(&S3, &[("SUSPECTS", "1"),
        ("ROLES", "1")]))),
    // The premise control of no flip where the role limit binds: two flips make host 3, the owner
    // of shard 3, the owner of all three shards.
    ("flip-at-role-limit", "StandbyRolesWithinHostLimit", acts(&["flip(1, 3)", "flip(2, 3)"]), &[],
        Some(overlay(&S3, &[("GMAX", "2")]))),
    ("ineligible-ignores-unacquired", "FeasibleSlot", chain(&[&acts(&["flip(1, 3)"]), &reserve(0, 1, 2)]),
        &[(r#"if (p.rec.e == 0 or p.h == p.rec.owner) ended(p, "ineligible")"#, r#"if (p.h == p.rec.owner) ended(p, "ineligible")"#)],
        None),
]);

#[rustfmt::skip]
pub(super) static RECIPES: LazyLock<Vec<RecipeRow>> = LazyLock::new(|| vec![
    // Reconciler 0's census read after the move refuses Conflict before any designation of host 3.
    ("conflictBeforeDesignation", chain(&[&RACING, &acts(&["request(0)"])]),
        r#"ev.res == "conflict" and ev.proc == 0 and st.shards.get(1) == {g: 1, owner: 1, e: 1, standby: 0, ver: 1} and st.census.get(1).slots.get(1) == {on: true, g: 1, owner: 1, e: 1, host: 3}"#,
        None),
    // Reconciler 0's pending designation of host 2 loses its version condition to host 3's
    // designation at the same tenure.
    ("designationOvertaken", chain(&[&DESIGNATING, &MOVE, &designate(1, 1, 3), &acts(&["request(0)"])]),
        r#"ev.act == "write" and ev.key == "shard" and ev.res == "condition" and ev.proc == 0 and st.shards.get(1) == {g: 1, owner: 1, e: 1, standby: 3, ver: 2}"#,
        None),
    // A held shard write is refused at delivery after the owner's bump.
    ("heldDeliveryRefused", chain(&[&DESIGNATING, &acts(&[r#"unknown(0, "hold")"#, "bump(1)", "deliver"])]),
        r#"ev.act == "deliver" and ev.res == "refused" and st.shards.get(1) == {g: 1, owner: 1, e: 2, standby: 0, ver: 2}"#,
        None),
    // A move admitted on the false suspicion keeps that grounds when the held write lands after
    // host 2's loss.
    ("suspicionHeldAcrossLoss", chain(&[&RESERVED, &acts(&["suspect(1, 2)"]), &op(1, "reserve", 1, 3, 2),
        &acts(&[r#"unknown(1, "hold")"#, "lose(2)", "deliver"])]),
        r#"ev.act == "deliver" and ev.res == "committed" and ev.note == "movedOnSuspicion" and st.census.get(1).slots.get(1).host == 3"#,
        None),
    // A release drops host 2's entry on the loss its reconciler learned.
    ("releaseDropsOnLoss", chain(&[&RESERVED, &acts(&["bump(1)", "lose(2)", "learn(1, 2)"]), &release(1, 1)]),
        r#"ev.res == "released" and not(st.census.get(1).slots.get(1).on) and SlotMovesOnlyOnEvidence"#, None),
    // Host 2's end is decided before its reservation; reconciler 0's designation of host 2 has read
    // the volume record when the end lands, and the designation then commits naming host 2.
    ("designationRacesEnd", chain(&[&acts(&["endRead(1, 2)"]), &DESIGNATING, &acts(&["endWrite(1, 2)", "request(0)"])]),
        "witnessNamedEnded and st.shards.get(1).standby == 2 and not(st.volumes.get(1).live.contains(2))", None),
    // Host 2's attach of shard 1's volume is decided to end before host 2 holds the slot and ends
    // after; after the owner's bump a release drops the entry, whose host the volume record no
    // longer shows live.
    ("releasedAfterEnd", chain(&[&acts(&["endRead(1, 2)"]), &RESERVED, &acts(&["endWrite(1, 2)", "bump(1)"]),
        &release(1, 1)]), "witnessReleasedAfterEnd and not(st.volumes.get(1).live.contains(2))", None),
    // Host 4's reservation on shard 1 refuses Closed at `VOLMAX` live attaches; host 3's attach
    // ends, and host 4's reservation and attach record then complete in the slot that end freed.
    ("reopenedAfterEnd", chain(&[&op(0, "reserve", 1, 4, 2), &acts(&["endRead(1, 3)", "endWrite(1, 3)"]),
        &reserve(0, 1, 4), &op(0, "record", 1, 4, 3)]),
        "witnessReopenedAfterEnd and st.volumes.get(1).live == Set(1, 2, 4)", Some(S4.clone())),
    // Host 2's end is decided while the record names no standby; reconciler 0 reserves and
    // designates host 2, and the end then lands with no designation in flight.
    ("designationBeforeEndLands", chain(&[&acts(&["endRead(1, 2)"]), &RESERVED, &designate(0, 1, 2),
        &acts(&["endWrite(1, 2)"])]),
        r#"en.raced.contains((1, 2)) and st.shards.get(1).standby == 2 and not(st.volumes.get(1).live.contains(2)) and procs.get(0).op == "idle""#,
        None),
    // Host 2's end is decided; host 2 is designated and takes the shard over, and the end lands on
    // the owner, which keeps its attach.
    ("endLandsOnOwner", chain(&[&acts(&["endRead(1, 2)"]), &DESIGNATED, &acts(&["takeover(1)", "endWrite(1, 2)"])]),
        "st.shards.get(1).owner == 2 and st.attached.contains((1, 2)) and not(st.volumes.get(1).live.contains(2)) and en.endedOwners.contains((1, 2))",
        None),
    // Host 3's end of shard 2's volume is decided, host 1's attach record then writes that volume
    // record, and the end refuses on the moved version with no write.
    ("endRefusedOnMovedVolume", chain(&[&acts(&["endRead(2, 3)"]), &reserve(0, 2, 1), &op(0, "record", 2, 1, 3),
        &acts(&["endWrite(2, 3)"])]),
        r#"ev.act == "endRefused" and st.volumes.get(2).live.contains(3) and en.ending == Set()"#, None),
    // Host 2 takes shard 1 over with its end decided, host 3 is designated, the end lands on owner
    // 2, which keeps its attachment, and host 3 takes over: host 2's enrollment refuses, since the
    // volume record shows it no live attach.
    ("enrollRefusedUnattached", chain(&[&DEPOSED, &acts(&[r#"begin(0, "enroll", 1, 2)"#, "request(0)"])]),
        r#"ev.res == "unattached" and st.shards.get(1).owner == 3 and st.attached.contains((1, 2)) and not(st.volumes.get(1).live.contains(2)) and not(st.volumes.get(1).enrolled.contains(2))"#,
        None),
    // Host 1's live attach of shard 2's volume has no pair; after the owner's bump the release
    // keeps its entry.
    ("unenrolledKeepsLive", chain(&[&reserve(0, 2, 1), &op(0, "record", 2, 1, 3), &acts(&["bump(2)"]),
        &op(1, "release", 2, 1, 2)]),
        r#"ev.res == "keptLive" and st.census.get(1).ver == 1 and st.census.get(1).slots.get(2) == {on: true, g: 1, owner: 2, e: 1, host: 1} and st.volumes.get(2).live.contains(1) and not(st.volumes.get(2).enrolled.contains(1))"#,
        None),
    // An attach record that read the volume record before a flip refuses at its shard read with no
    // write.
    ("recordRefusedAtFlip", chain(&[&reserve(0, 2, 1), &acts(&[r#"begin(0, "record", 2, 1)"#, "flip(2, 3)", "fresh(2)",
        "request(0)"])]),
        r#"ev.res == "notServing" and st.shards.get(2).e == 1 and st.volumes.get(2) == {live: Set(3), enrolled: Set(3), ver: 2}"#,
        None),
    // An attach record whose volume write committed refuses at its last shard read after a flip and
    // a fresh acquisition, which name a new volume.
    ("recordRefusedAfterFlip", chain(&[&reserve(0, 2, 1), &op(0, "record", 2, 1, 2), &acts(&["flip(2, 3)", "fresh(2)",
        "request(0)"])]),
        r#"ev.res == "notServing" and st.volumes.get(2).ver == 3 and st.recorded.contains((2, 1)) and st.shards.get(2).g == 2 and st.shards.get(2).e == 1"#,
        None),
    // An enrollment that read the volume record before a flip refuses Tenure at its shard read with
    // no write.
    ("enrollRefusedAtFlip", chain(&[&reserve(0, 2, 1), &op(0, "record", 2, 1, 3), &acts(&["attachEnds(2, 1, true)",
        r#"begin(0, "enroll", 2, 1)"#, "flip(2, 3)", "fresh(2)", "request(0)"])]),
        r#"ev.res == "tenure" and st.shards.get(2).e == 1 and st.volumes.get(2) == {live: Set(3), enrolled: Set(3), ver: 3}"#,
        None),
    // An enrollment whose volume write committed refuses Tenure at its last shard read after a flip
    // and a fresh acquisition.
    ("enrollRefusedAfterFlip", chain(&[&reserve(0, 2, 1), &op(0, "record", 2, 1, 3), &acts(&["attachEnds(2, 1, true)"]),
        &op(0, "enroll", 2, 1, 2), &acts(&["flip(2, 3)", "fresh(2)", "request(0)"])]),
        r#"ev.res == "tenure" and st.volumes.get(2).ver == 4 and st.shards.get(2).g == 2 and st.shards.get(2).e == 1"#,
        None),
    // Both reconcilers hold host 1's slot of shard 2 and record its attach over one volume version;
    // the second volume write loses its condition and leaves the record as the first wrote it.
    ("volumeConditionLost", chain(&[&reserve(0, 2, 1), &op(1, "reserve", 2, 1, 2),
        &acts(&[r#"begin(0, "record", 2, 1)"#, r#"begin(1, "record", 2, 1)"#, "request(0)", "request(1)", "request(0)",
        "request(1)"])]),
        r#"ev.act == "write" and ev.key == "volume" and ev.res == "condition" and ev.proc == 1 and st.volumes.get(2) == {live: Set(2, 3, 1), enrolled: Set(2, 3), ver: 2}"#,
        None),
    // Host 2's attach of shard 1's volume ends, and a release that commits with no reply drops its
    // entry; host 3 is reserved for shard 2, and after the owner's bump a release drops that entry
    // on host 3's learned loss. Host 3's attach did not end, so that release is not credited with
    // host 2's end.
    ("unrelatedReleaseUncredited", chain(&[&acts(&["endRead(1, 2)"]), &RESERVED, &acts(&["endWrite(1, 2)", "bump(1)"]),
        &op(1, "release", 1, 1, 2), &acts(&[r#"unknown(1, "commit")"#]), &reserve(0, 2, 3), &acts(&["bump(2)",
        "lose(3)", "learn(1, 3)"]), &release(1, 2)]),
        r#"ev.res == "released" and not(witnessReleasedAfterEnd) and en.ended == Set((1, 2)) and not(st.census.get(1).slots.get(2).on)"#,
        None),
    // Host 2's attach of shard 1's volume ends, the shard flips to a new volume, and a release
    // drops host 2's entry, which the new volume does not show live; the end stayed with the
    // displaced volume.
    ("releaseAfterFlipUncredited", chain(&[&acts(&["endRead(1, 2)"]), &RESERVED, &acts(&["endWrite(1, 2)",
        "flip(1, 3)"]), &release(0, 1)]),
        r#"ev.res == "released" and not(en.releasedEnded) and en.ended == Set() and st.shards.get(1).g == 2"#, None),
    // Host 4's reservation refuses Closed at `VOLMAX` live attaches and host 3's attach ends; after
    // a flip and a fresh acquisition host 4's attach record completes on the new volume, where no
    // reservation refused and no end landed.
    ("recordedAfterFlipNotReopened", chain(&[&op(0, "reserve", 1, 4, 2), &acts(&["endRead(1, 3)", "endWrite(1, 3)",
        "flip(1, 2)", "fresh(1)"]), &reserve(0, 1, 4), &op(0, "record", 1, 4, 3)]),
        r#"ev.res == "recorded" and not(witnessReopenedAfterEnd) and en.closed == Set() and en.reopenable == Set() and st.shards.get(1).g == 2"#,
        Some(S4.clone())),
    // Deposed owner 2 keeps its attachment after its end, and its ended entry blocks a new attach
    // of host 2: a reservation of host 2 refuses Closed.
    ("reservationClosedForDeposedOwner", chain(&[&DEPOSED, &op(0, "reserve", 1, 2, 2)]),
        r#"ev.res == "closed" and st.attached.contains((1, 2)) and not(st.volumes.get(1).live.contains(2)) and st.census.get(1).slots.get(1).host == 3"#,
        None),
    // A release of shard 2, which the census does not list, leaves the census as it is.
    ("unlistedKeepsCensus", chain(&[&RESERVED, &op(1, "release", 2, 1, 2)]),
        r#"ev.res == "unlisted" and st.census.get(1).ver == 1 and st.census.get(1).slots.get(1) == {on: true, g: 1, owner: 1, e: 1, host: 2} and not(st.census.get(1).slots.get(2).on)"#,
        None),
]);
