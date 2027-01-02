//! The watermark family's cases over `watermark.qnt`. A directed run checks `safety` over its recipe
//! and its outcome in the recipe's last state, and its `-reached` twin shows that the recipe ends
//! there. A mutant replaces model text and must violate the invariant its row names.

use super::dispatch::Module;
use super::{Case, Expected, Family, Refusal, Traces, forms};
use crate::fixtures::case::turned;
use crate::json::Integer;

#[cfg(test)]
#[path = "watermark_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "watermark";
const BOUND: &str = "9";

const INVARIANTS: [&str; 10] = [
    "NoAdoptionBelowMark",
    "RefusalWithdraws",
    "WithdrawnIsSilent",
    "MarkIsDurable",
    "NoAdoptionBelowFloor",
    "ClearIsAdmitted",
    "ClearFollowsPresence",
    "DropKeepsValue",
    "NameFollowsUnnamed",
    "DropClearsActivated",
];

#[rustfmt::skip]
const WITNESSES: [&str; 42] = [
    "witnessRead", "witnessStaleAdmitted", "witnessStaleRegression", "witnessUnavailable", "witnessBumped",
    "witnessRefused", "witnessLostAcknowledged", "witnessLostRegression", "witnessLostThenRead",
    "witnessDoubleWinRegression", "witnessDoubleWinCommitted", "witnessUnknownCommitted",
    "witnessUnknownUncommitted", "witnessOther", "witnessOtherKeeps", "witnessOtherFlips",
    "witnessReusedVersion", "witnessLowerVersion", "witnessLowerValue", "witnessLog",
    "witnessWithdrawn", "witnessRestartKeepsMark", "witnessRestartAboveStore", "witnessLogBreak",
    "witnessLogMend", "witnessDropped", "witnessDropRefused", "witnessDropUnknownCommitted",
    "witnessClearAdmitted", "witnessEarlyClearRefused", "witnessUnsteppedClearRefused", "witnessOtherPublishes",
    "witnessOtherDrops", "witnessOtherClearsEarly", "witnessOtherRenames", "witnessMarkedClearRefused",
    "witnessUnnamedBeneathFloor", "witnessOtherBumpsUnnamed", "witnessRenamedBehindUnnamed",
    "witnessRestartKeepsNamed", "witnessRestartUnobserved", "witnessFirstObservationAtTheMark",
];

const SIX_VERSIONS: forms::Mutation = ("pure val VERSIONS = 5", "pure val VERSIONS = 6");
const SEVEN_VERSIONS: forms::Mutation = ("pure val VERSIONS = 5", "pure val VERSIONS = 7");
const RENAMES_FIRST: &str = r#"otherNames("otherRenames", cks[1])"#;
const RENAMES_SECOND: &str = r#"otherNames("otherRenames", cks[2])"#;
const RENAMES_THIRD: &str = r#"otherNames("otherRenames", cks[3])"#;

#[rustfmt::skip]
const OLDER_BEHIND_CLEAR: &[&str] = &[
    "other", "otherPublishes", "otherPublishes", "readPass", "bumpPass", "dropPass", "restartUnobserved",
    RENAMES_SECOND, "readPass",
];
const OLDER_BEHIND_CLEAR_OUTCOME: &str = concat!(
    r#"ev.res == "Checkpoint" and withdrawn and seen == {ver: 7, e: 2, ck: {at: 1, n: 1}} "#,
    "and cks[5] == UNNAMED and floor == {ck: {at: 1, n: 2}, e: 2}"
);

const EARLY_CLEAR: &[&str] = &["otherPublishes", "readPass", "otherClearsEarly", "readPass"];
const EARLY_CLEAR_OUTCOME: &str = concat!(
    r#"ev.res == "Checkpoint" and withdrawn and floor == NOFLOOR and pres == {ck: {at: 0, n: 1}, e: 0} and "#,
    "obs and mark == {ver: 2, e: 0} and seen == {ver: 3, e: 0, ck: UNNAMED}"
);

const DROPPED_NAME_REFUSED: &str = concat!(
    r#"ev.res == "Checkpoint" and withdrawn and seen.ck == {at: 1, n: 2} and floor == {ck: {at: 1, n: 2}, e: 2} "#,
    "and pres == {ck: UNNAMED, e: 2} and obs and mark == {ver: 6, e: 2}"
);
const DROPPED_NAME_ADMITTED: &str = concat!(
    r#"ev.res == "Ok" and seen.ck == {at: 1, n: 2} and floor == {ck: {at: 1, n: 2}, e: 2} and "#,
    "mark == {ver: 7, e: 2} and not(had)"
);
const ANY_CLEAR: &[&str] = &["otherPublishes", "readPass", "otherDrops", "readPass"];

#[rustfmt::skip]
const ONE_VERSION_CLEAR: &[&str] =
    &["other", "readPass", "otherPublishes", "bumpDoubleWin", "restart", "readStale", "readPass"];

#[rustfmt::skip]
const MARKED_CLEAR: &[&str] =
    &["other", "otherPublishes", "readPass", "bumpLost", "otherBumpsUnnamed", "readPass"];

#[rustfmt::skip]
const RENAMED_BEHIND_FLIP: &[&str] =
    &["otherPublishes", "otherFlips", "readPass", RENAMES_FIRST, "readPass"];
const RENAMED_BEHIND_FLIP_OUTCOME: &str = concat!(
    r#"ev.res == "Checkpoint" and withdrawn and floor == NOFLOOR and pres == {ck: UNNAMED, e: 10} and obs "#,
    "and mark == {ver: 3, e: 10} and seen == {ver: 4, e: 10, ck: {at: 0, n: 1}}"
);
const UNNAMED_FLOOR: forms::Mutation = (
    "o and p.ck.n == 0 and got.ck.n > 0 and got.ver > m.ver and got.e >= m.e and got.ck.at < m.e",
    "false",
);

#[rustfmt::skip]
const BENEATH_FLOOR: &[&str] =
    &["other", "otherPublishes", "readPass", "bumpLost", "otherClearsEarly", "readPass"];
const BENEATH_FLOOR_OUTCOME: &str = concat!(
    r#"ev.res == "Checkpoint" and withdrawn and seen == {ver: 4, e: 1, ck: UNNAMED} "#,
    "and floor == {ck: {at: 1, n: 1}, e: 2} and mark == {ver: 4, e: 2}"
);

#[rustfmt::skip]
const OLDER_BEHIND_FLIP: &[&str] = &[
    "otherPublishes", "otherPublishes", "otherFlips", RENAMES_SECOND, "readPass", "bumpPass", RENAMES_FIRST,
    "readPass",
];
const OLDER_BEHIND_FLIP_OUTCOME: &str = concat!(
    r#"ev.res == "Checkpoint" and withdrawn and seen == {ver: 7, e: 11, ck: {at: 0, n: 1}} "#,
    "and floor == {ck: {at: 0, n: 2}, e: 11} and mark == {ver: 6, e: 11}"
);
const FLOOR_KEYS_ON_CAPTURE: forms::Mutation = (
    "sameGeneration(got.e, f.e)",
    "sameGeneration(got.e, f.ck.at)",
);

#[rustfmt::skip]
const FOREIGN_CLEAR: &[&str] = &[
    "other", "otherPublishes", "otherFlips", RENAMES_SECOND, "readPass", "bumpPass", "restartUnobserved",
    "otherClearsEarly", "readPass",
];
const FOREIGN_CLEAR_OUTCOME: &str = concat!(
    r#"ev.res == "Checkpoint" and withdrawn and seen == {ver: 7, e: 11, ck: UNNAMED} "#,
    "and floor == {ck: {at: 1, n: 1}, e: 11} and pres == UNSEEN and mark == {ver: 6, e: 11}"
);
const EARLY: &str = "val early = got.ck.n == 0 and not(clears(f.ck, got.e))";
const CLEARS_ACROSS_GENERATIONS: forms::Mutation = (
    EARLY,
    "val early = got.ck.n == 0 and not(activated(f.ck.at) and got.e > f.ck.at)",
);

#[rustfmt::skip]
const PRESENCE_BEHIND_FLIP: &[&str] = &[
    "other", "otherPublishes", "otherFlips", RENAMES_SECOND, "readPass", "otherClearsEarly", "readPass",
];
const PRESENCE_BEHIND_FLIP_OUTCOME: &str = concat!(
    r#"ev.res == "Checkpoint" and withdrawn and seen == {ver: 6, e: 10, ck: UNNAMED} "#,
    "and floor == NOFLOOR and pres == {ck: {at: 1, n: 1}, e: 10} and mark == {ver: 5, e: 10}"
);
const PRESENCE_KEYS_ON_CAPTURE: forms::Mutation = (
    "sameGeneration(got.e, p.e) and not(cleared)",
    "sameGeneration(got.e, p.ck.at) and not(cleared)",
);

#[rustfmt::skip]
const DROP_REFUSED: &[&str] = &["other", "otherPublishes", "readPass", "bumpPass", "otherKeeps", "dropPass"];
/// `concat!` takes literals, so the refused drop's outcome is a macro that
/// [`DROP_REFUSED_OUTCOME`] and [`DROP_KEEPS_FLOOR_OUTCOME`] both expand.
macro_rules! drop_refused_outcome {
    () => {
        concat!(
            r#"ev == {act: "dropPass", res: "Refused"} and not(withdrawn) and hist.length() == 5 "#,
            "and held == {ver: 4, e: 2, ck: {at: 1, n: 1}} and hist[4] == 2 and cks[4] == {at: 1, n: 1} ",
            "and mark == {ver: 4, e: 2}"
        )
    };
}
const DROP_REFUSED_OUTCOME: &str = drop_refused_outcome!();
const DROP_KEEPS_FLOOR_OUTCOME: &str = concat!(
    drop_refused_outcome!(),
    " and floor == {ck: {at: 1, n: 1}, e: 2} and logFloor == floor and pres == {ck: {at: 1, n: 1}, e: 2} and obs"
);
const REFUSAL_LOSES_FLOOR: forms::Mutation = (
    r#"ev' = {act: "dropPass", res: "Refused"}, unchangedStore, unchangedHost, unjudged"#,
    concat!(
        r#"ev' = {act: "dropPass", res: "Refused"}, unchangedStore, unchangedHost, floor' = NOFLOOR, "#,
        "logFloor' = NOFLOOR, seen' = UNHELD, pres' = pres, was' = UNSEEN, under' = NONE, obs' = obs, ",
        "had' = false, grew' = false, logPres' = logPres, logObs' = logObs"
    ),
);

#[rustfmt::skip]
const UNACTIVATED_CLEAR: &[&str] =
    &["otherPublishes", "readPass", "bumpPass", "restartUnobserved", "otherClearsEarly", "readPass"];
const UNACTIVATED_CLEAR_OUTCOME: &str = concat!(
    r#"ev.res == "Checkpoint" and withdrawn and seen == {ver: 4, e: 1, ck: UNNAMED} "#,
    "and floor == {ck: {at: 0, n: 1}, e: 1} and pres == UNSEEN and mark == {ver: 3, e: 1}"
);
const FLOOR_IGNORES_ACTIVATION: forms::Mutation = (
    EARLY,
    "val early = got.ck.n == 0 and not(sameGeneration(got.e, f.ck.at) and got.e > f.ck.at)",
);

#[rustfmt::skip]
const FLIPS_ZERO_CLEAR: &[&str] =
    &["otherFlips", "otherPublishes", "readPass", "bumpPass", "restartUnobserved", "otherClearsEarly", "readPass"];
const FLIPS_ZERO_CLEAR_OUTCOME: &str = concat!(
    r#"ev.res == "Checkpoint" and withdrawn and seen == {ver: 5, e: 11, ck: UNNAMED} "#,
    "and floor == {ck: {at: 10, n: 1}, e: 11} and pres == UNSEEN and mark == {ver: 4, e: 11}"
);
const FLOOR_IGNORES_FLIPS_ZERO: forms::Mutation = (
    EARLY,
    "val early = got.ck.n == 0 and not(f.ck.at != 0 and sameGeneration(got.e, f.ck.at) and got.e > f.ck.at)",
);

#[rustfmt::skip]
const DROP_TIMEOUT: &[&str] =
    &["other", "otherPublishes", "readPass", "bumpPass", "otherKeeps", "dropTimeoutCommit"];
const DROP_TIMEOUT_OUTCOME: &str = concat!(
    r#"ev == {act: "dropTimeoutCommit", res: "Unknown"} and not(withdrawn) and not(grew) "#,
    "and hist.length() == 5 and held == {ver: 4, e: 2, ck: {at: 1, n: 1}} and hist[4] == 2 ",
    "and cks[4] == {at: 1, n: 1} and mark == {ver: 4, e: 2} and floor == {ck: {at: 1, n: 1}, e: 2} ",
    "and logFloor == floor and pres == {ck: {at: 1, n: 1}, e: 2} and obs"
);

/// A process with a mark and no observation reads a named record at that mark, and the record of its first
/// observation fails at the sync. The next one starts from the slot that the write left.
#[rustfmt::skip]
const UNSYNCED_OBSERVATION: &[&str] = &[
    "otherPublishes", "readPass", "restartUnobserved", "syncBreak", "readPass", "logMend", "restart",
    "otherClearsEarly", "readPass",
];

/// A `Run` lists the run name, recipe, outcome, and mutations of its model copy.
type Run = (
    &'static str,
    &'static [&'static str],
    &'static str,
    &'static [forms::Mutation],
);

#[rustfmt::skip]
const RUNS: [Run; 35] = [
    ("watermark-run-restart-keeps-the-mark", &["readPass", "bumpPass", "restart", "readStale", "readPass"],
        r#"ev.res == "Withdrawn" and withdrawn and mark == {ver: 2, e: 1}"#, &[]),
    ("watermark-run-lost-write", &["readPass", "bumpLost", "readPass", "restart", "readPass"],
        r#"ev.res == "Regression" and withdrawn and hist.length() == 1 and logMark.ver == 2"#, &[]),
    ("watermark-run-double-win", &["readPass", "other", "bumpDoubleWin", "bumpPass"],
        r#"ev.res == "Withdrawn" and hist.length() == 3 and late == 0"#, &[]),
    ("watermark-run-reused-version", &["readPass", "bumpLost", "otherFlips", "readPass"],
        r#"ev.res == "Regression" and hist.length() == 2 and mark == {ver: 2, e: 1}"#, &[]),
    ("watermark-run-lower-version", &["otherKeeps", "readPass", "readStale", "readPass"],
        r#"ev.res == "Withdrawn" and mark == {ver: 2, e: 0} and late == 0"#, &[]),
    ("watermark-run-log-failure",
        &["readPass", "logBreak", "bumpPass", "readPass", "logMend", "restart", "readPass"],
        r#"ev.res == "Ok" and mark == {ver: 2, e: 1} and logMark == mark"#, &[]),
    ("watermark-run-timeout-after-other", &["readPass", "other", "bumpTimeoutCommit"],
        concat!(r#"ev.res == "Unknown" and hist.length() == 2 and held.ver == 1 and late == 0 and "#,
                "not(witnessUnknownCommitted)"), &[]),
    ("watermark-run-drop-admitted-after-restart",
        &["other", "otherPublishes", "readPass", "bumpPass", "dropPass", "restart", "readPass"],
        concat!(r#"ev.res == "Ok" and floor == {ck: {at: 1, n: 1}, e: 2} and under == {ver: 5, e: 2} and "#,
                "mark == {ver: 5, e: 2} and cks[4].n == 0 and hist[4] == 2 and seen.ck.n == 0"), &[]),
    ("watermark-run-drop-unknown-then-read",
        &["other", "otherPublishes", "readPass", "bumpPass", "dropTimeoutCommit", "restart", "readPass"],
        concat!(r#"ev.res == "Ok" and floor == {ck: {at: 1, n: 1}, e: 2} and under == {ver: 4, e: 2} and "#,
                "mark == {ver: 5, e: 2} and cks[4].n == 0"), &[]),
    ("watermark-run-early-clear-refused", EARLY_CLEAR,
        concat!(r#"ev.res == "Checkpoint" and withdrawn and floor == NOFLOOR and pres == {ck: {at: 0, n: 1}, e: 0} and "#,
                "mark == {ver: 2, e: 0}"), &[]),
    ("watermark-run-restarted-reader-refuses-the-early-clear",
        &["otherPublishes", "readPass", "restart", "otherClearsEarly", "readPass"], EARLY_CLEAR_OUTCOME, &[]),
    ("watermark-run-reader-restarted-unobserved-admits-the-early-clear",
        &["otherPublishes", "readPass", "restartUnobserved", "otherClearsEarly", "readPass"],
        r#"ev.res == "Ok" and floor == NOFLOOR and mark == {ver: 3, e: 0} and not(had)"#, &[]),
    ("watermark-run-first-observation-at-the-mark-is-logged",
        &["otherPublishes", "readPass", "restartUnobserved", "readPass", "restart", "otherClearsEarly", "readPass"],
        EARLY_CLEAR_OUTCOME, &[]),
    ("watermark-run-first-observation-behind-a-failed-sync-refuses-the-early-clear", UNSYNCED_OBSERVATION,
        EARLY_CLEAR_OUTCOME, &[]),
    ("watermark-run-first-observation-lost-with-its-slot-admits-the-early-clear",
        &["otherPublishes", "readPass", "restartUnobserved", "logBreak", "readPass", "logMend", "restart",
          "otherClearsEarly", "readPass"],
        r#"ev.res == "Ok" and floor == NOFLOOR and mark == {ver: 3, e: 0} and not(had)"#, &[]),
    ("watermark-run-restarted-reader-admits-the-stepped-clear",
        &["other", "otherPublishes", "readPass", "restart", "other", "otherDrops", "readPass"],
        concat!(r#"ev.res == "Ok" and seen == {ver: 5, e: 2, ck: UNNAMED} and was == {ck: {at: 1, n: 1}, e: 1} and "#,
                "under == {ver: 3, e: 1} and mark == {ver: 5, e: 2} and had"), &[]),
    ("watermark-run-older-behind-the-clear", OLDER_BEHIND_CLEAR, OLDER_BEHIND_CLEAR_OUTCOME, &[SEVEN_VERSIONS]),
    ("watermark-run-dropped-named-again",
        &["other", "otherPublishes", "otherPublishes", "readPass", "bumpPass", "dropPass", RENAMES_THIRD, "readPass"],
        concat!(r#"ev.res == "Checkpoint" and withdrawn and seen.ck == {at: 1, n: 2} and floor == {ck: {at: 1, n: 2}, e: 2} "#,
                "and pres == {ck: UNNAMED, e: 2} and obs and mark == {ver: 6, e: 2}"), &[SEVEN_VERSIONS]),
    ("watermark-run-restarted-reader-refuses-the-dropped-name",
        &["other", "otherPublishes", "otherPublishes", "readPass", "bumpPass", "dropPass", "restart", RENAMES_THIRD,
          "readPass"],
        DROPPED_NAME_REFUSED, &[SEVEN_VERSIONS]),
    ("watermark-run-reader-restarted-unobserved-admits-the-dropped-name",
        &["other", "otherPublishes", "otherPublishes", "readPass", "bumpPass", "dropPass", "restartUnobserved",
          RENAMES_THIRD, "readPass"],
        DROPPED_NAME_ADMITTED, &[SEVEN_VERSIONS]),
    ("watermark-run-renamed-behind-an-observed-flip-refused", RENAMED_BEHIND_FLIP,
        RENAMED_BEHIND_FLIP_OUTCOME, &[]),
    ("watermark-run-published-behind-an-observed-flip-admitted",
        &["otherPublishes", "otherFlips", "readPass", "otherPublishes", "readPass"],
        concat!(r#"ev.res == "Ok" and seen == {ver: 4, e: 10, ck: {at: 10, n: 2}} and floor == NOFLOOR and "#,
                "was == {ck: UNNAMED, e: 10} and had"), &[]),
    ("watermark-run-named-behind-an-observed-record-at-zero-admitted", &["readPass", "otherPublishes", "readPass"],
        concat!(r#"ev.res == "Ok" and seen == {ver: 2, e: 0, ck: {at: 0, n: 1}} and "#,
                "was == {ck: UNNAMED, e: 0} and had"), &[]),
    ("watermark-run-one-version-clear-refused", ONE_VERSION_CLEAR,
        concat!(r#"ev.res == "Checkpoint" and withdrawn and floor == NOFLOOR and pres == {ck: {at: 1, n: 1}, e: 1} and "#,
                "mark == {ver: 3, e: 1} and seen == {ver: 4, e: 2, ck: UNNAMED}"), &[]),
    ("watermark-run-two-version-clear-admitted",
        &["other", "otherPublishes", "readPass", "other", "otherDrops", "readPass"],
        concat!(r#"ev.res == "Ok" and seen == {ver: 5, e: 2, ck: UNNAMED} and was == {ck: {at: 1, n: 1}, e: 1} and "#,
                "under == {ver: 3, e: 1} and mark == {ver: 5, e: 2}"), &[]),
    ("watermark-run-marked-version-clear-refused", MARKED_CLEAR,
        concat!(r#"ev.res == "Checkpoint" and withdrawn and seen == {ver: 4, e: 2, ck: UNNAMED} and "#,
                "mark == {ver: 4, e: 2} and pres == {ck: {at: 1, n: 1}, e: 2}"), &[]),
    ("watermark-run-unnamed-beneath-the-floor-refused", BENEATH_FLOOR,
        BENEATH_FLOOR_OUTCOME, &[]),
    ("watermark-run-older-behind-a-flip-refused", OLDER_BEHIND_FLIP, OLDER_BEHIND_FLIP_OUTCOME, &[SEVEN_VERSIONS]),
    ("watermark-run-clear-of-an-earlier-generations-capture-refused", FOREIGN_CLEAR, FOREIGN_CLEAR_OUTCOME, &[SEVEN_VERSIONS]),
    ("watermark-run-clear-of-an-observed-earlier-generations-capture-refused", PRESENCE_BEHIND_FLIP,
        PRESENCE_BEHIND_FLIP_OUTCOME, &[SIX_VERSIONS]),
    ("watermark-run-drop-refused-behind-another-writers-fifth-version", DROP_REFUSED, DROP_REFUSED_OUTCOME, &[SIX_VERSIONS]),
    ("watermark-run-clear-of-an-unactivated-capture-refused", UNACTIVATED_CLEAR, UNACTIVATED_CLEAR_OUTCOME, &[]),
    ("watermark-run-refused-drop-keeps-the-adopted-floor", DROP_REFUSED, DROP_KEEPS_FLOOR_OUTCOME, &[SIX_VERSIONS]),
    ("watermark-run-clear-of-a-capture-at-the-flips-zero-refused", FLIPS_ZERO_CLEAR, FLIPS_ZERO_CLEAR_OUTCOME, &[]),
    ("watermark-run-drop-timeout-behind-another-writers-fifth-version", DROP_TIMEOUT, DROP_TIMEOUT_OUTCOME,
        &[SIX_VERSIONS]),
];

const CLEARS: &str = "pure def clears(c: Ck, e: int): bool = activated(c.at) and sameGeneration(e, c.at) and e > c.at";
const CLEARS_IGNORES_ACTIVATION: forms::Mutation = (
    CLEARS,
    "pure def clears(c: Ck, e: int): bool = sameGeneration(e, c.at) and e > c.at",
);
const CLEARS_NOTHING: forms::Mutation = (CLEARS, "pure def clears(c: Ck, e: int): bool = false");
const CLEARED: &str = "val cleared = stepped(got, m) and clears(p.ck, got.e)";
const PRESENCE_IGNORES_ACTIVATION: forms::Mutation = (
    CLEARED,
    "val cleared = stepped(got, m) and sameGeneration(got.e, p.ck.at) and got.e > p.ck.at",
);

/// Each mutant holds its name, the invariant that rejects it and its one mutation.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, forms::Mutation); 14] = [
    ("observe-accepts-any-result", "NoAdoptionBelowMark", ("val regresses = below(r, mark)", "val regresses = false")),
    ("observe-ignores-version", "NoAdoptionBelowMark", ("r.ver < m.ver or r.e < m.e or reused", "r.e < m.e or reused")),
    ("observe-ignores-value", "NoAdoptionBelowMark", ("r.ver < m.ver or r.e < m.e or reused", "r.ver < m.ver or reused")),
    ("observe-ignores-reuse", "NoAdoptionBelowMark", ("val reused = r.ver == m.ver and r.e != m.e", "val reused = false")),
    ("refusal-keeps-serving", "RefusalWithdraws", ("val withdraws = refused", "val withdraws = false")),
    ("withdrawn-issues-request", "WithdrawnIsSilent",
        (r#"if (withdrawn) refuseWithdrawn("readPass") else all { take("readPass", current, false), unchangedStore }"#,
         r#"all { take("readPass", current, false), unchangedStore }"#)),
    ("raise-without-record", "MarkIsDurable", ("logMark' = if (raised and logged) r else logMark,", "logMark' = logMark,")),
    ("restart-from-empty-mark", "MarkIsDurable",
        ("mark' = logMark, withdrawn' = false, held' = UNHELD,", "mark' = NONE, withdrawn' = false, held' = UNHELD,")),
    ("raise-floor-without-record", "MarkIsDurable",
        ("logFloor' = if (raised and logged) adopts else logFloor,", "logFloor' = logFloor,")),
    ("restart-drops-the-presence", "MarkIsDurable",
        ("pres' = p, obs' = o, logPres' = p, logObs' = o,", "pres' = UNSEEN, obs' = false, logPres' = p, logObs' = o,")),
    ("presence-changes-without-record", "MarkIsDurable",
        ("logPres' = if (raised and logged) noted else logPres,", "logPres' = logPres,")),
    ("drop-bumps-value", "DropKeepsValue", ("val kept = held.e", "val kept = held.e + 1")),
    ("clears-ignores-activation", "DropClearsActivated", CLEARS_IGNORES_ACTIVATION),
    ("other-drop-keeps-the-name", "DropClearsActivated",
        (r#"otherNames("otherDrops", UNNAMED)"#, r#"otherNames("otherDrops", cks[hist.length() - 1])"#)),
];

const FLOOR_BINDS_EVERY_GENERATION: forms::Mutation = (
    "f.ck.n > 0 and sameGeneration(got.e, f.e) and (",
    "f.ck.n > 0 and (",
);

#[rustfmt::skip]
const FLOOR_MUTANTS: [(&str, &str, &[&str], &[forms::Mutation]); 19] = [
    ("floor-admits-any-clear", "ClearFollowsPresence", ANY_CLEAR,
        &[(CLEARS, "pure def clears(c: Ck, e: int): bool = true")]),
    ("clear-erases-floor", "NoAdoptionBelowFloor", OLDER_BEHIND_CLEAR,
        &[SEVEN_VERSIONS, ("if (got.ck.n > 0) {ck: got.ck, e: got.e} else f", "{ck: got.ck, e: got.e}")]),
    ("floor-refuses-the-clear", "ClearIsAdmitted",
        &["other", "otherPublishes", "other", "readPass", "otherClearsEarly", "readPass"], &[CLEARS_NOTHING]),
    ("presence-ignores-the-step", "ClearFollowsPresence", ONE_VERSION_CLEAR,
        &[(CLEARED, "val cleared = clears(p.ck, got.e)")]),
    ("presence-ignores-the-marked-version", "ClearFollowsPresence", MARKED_CLEAR,
        &[("p.ck.n > 0 and got.ck.n == 0 and (conflicts or unclear)", "p.ck.n > 0 and got.ck.n == 0 and unclear")]),
    ("stepped-admits-an-equal-rise", "ClearFollowsPresence", ONE_VERSION_CLEAR,
        &[("got.ver - m.ver > got.e - m.e", "got.ver - m.ver >= got.e - m.e")]),
    ("presence-ignores-the-observed-unnamed", "NameFollowsUnnamed", RENAMED_BEHIND_FLIP, &[UNNAMED_FLOOR]),
    ("floor-keys-on-the-capture", "NoAdoptionBelowFloor", OLDER_BEHIND_FLIP,
        &[SEVEN_VERSIONS, FLOOR_KEYS_ON_CAPTURE]),
    ("presence-keys-on-the-capture", "ClearFollowsPresence", PRESENCE_BEHIND_FLIP,
        &[SIX_VERSIONS, PRESENCE_KEYS_ON_CAPTURE]),
    ("clears-ignores-the-generation", "DropClearsActivated",
        &["other", "otherPublishes", "otherFlips", RENAMES_SECOND, "otherDrops"],
        &[SIX_VERSIONS, (CLEARS, "pure def clears(c: Ck, e: int): bool = activated(c.at) and e > c.at")]),
    ("presence-ignores-activation", "ClearFollowsPresence",
        &["otherPublishes", "readPass", "other", "otherClearsEarly", "readPass"], &[PRESENCE_IGNORES_ACTIVATION]),
    ("presence-ignores-activation-behind-a-flip", "ClearFollowsPresence",
        &["otherFlips", "otherPublishes", "readPass", "other", "otherClearsEarly", "readPass"],
        &[PRESENCE_IGNORES_ACTIVATION]),
    ("presence-ignores-the-capturing-value", "ClearFollowsPresence",
        &["other", "otherPublishes", "readPass", "otherKeeps", "otherClearsEarly", "readPass"],
        &[(CLEARED, "val cleared = stepped(got, m) and activated(p.ck.at) and sameGeneration(got.e, p.ck.at)")]),
    ("floor-refuses-the-clear-behind-a-restart", "ClearIsAdmitted",
        &["other", "otherPublishes", "readPass", "bumpPass", "restartUnobserved", "otherClearsEarly", "readPass"],
        &[CLEARS_NOTHING]),
    ("floor-binds-every-generation", "ClearIsAdmitted",
        &["other", "otherPublishes", "readPass", "bumpPass", "otherFlips", "readPass"],
        &[FLOOR_BINDS_EVERY_GENERATION]),
    ("drop-clears-an-unactivated-capture", "DropClearsActivated",
        &["otherPublishes", "readPass", "bumpPass", "dropPass"], &[CLEARS_IGNORES_ACTIVATION]),
    ("drop-clears-a-capture-at-the-flips-zero", "DropClearsActivated",
        &["otherFlips", "otherPublishes", "readPass", "bumpPass", "dropPass"], &[CLEARS_IGNORES_ACTIVATION]),
    ("drop-clears-at-the-capturing-value", "DropClearsActivated",
        &["other", "otherPublishes", "readPass", "dropPass"],
        &[(CLEARS, "pure def clears(c: Ck, e: int): bool = activated(c.at) and sameGeneration(e, c.at)")]),
    ("floor-binds-every-generation-behind-a-restart", "ClearIsAdmitted",
        &["other", "otherPublishes", "readPass", "bumpPass", "restartUnobserved", "otherFlips", "readPass"],
        &[FLOOR_BINDS_EVERY_GENERATION]),
];

const FLOOR_IGNORES_UNNAMED: forms::Mutation = (EARLY, "val early = false");

/// A `Safety` row's invariant `runSafety` requires `safety` on every turn and the run's outcome when
/// `turn == recipe.len()`. An `Outcome` row's invariant `runOutcome` requires that outcome alone.
enum Holds {
    Safety,
    Outcome,
}

/// An `OutcomeMutant` contains the mutant name, invariant selector (`Holds`), recipe, outcome, and
/// mutations.
type OutcomeMutant = (
    &'static str,
    Holds,
    &'static [&'static str],
    &'static str,
    &'static [forms::Mutation],
);

#[rustfmt::skip]
const OUTCOME_MUTANTS: [OutcomeMutant; 8] = [
    ("floor-ignores-unnamed", Holds::Safety, BENEATH_FLOOR, BENEATH_FLOOR_OUTCOME, &[FLOOR_IGNORES_UNNAMED]),
    ("unnamed-floor-alone-refuses-the-renaming", Holds::Outcome, RENAMED_BEHIND_FLIP, RENAMED_BEHIND_FLIP_OUTCOME,
        &[UNNAMED_FLOOR]),
    ("floor-clears-across-generations", Holds::Safety, FOREIGN_CLEAR, FOREIGN_CLEAR_OUTCOME,
        &[SEVEN_VERSIONS, CLEARS_ACROSS_GENERATIONS]),
    ("floor-ignores-activation", Holds::Safety, UNACTIVATED_CLEAR, UNACTIVATED_CLEAR_OUTCOME,
        &[FLOOR_IGNORES_ACTIVATION]),
    ("refused-drop-loses-the-floor", Holds::Safety, DROP_REFUSED, DROP_KEEPS_FLOOR_OUTCOME,
        &[SIX_VERSIONS, REFUSAL_LOSES_FLOOR]),
    ("floor-ignores-the-flips-zero", Holds::Safety, FLIPS_ZERO_CLEAR, FLIPS_ZERO_CLEAR_OUTCOME,
        &[FLOOR_IGNORES_FLIPS_ZERO]),
    ("drop-timeout-commits-at-any-version", Holds::Safety, DROP_TIMEOUT, DROP_TIMEOUT_OUTCOME,
        &[SIX_VERSIONS, DROP_TIMEOUT_COMMITS]),
    ("failed-sync-always-leaves-the-old-slot", Holds::Outcome, UNSYNCED_OBSERVATION, EARLY_CLEAR_OUTCOME,
        &[("val logged = synced or unsynced", "val logged = synced")]),
];

/// The mutation of `watermark-uncommitted-timeout-is-unwitnessed`: a timeout that never commits.
const UNCOMMITTED: forms::Mutation = (
    r#"bump("bumpTimeoutCommit", hist.length() == held.ver, false)"#,
    r#"bump("bumpTimeoutCommit", false, false)"#,
);

const UNCOMMITTED_DROP: forms::Mutation = (
    r#"drop("dropTimeoutCommit", hist.length() == held.ver, false)"#,
    r#"drop("dropTimeoutCommit", false, false)"#,
);
const DROP_TIMEOUT_COMMITS: forms::Mutation = (
    UNCOMMITTED_DROP.0,
    r#"drop("dropTimeoutCommit", true, false)"#,
);

fn checking(name: String, invariant: &str) -> Result<Case, Refusal> {
    let mut f = forms::safety(FAMILY_NAME)?.fields().clone();
    f.name = name;
    f.invariant = Some(invariant.into());
    Case::try_from(f)
}

fn mutant(name: String, invariant: &str, (old, new): forms::Mutation) -> Result<Case, Refusal> {
    let mut f = checking(name, invariant)?.fields().clone();
    f.expected = Expected::Violation;
    f.mutations = vec![(old.into(), new.into())];
    Case::try_from(f)
}

fn mutation(name: &str) -> Result<forms::Mutation, Refusal> {
    let row = MUTANTS.iter().find(|(row, ..)| *row == name);
    row.map(|&(_, _, mutation)| mutation)
        .ok_or_else(|| Refusal(format!("{FAMILY_NAME}: no mutant is named {name}")))
}

fn changes(mutations: &[forms::Mutation]) -> Vec<(String, String)> {
    mutations
        .iter()
        .map(|&(old, new)| (old.into(), new.into()))
        .collect()
}

fn recipe_mutant(
    name: &str,
    invariant: &str,
    recipe: &[&str],
    mutations: &[forms::Mutation],
    extra: String,
) -> Result<Case, Refusal> {
    let Some(&first) = mutations.first() else {
        return Err(Refusal(format!("{name}: the mutant holds no mutation")));
    };
    let trace = Some(Integer::from(recipe.len() + 1));
    let mutant = forms::mutant(FAMILY_NAME, name.into(), invariant, &[recipe], first, trace)?;
    let mut f = mutant.fields().clone();
    f.mutations = changes(mutations);
    f.extra = extra;
    Case::try_from(f)
}

/// The mutant of the restart run fails `runSafety` in the state that its recipe's first `restart`
/// makes, so its trace holds the initial state and one state for each action through that one.
fn restarted(runs: &[Run]) -> Result<Case, Refusal> {
    let run = "watermark-run-restart-keeps-the-mark";
    let Some(&(_, recipe, ..)) = runs.iter().find(|(row, ..)| *row == run) else {
        return Err(Refusal(format!("{FAMILY_NAME}: no run is named {run}")));
    };
    let name = format!("{run}-from-empty-mark");
    let Some(at) = recipe.iter().position(|step| *step == "restart") else {
        return Err(Refusal(format!("{name}: the recipe holds no restart")));
    };
    let mutation = mutation("restart-from-empty-mark")?;
    let trace = Some(Integer::from(at + 2));
    let mutant = forms::mutant(FAMILY_NAME, name, "runSafety", &[recipe], mutation, trace)?;
    let mut f = mutant.fields().clone();
    let len = recipe.len();
    f.extra = format!("  val runSafety = safety and (turn == {len} implies true)\n");
    Case::try_from(f)
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    for invariant in INVARIANTS {
        cases.push(checking(format!("{FAMILY_NAME}-{invariant}"), invariant)?);
    }
    for witness in WITNESSES {
        cases.push(forms::reach(FAMILY_NAME, witness)?);
    }
    for (name, recipe, outcome, mutations) in RUNS {
        for case in forms::directed(FAMILY_NAME, name, recipe, outcome)? {
            let mut f = case.fields().clone();
            f.mutations = changes(mutations);
            cases.push(Case::try_from(f)?);
        }
    }
    for (name, invariant, mutation) in MUTANTS {
        cases.push(mutant(
            format!("{FAMILY_NAME}-mutant-{name}"),
            invariant,
            mutation,
        )?);
    }
    for (name, invariant, recipe, mutations) in FLOOR_MUTANTS {
        let name = format!("{FAMILY_NAME}-mutant-{name}");
        cases.push(recipe_mutant(
            &name,
            invariant,
            recipe,
            mutations,
            String::new(),
        )?);
    }
    let name = "observe-accepts-any-result";
    let safety = format!("{FAMILY_NAME}-mutant-safety-{name}");
    cases.push(mutant(safety, "safety", mutation(name)?)?);
    for (name, holds, recipe, outcome, mutations) in OUTCOME_MUTANTS {
        let held = format!("turn == {} implies ({outcome})", recipe.len());
        let (invariant, extra) = match holds {
            Holds::Safety => (
                "runSafety",
                format!("  val runSafety = safety and ({held})\n"),
            ),
            Holds::Outcome => ("runOutcome", format!("  val runOutcome = {held}\n")),
        };
        let name = format!("{FAMILY_NAME}-mutant-{name}");
        cases.push(recipe_mutant(&name, invariant, recipe, mutations, extra)?);
    }
    let mut f = forms::reach(FAMILY_NAME, "witnessUnknownCommitted")?
        .fields()
        .clone();
    f.name = format!("{FAMILY_NAME}-uncommitted-timeout-is-unwitnessed");
    f.expected = Expected::Ok;
    f.settings.insert("BOUND".into(), "2".into());
    f.mutations = vec![(UNCOMMITTED.0.into(), UNCOMMITTED.1.into())];
    cases.push(Case::try_from(f)?);
    let mut f = forms::reach(FAMILY_NAME, "witnessDropUnknownCommitted")?
        .fields()
        .clone();
    f.name = format!("{FAMILY_NAME}-uncommitted-drop-timeout-is-unwitnessed");
    f.expected = Expected::Ok;
    f.mutations = vec![(UNCOMMITTED_DROP.0.into(), UNCOMMITTED_DROP.1.into())];
    cases.push(Case::try_from(f)?);
    cases.push(restarted(&RUNS)?);
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, turned),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
