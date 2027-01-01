//! Warm-load scripts with planted steps. From `run`, `Ok(None)` certifies a completed pass and `Ok(Some(failure))`
//! carries the first recorded failure, whatever the terminal. A run that records no failure and ends in any other
//! terminal returns `Err(terminal)`.

use std::cell::Cell;

use super::super::super::covered_successors::COVERED_HIT;
use super::super::super::tests::ended;
use super::super::*;
use super::ROOTS;
use crate::storage::warm_sim::release_capture;

thread_local! {
    static PLANTED: Cell<bool> = const { Cell::new(false) };
    static FINGERPRINTS: Cell<(Option<u64>, Option<u64>)> = const { Cell::new((None, None)) };
    static SESSIONS: Cell<[u64; 4]> = const { Cell::new([0; 4]) };
    static DRAWN: Cell<u64> = const { Cell::new(u64::MAX) };
    static PUBLISH_REACHED: Cell<bool> = const { Cell::new(false) };
    static REPLACED: Cell<bool> = const { Cell::new(false) };
    /// What `relaunch_halves_read` read behind the history's relaunch: whether the saved deadline of key 2 stood
    /// more than a second past the latest bound of the loads' physical reading, and whether the probe under no
    /// coverage kept key 2, `None` where no such probe ended `Open`. The cell is empty where that step did not run.
    /// The rows `deadline-at-bound` and `removal-landed` run it, and the case holds the two halves apart for both.
    static LIVE_HALVES: Cell<Option<(bool, Option<bool>)>> = const { Cell::new(None) };
}

fn run(
    name: &'static str,
    script: &'static [Step],
    expect: Expect,
    premise: &'static [&'static str],
    relaunches: u32,
    root: u64,
) -> Result<Option<Failure>, Terminal> {
    run_witnessed(
        name,
        (script, WL2_KEPT_WITNESSES),
        expect,
        premise,
        relaunches,
        root,
    )
}

/// [`run`] under the witnesses the script's history declares.
fn run_witnessed(
    name: &'static str,
    run: (&'static [Step], &'static [&'static str]),
    expect: Expect,
    premise: &'static [&'static str],
    relaunches: u32,
    root: u64,
) -> Result<Option<Failure>, Terminal> {
    let (terminal, first) = ended_planted(name, run, expect, premise, relaunches, root);
    let passed = matches!(
        terminal,
        Terminal::Complete {
            outcome: Ending::Pass,
            ..
        }
    );
    if first.is_none() && !passed {
        return Err(terminal);
    }
    Ok(first)
}

/// The terminal of the planted run and the first failure it records.
fn ended_planted(
    name: &'static str,
    (script, witnesses): (&'static [Step], &'static [&'static str]),
    expect: Expect,
    premise: &'static [&'static str],
    relaunches: u32,
    root: u64,
) -> (Terminal, Option<Failure>) {
    PLANTED.with(|planted| planted.set(false));
    PUBLISH_REACHED.with(|reached| reached.set(false));
    REPLACED.with(|replaced| replaced.set(false));
    LIVE_HALVES.with(|halves| halves.set(None));
    let built = history(name, script, witnesses, JUDGED, expect);
    let built = control(warm(relaunching(built, relaunches)), premise);
    ended(Box::leak(Box::new(built)), root)
}

fn ended_witnessed(
    name: &'static str,
    (script, witnesses): (&'static [Step], &'static [&'static str]),
    expect: Expect,
    root: u64,
) -> (Terminal, Option<Failure>) {
    PLANTED.with(|planted| planted.set(false));
    let built = history(name, script, witnesses, JUDGED, expect);
    let built = control(warm(relaunching(built, 1)), &[]);
    ended(Box::leak(Box::new(built)), root)
}

fn completed(outcome: Ending) -> Terminal {
    Terminal::Complete {
        outcome,
        fired: 3,
        required: 3,
    }
}

fn plant_once(world: &mut Mixed<'_, '_, '_>, change: impl FnOnce(&mut Mixed<'_, '_, '_>) -> bool) {
    if !PLANTED.with(Cell::get) && change(world) {
        PLANTED.with(|planted| planted.set(true));
    }
}

fn look_up_cancelled(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let ran = look_up(world, now);
    if let (_, Some(id)) = warm_state(world).looking
        && world.scene.clients[0].outcome(id).is_none()
    {
        plant_once(world, |world| {
            world.scene.clients[0].cancel(id);
            true
        });
    }
    ran
}

fn drop_served(world: &mut Mixed<'_, '_, '_>, key: u8) {
    plant_once(world, |world| {
        let served = &mut warm_state(world).served;
        let held = served.len();
        served.retain(|&n| n != key);
        served.len() < held
    });
}

fn judge_withheld_unserved(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    drop_served(world, 2);
    restored_judged(world, Some(1))
}

fn judge_unserved(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    drop_served(world, 2);
    restored_judged(world, None)
}

fn attempt_misnumbered(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| {
        let pass = warm_state(world).pass.as_mut();
        pass.map(|pass| pass.counter = pass.counter.wrapping_add(1 << 20))
            .is_some()
    });
    publish_attempted(world, now)
}

/// Clears the drain's mark, which stood, then attempts the pass the storage admits.
fn attempt_unmarked(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| forget_drain(world.storage()));
    attempt_pass(world, now)
}

/// Attempts a pass while an earlier one is in flight.
fn attempt_in_flight(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| warm_state(world).pass.is_some());
    attempt_pass(world, now)
}

/// Starts a pass, once, ahead of the close's drain, so the drain runs and sets its mark with that pass in flight.
fn drain_under_a_pass(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| started(world).is_ok());
    drain_closed(world, now)
}

/// Records that the run reached the step after the attempt.
fn publish_attempt_reached(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    PUBLISH_REACHED.with(|reached| reached.set(true));
    publish_attempted(world, now)
}

fn publish_unit_lost(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| {
        let warm = world.history.warm.as_mut().expect("the warm-load state");
        let Some(pass) = warm.pass.as_mut() else {
            return false;
        };
        let Some(stage) = pass.staged.as_mut() else {
            return false;
        };
        pass.submitted && world.scene.owner.take_unit_for(stage).is_some()
    });
    publish_pass(world, now)
}

fn publish_released(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| {
        let original = warm_state(world)
            .pass
            .as_ref()
            .is_some_and(|pass| !pass.replacement);
        original && release_capture(world.storage())
    });
    let ran = publish_raced(world, now);
    let pass = warm_state(world).pass.as_ref();
    if pass.is_some_and(|pass| pass.replacement) {
        REPLACED.with(|replaced| replaced.set(true));
    }
    ran
}

fn relaunch_stale(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| {
        let warm = warm_state(world);
        let read = warm.read.as_ref().expect("the shard record");
        warm.host.bump(read).is_ok()
    });
    relaunch_warm(world, now)
}

fn key_2_fingerprint(world: &Mixed<'_, '_, '_>) -> Option<u64> {
    world
        .storage()
        .fingerprint_of(&key(2))
        .map(|(_, _, fingerprint)| fingerprint)
}

fn relaunch_sampled(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let before = key_2_fingerprint(world);
    let first = warm_state(world).session;
    let drawn = crate::storage::Session::fixture_draws();
    let ran = relaunch_warm(world, now);
    DRAWN.with(|during| during.set(crate::storage::Session::fixture_draws() - drawn));
    let after = key_2_fingerprint(world);
    FINGERPRINTS.with(|sampled| sampled.set((before, after)));
    let successor = warm_state(world).successor;
    let warm = world.scene.owner.tenure().get();
    SESSIONS.with(|sessions| sessions.set([first, successor, warm, 0]));
    ran
}

fn judge_reversed_unserved_1(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    drop_served(world, 1);
    judge_reversed(world, now)
}

fn hold_burst_on_one_page(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let pages = record_under(world.scene.owner.tenure()).pages;
    let mut burst = burst_of(pages);
    burst.retain(|(k, _)| page_of(k, pages) == page_of(&key(2), pages));
    plant_once(world, |_| burst.len() == ALONGSIDE + 2);
    burst_held(world, burst)
}

fn judge_after_hold(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| {
        hold(world, (key(3), one(1))) && world.scene.owner.held_invalidations() == 1
    });
    judge_warm(world, now)
}

fn relaunch_cold(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.relaunch(now);
    let cold = world.scene.owner.tenure().get();
    SESSIONS.with(|sessions| {
        let [first, successor, warm, _] = sessions.get();
        sessions.set([first, successor, warm, cold]);
    });
    1
}

/// Resumes the halted device and closes the owner under the default
/// quiesce, so the write of the removal record's block executes. The
/// change counts as planted only where that write waited at the resume.
fn close_resumed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| {
        let waited = waiting_block(world).is_some();
        world.scene.control.set_halted(false);
        waited
    });
    close_first(world, now)
}

/// Runs the history's relaunch and, once it returns, records the two halves
/// of `KEY_2_LIVE` in `LIVE_HALVES`, also where the mark did not form.
fn relaunch_halves_read(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let ran = relaunch_offered(world, now);
    let ahead = deadline_ahead(world);
    let kept = warm_state(world).uncovered_kept.as_ref();
    let kept_2 = kept.map(|kept| kept.contains(&2));
    LIVE_HALVES.with(|halves| halves.set(Some((ahead, kept_2))));
    ran
}

/// Relaunches the successor under a coverage that holds no entry, as a
/// successor that fenced no page of the tenure's store loads, and hands
/// the judgment the probe of that load without key 2. The change counts
/// as planted only where the successor's own storage holds key 2 after an
/// `Open` load, so key 2's restore row comes from the successor's slot
/// alone.
fn relaunch_uncovered(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let layout = warm_state(world).layout;
    let Some((record, session)) = bumped(world) else {
        return premised(world, false, RELAUNCHED);
    };
    let open = relaunched_covered(world, now, (&record, layout, session), (None, None));
    if open != 0 {
        plant_once(world, |world| {
            let held = resident_unit(world.storage(), 2).is_some();
            let kept = warm_state(world).probe_kept.as_mut();
            held && kept.map(|kept| kept.retain(|&n| n != 2)).is_some()
        });
    }
    open
}

/// Leaves the tenure's suffix unopened, so the suffix refuses the record
/// of key 2's INVALIDATE and its step acknowledges nothing.
fn leave_suffix_unopened(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    plant_once(world, |_| true);
    1
}

/// Writes the waiting block of the removal record onto its unit of the
/// media ahead of the proven stop, so the unit reads the block's bytes
/// after the stop. The change counts as planted only where that write
/// waited alone and the unit read other bytes.
fn stop_over_landed_block(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| {
        let Some((block, start)) = waiting_block(world) else {
            return false;
        };
        let media = world.scene.control.shared_media();
        let mut media = media.borrow_mut();
        let Some(unit) = media.get_mut(start..start + block.len()) else {
            return false;
        };
        if *unit == block[..] {
            return false;
        }
        unit.copy_from_slice(&block);
        true
    });
    stop_proven(world, now)
}

/// Hands the stop key 2's walked entry under another allocation, so the
/// identity the waiting block's record names differs from the one the
/// stop reads the block against. The change counts as planted only where
/// the write waited alone.
fn stop_misnamed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| {
        if waiting_block(world).is_none() {
            return false;
        }
        let entry = warm_state(world).captured_2.as_mut();
        entry
            .map(|entry| entry.allocation = entry.allocation.wrapping_add(1))
            .is_some()
    });
    stop_proven(world, now)
}

/// Hands the relaunch key 2's walked deadline at exactly a second past the
/// latest bound of the physical reading each load takes. The deadline's
/// half of `KEY_2_LIVE` asks for more than that second, so it fails. The
/// change counts as planted only where that half holds for the saved
/// deadline moved one nanosecond later, so the planted deadline is the
/// latest one the half refuses. The change alters the saved deadline
/// alone, which no load of this row reads, so the probe's half holds as in
/// the registered history: the probe under no coverage ends `Open` with
/// key 2 kept. The case holds the two halves apart for this row, as it
/// does for `removal-landed`.
fn relaunch_at_bound(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| {
        let deadline = &mut warm_state(world).deadline_ns;
        let walked = deadline.replace(LOAD_LATEST_NS + SECOND_NS).is_some();
        walked && ahead_a_nanosecond_later(world)
    });
    relaunch_halves_read(world, now)
}

/// Whether the deadline's half of `KEY_2_LIVE` holds for key 2's saved
/// deadline moved one nanosecond later. The saved deadline stands unchanged
/// once the call returns.
fn ahead_a_nanosecond_later(world: &mut Mixed<'_, '_, '_>) -> bool {
    let saved = warm_state(world).deadline_ns;
    warm_state(world).deadline_ns = saved.map(|deadline| deadline + 1);
    let ahead = deadline_ahead(world);
    warm_state(world).deadline_ns = saved;
    ahead
}

/// Hands the judgment a run that marked no acknowledgment of key 2's
/// INVALIDATE, so its rows hold no INVALIDATE.
fn judge_covered_unacknowledged(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| {
        let marks = &mut world.history.marks;
        let held = marks.len();
        marks.retain(|mark| *mark != KEY_2_INVALIDATED);
        marks.len() < held
    });
    judge_covered(world, now)
}

/// Hands the judgment key 2 as a key the successor served its exact bytes.
fn judge_covered_served(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| {
        warm_state(world).served.push(2);
        true
    });
    judge_covered(world, now)
}

/// Hands the judgment key 2 as a key the probe under the successor's
/// coverage held at its load's end.
fn judge_covered_probe_kept(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| {
        let kept = warm_state(world).probe_kept.as_mut();
        kept.map(|kept| kept.push(2)).is_some()
    });
    judge_covered(world, now)
}

static GET_CANCELLED: [Step; 12] = replaced(
    WL2_KEPT,
    "look-up",
    step("look-up", look_ready, look_up_cancelled),
);

static UNSERVED_WITHHELD: [Step; 12] = replaced(
    WL2_KEPT_UNRESTORED,
    "judge-withheld",
    step("judge-withheld", always, judge_withheld_unserved),
);

static UNSERVED: [Step; 12] = replaced(
    WL2_KEPT,
    "judge-warm",
    step("judge-warm", always, judge_unserved),
);

/// The second pass starts after the close with no drain before it, so a pass is in flight to misnumber.
static ATTEMPT_MISNUMBERED: [Step; 18] = replaced(
    replaced(
        replaced(
            WL1_ATTEMPTED,
            "drain-closed",
            step("no-drain", always, removed_step),
        ),
        "attempt-pass",
        step("start-closed", always, start_pass),
    ),
    "publish-attempt",
    step("publish-attempt", pass_ready, attempt_misnumbered),
);

/// The pass after the close starts with no drain before it, so the storage admits it and its cut holds every
/// published key.
static ATTEMPT_ADMITTED: [Step; 18] = replaced(
    replaced(
        WL1_ATTEMPTED,
        "drain-closed",
        step("no-drain", always, removed_step),
    ),
    "publish-attempt",
    step("publish-attempt", pass_ready, publish_attempt_reached),
);

/// The drain's mark is cleared before the attempt, so the storage admits a pass whose cut omits the drained keys.
static ATTEMPT_UNMARKED: [Step; 18] = replaced(
    replaced(
        WL1_ATTEMPTED,
        "attempt-pass",
        step("attempt-pass", always, attempt_unmarked),
    ),
    "publish-attempt",
    step("publish-attempt", pass_ready, publish_attempt_reached),
);

/// A pass starts after the close in the drain's place and is in flight at the attempt, so the storage refuses the
/// attempted start `InFlight`.
static ATTEMPT_IN_FLIGHT: [Step; 18] = replaced(
    replaced(
        replaced(
            WL1_ATTEMPTED,
            "drain-closed",
            step("start-closed", always, start_pass),
        ),
        "attempt-pass",
        step("attempt-pass", always, attempt_in_flight),
    ),
    "publish-attempt",
    step("publish-attempt", pass_ready, publish_attempt_reached),
);

/// The drain control's script with no drain, so no mark stands when `start_unmarked` clears it.
static UNMARKED_WITHOUT_DRAIN: [Step; 18] = replaced(
    WL1_UNMARKED,
    "drain-closed",
    step("no-drain", always, removed_step),
);

/// The drain control's script with a pass in flight from before the drain, so the drain's mark stands and the
/// storage refuses the control's start `InFlight`.
static UNMARKED_START_REFUSED: [Step; 18] = replaced(
    WL1_UNMARKED,
    "drain-closed",
    step("drain-closed", always, drain_under_a_pass),
);

/// The join control's script with no pass in flight when key 2 publishes, so no pass holds the fill's mark when
/// `publish_2_unmarked` clears it.
static UNMARKED_WITHOUT_PASS: [Step; 12] = replaced(
    WL2_UNMARKED,
    "start-pass",
    step("no-pass", always, removed_step),
);

fn unit_lost(script: &[Step]) -> &'static [Step] {
    let planted = script.iter().map(|&registered| match registered.name {
        "publish-pass" => Step {
            run: publish_unit_lost,
            ..registered
        },
        _ => registered,
    });
    Box::leak(planted.collect())
}

/// Key 2 publishes before the pass starts, so the pass can still publish when the planted step releases it.
static RELEASED: [Step; 12] = replaced(
    WL2_KEPT,
    "publish-pass",
    step("publish-pass", pass_ready, publish_released),
);

/// The fill of key 2 releases the pass in flight before the planted step runs, so that step has no pass left to
/// release.
static RELEASED_BY_THE_FILL: [Step; 12] = replaced(
    WL2_LOST,
    "publish-pass",
    step("publish-pass", pass_ready, publish_released),
);

fn stay(_: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    STAY
}

static STALLED: [Step; 12] = replaced(
    replaced(
        WL2_KEPT,
        "publish-pass",
        step("publish-pass", pass_ready, publish_released),
    ),
    "suffix-landed",
    step("suffix-landed", always, stay),
);

static STALE_RECORD: [Step; 12] = replaced(
    WL2_KEPT,
    "relaunch",
    step("relaunch", relaunchable, relaunch_stale),
);

static SAMPLED: [Step; 12] = replaced(
    WL2_KEPT,
    "relaunch",
    step("relaunch", relaunchable, relaunch_sampled),
);

static KEY_1_UNSERVED: [Step; 15] = replaced(
    WL5_REVERSED,
    "judge-reversed",
    step("judge-reversed", always, judge_reversed_unserved_1),
);

static ONE_PAGE_BURST: [Step; 15] = replaced(
    WL5_IN_ORDER,
    "hold-burst",
    step("hold-burst", always, hold_burst_on_one_page),
);

static SUCCESSOR_HOLDS: [Step; 15] = replaced(
    WL5_IN_ORDER,
    "judge-warm",
    step("judge-warm", always, judge_after_hold),
);

static SUFFIX_UNOPENED: [Step; 15] = replaced(
    replaced(
        WL7_OMITTED,
        "open-suffix",
        step("suffix-unopened", always, leave_suffix_unopened),
    ),
    "suffix-landed",
    step("suffix-landed", always, mark_landed),
);

static BLOCK_ON_MEDIA: [Step; 15] = replaced(
    WL7_OMITTED,
    "stop-proven",
    step("stop-over-landed-block", stop_ready, stop_over_landed_block),
);

static REMOVAL_MISNAMED: [Step; 15] = replaced(
    WL7_OMITTED,
    "stop-proven",
    step("stop-misnamed", stop_ready, stop_misnamed),
);

static DEADLINE_AT_BOUND: [Step; 15] = replaced(
    WL7_OMITTED,
    "relaunch-offered",
    step("relaunch-at-bound", relaunchable, relaunch_at_bound),
);

static REMOVAL_LANDED: [Step; 15] = replaced(
    replaced(
        WL7_OMITTED,
        "stop-proven",
        step("close-resumed", stop_ready, close_resumed),
    ),
    "relaunch-offered",
    step("relaunch-landed", relaunchable, relaunch_halves_read),
);

static SUCCESSOR_UNCOVERED: [Step; 15] = replaced(
    WL7_OMITTED,
    "relaunch-offered",
    step("relaunch-uncovered", relaunchable, relaunch_uncovered),
);

static UNACKNOWLEDGED: [Step; 15] = replaced(
    WL7_OMITTED,
    "judge-covered",
    step("judge-covered", always, judge_covered_unacknowledged),
);

static PROBE_KEPT: [Step; 15] = replaced(
    WL7_OMITTED,
    "judge-covered",
    step("judge-covered", always, judge_covered_probe_kept),
);

static COVERED_SERVED: [Step; 15] = replaced(
    WL7_OMITTED,
    "judge-covered",
    step("judge-covered", always, judge_covered_served),
);

static COLD_AFTER_WARM: [Step; 14] = [
    step("arm", always, arm_warm),
    step("fill-2", always, fill_2),
    step("publish-2", fill_written, publish_2),
    step("start-pass", always, start_pass),
    step("publish-pass", pass_ready, publish_pass),
    step("open-suffix", always, open_tenure_suffix),
    step("suffix-landed", suffix_landed, mark_landed),
    step("close-owner", always, close_first),
    step("relaunch", relaunchable, relaunch_sampled),
    step("look-up", look_ready, look_up),
    step("judge-warm", always, judge_warm),
    step("close-warm-owner", always, close_first),
    step("relaunch-cold", relaunchable, relaunch_cold),
    JUDGE,
];

/// Each planted change ends the run under the premise or rule its step
/// names: a cancelled GET under `LOOKED_UP`, a published key whose served
/// evidence is dropped under `RESTORED` for a withholding control and under
/// the loss rule for the ordinary judgment, a pass started after the
/// close, with no drain before it, whose walk names another counter under
/// `ATTEMPT_ENDED`, a checkpoint unit whose result is taken before the step
/// reads it under `PASS_PUBLISHED` once the wait passes `BOUND_US`, and a
/// relaunch over a record a planted bump moved under `RELAUNCHED`.
/// A `wl5` burst containing only entries from key 2's page ends under
/// `BURST_HELD`. A `wl7` tenure whose suffix stays unopened acknowledges
/// no INVALIDATE of key 2 and ends under `KEY_2_INVALIDATED`. A `wl7` stop
/// that reads the waiting block against another identity than the one its
/// record names ends under `REMOVAL_NAMED`. A `wl7` stop
/// over a unit that already reads the bytes of the waiting block ends
/// under `BLOCK_UNWRITTEN`. A `wl7` relaunch whose saved deadline of key 2
/// stands a second past the latest bound of the loads' physical reading,
/// and no further, ends under `KEY_2_LIVE`. A `wl7` tenure whose device
/// resumes ahead of an ordinary close lands the removal record's block:
/// the probe under no coverage ends `Open` without key 2, and the run ends
/// under `KEY_2_LIVE`. The case holds the two halves of that mark apart
/// for these two rows: the first fails the deadline's half alone and the
/// second the probe's half alone. Every other row leaves `LIVE_HALVES`
/// empty. A `wl7`
/// successor that loads under no coverage restores key 2, and the
/// judgment, handed the probe of that load without key 2, fails the
/// restore row of the successor's slot by the covered-restore rule. A
/// `wl7` judgment
/// with no acknowledgment marked holds no INVALIDATE row and fails the
/// omitted entry by the loss rule. A `wl7` judgment handed key 2 as held
/// by the probe under the successor's coverage, with the successor's slot
/// gone and its read missing, fails by the covered-restore rule. A `wl7`
/// judgment handed key 2 as served, with the load's omission witnessed,
/// fails by the rule of a hit an acknowledged invalidation covered. Each
/// run ends complete in the class of its declared ending. The case runs
/// every row on every pinned root before it fails and names each run that
/// departed or panicked, so a tree that changes the endings of two rows
/// shows both.
#[test]
fn each_planted_change_ends_under_its_named_premise_or_rule() {
    let lost = Expect::Violation(Obligation::Restart, LOST);
    let covered = Expect::Violation(Obligation::History, COVERED_RESTORE);
    let covered_hit = Expect::Violation(Obligation::History, COVERED_HIT);
    let looked: &[&str] = &[LOADED_OPEN, LOOKED_UP];
    let cases: [(&str, &'static [Step], Expect, &'static [&str]); 16] = [
        (
            "get-cancelled",
            &GET_CANCELLED,
            Expect::Unsuccessful(LOOKED_UP),
            &[],
        ),
        (
            "unserved-withheld",
            &UNSERVED_WITHHELD,
            Expect::Unsuccessful(RESTORED),
            UNRESTORED_PREMISE,
        ),
        ("unserved", &UNSERVED, lost, looked),
        (
            "attempt-misnumbered",
            &ATTEMPT_MISNUMBERED,
            Expect::Unsuccessful(ATTEMPT_ENDED),
            &[],
        ),
        (
            "unit-lost",
            unit_lost(&WL2_KEPT),
            Expect::Unsuccessful(PASS_PUBLISHED),
            &[],
        ),
        (
            "stale-record",
            &STALE_RECORD,
            Expect::Unsuccessful(RELAUNCHED),
            &[],
        ),
        (
            "one-page-burst",
            &ONE_PAGE_BURST,
            Expect::Unsuccessful(BURST_HELD),
            &[],
        ),
        (
            "suffix-unopened",
            &SUFFIX_UNOPENED,
            Expect::Unsuccessful(KEY_2_INVALIDATED),
            &[],
        ),
        (
            "removal-misnamed",
            &REMOVAL_MISNAMED,
            Expect::Unsuccessful(REMOVAL_NAMED),
            &[],
        ),
        (
            "block-on-media",
            &BLOCK_ON_MEDIA,
            Expect::Unsuccessful(BLOCK_UNWRITTEN),
            &[],
        ),
        (
            "deadline-at-bound",
            &DEADLINE_AT_BOUND,
            Expect::Unsuccessful(KEY_2_LIVE),
            &[],
        ),
        (
            "removal-landed",
            &REMOVAL_LANDED,
            Expect::Unsuccessful(KEY_2_LIVE),
            &[],
        ),
        (
            "successor-uncovered",
            &SUCCESSOR_UNCOVERED,
            covered,
            &[KEY_2_INVALIDATED, BLOCK_UNWRITTEN, LOADED_OPEN],
        ),
        ("unacknowledged", &UNACKNOWLEDGED, lost, &[KEY_2_OMITTED]),
        ("probe-kept", &PROBE_KEPT, covered, &[KEY_2_MISSING]),
        (
            "covered-served",
            &COVERED_SERVED,
            covered_hit,
            &[KEY_2_OMITTED],
        ),
    ];
    let mut departed = Vec::new();
    for (name, script, expect, premise) in cases {
        let class = match expect {
            Expect::Pass => Ending::Pass,
            Expect::Unsuccessful(_) => Ending::Unsuccessful,
            Expect::Violation(..) => Ending::Violation,
        };
        for root in ROOTS {
            let run = (script, WL2_KEPT_WITNESSES);
            let ended =
                crate::sim::unwind::caught(|| ended_planted(name, run, expect, premise, 1, root));
            let (terminal, first) = match ended {
                Ok(ended) => ended,
                Err(panic) => {
                    departed.push(format!("{name} at {root} panicked at {panic}"));
                    continue;
                }
            };
            if !PLANTED.with(Cell::get) {
                departed.push(format!("{name} at {root}: the change was not planted"));
            }
            let declared = expect.failure();
            if first != declared {
                departed.push(format!(
                    "{name} at {root} ended with the first failure {first:?}, declared {declared:?}"
                ));
            }
            if !matches!(terminal, Terminal::Complete { outcome, .. } if outcome == class) {
                departed.push(format!("{name} at {root} ended {terminal:?}"));
            }
            let read = LIVE_HALVES.with(Cell::get);
            let halves = match name {
                "deadline-at-bound" => Some((false, Some(true))),
                "removal-landed" => Some((true, Some(false))),
                _ => None,
            };
            if read != halves {
                departed.push(format!(
                    "{name} at {root}: whether the saved deadline stood more than a second past the bound and whether \
                     the probe under no coverage kept key 2 read {read:?}, declared {halves:?}"
                ));
            }
        }
    }
    assert!(departed.is_empty(), "{}", departed.join("\n"));
}

/// `attempt_pass` marks `AFTER_DRAIN` only for a start the storage refuses `Drained`. A start admitted with no
/// drain before it publishes a cut that holds every key, and the run ends Unsuccessful under `AFTER_DRAIN` at its
/// judgment. A start admitted once the drain's mark is cleared publishes a cut without the drained keys, and the
/// run records the loss. A start refused `InFlight` ends the run Unsuccessful under `AFTER_DRAIN` at the attempt,
/// before the step that follows it.
#[test]
fn the_attempt_after_the_drain_marks_its_witness_only_for_a_start_refused_drained() {
    let unmarked = Expect::Unsuccessful(AFTER_DRAIN);
    let lost = Expect::Violation(Obligation::Restart, LOST);
    let cases = [
        (
            "attempt-admitted",
            &ATTEMPT_ADMITTED[..],
            unmarked,
            (false, true),
        ),
        (
            "attempt-unmarked",
            &ATTEMPT_UNMARKED[..],
            lost,
            (true, true),
        ),
        (
            "attempt-in-flight",
            &ATTEMPT_IN_FLIGHT[..],
            unmarked,
            (true, false),
        ),
    ];
    for (name, script, expect, (planted, reached)) in cases {
        for root in ROOTS {
            let script = (script, WL1_ATTEMPTED_WITNESSES);
            let first = run_witnessed(name, script, expect, &[], 1, root);
            assert_eq!(
                PLANTED.with(Cell::get),
                planted,
                "{name} at {root}: the change was planted"
            );
            assert_eq!(first, Ok(expect.failure()), "{name} at {root}");
            assert_eq!(
                PUBLISH_REACHED.with(Cell::get),
                reached,
                "{name} at {root}: the run reached the step after the attempt"
            );
        }
    }
}

/// Each control's premise needs the mark it clears to have stood, and the drain control's needs its start admitted
/// too. The drain control's script with no drain ends Unsuccessful under `UNMARKED_STARTED`, as it does with the
/// drain's mark standing and its start refused `InFlight`. The join control's script with no pass in flight when
/// key 2 publishes ends Unsuccessful under `JOIN_UNMARKED`.
#[test]
fn a_control_whose_cleared_mark_or_start_is_missing_ends_unsuccessful_under_its_premise() {
    let lost = Expect::Violation(Obligation::Restart, LOST);
    let cases = [
        (
            "unmarked-without-drain",
            &UNMARKED_WITHOUT_DRAIN[..],
            UNMARKED_PREMISE,
            UNMARKED_STARTED,
            false,
        ),
        (
            "unmarked-start-refused",
            &UNMARKED_START_REFUSED[..],
            UNMARKED_PREMISE,
            UNMARKED_STARTED,
            true,
        ),
        (
            "unmarked-without-pass",
            &UNMARKED_WITHOUT_PASS[..],
            UNJOINED_PREMISE,
            JOIN_UNMARKED,
            false,
        ),
    ];
    for (name, script, premise, witness, planted) in cases {
        for root in ROOTS {
            let first = run(name, script, lost, premise, 1, root);
            assert_eq!(
                PLANTED.with(Cell::get),
                planted,
                "{name} at {root}: the change was planted"
            );
            assert_eq!(
                first,
                Ok(Expect::Unsuccessful(witness).failure()),
                "{name} at {root}"
            );
        }
    }
}

#[test]
fn a_lost_unit_result_ends_the_wl3_and_wl4_scripts_under_pass_published() {
    let scripts: [(&str, &[Step]); 2] =
        [("wl3-unit-lost", &WL3_CAPPED), ("wl4-unit-lost", &WL4_KEPT)];
    let expect = Expect::Unsuccessful(PASS_PUBLISHED);
    for (name, script) in scripts {
        let script = unit_lost(script);
        for root in ROOTS {
            let first = run(name, script, expect, &[], 1, root);
            assert!(
                PLANTED.with(Cell::get),
                "{name} at {root}: the change was planted"
            );
            assert_eq!(
                first,
                Ok(expect.failure()),
                "{name} at {root}: the script's own guard on publish-pass lets the wait pass the bound"
            );
        }
    }
}

/// A capture pass released after key 2 is acknowledged is ended, and the
/// one replacement pass `publish_raced` starts publishes: the load ends
/// `Open`, both keys serve their exact bytes and the judgment keeps them.
/// Key 2 publishes before the pass starts, so the planted step alone
/// releases the pass: the step is planted and a replacement pass starts.
#[test]
fn a_released_pass_is_replaced_by_one_that_publishes() {
    for root in ROOTS {
        let first = run("released", &RELEASED, Expect::Pass, &[], 1, root);
        assert!(PLANTED.with(Cell::get), "released at {root}");
        assert!(
            REPLACED.with(Cell::get),
            "released at {root}: a replacement pass started"
        );
        assert_eq!(first, Ok(None), "released at {root}");
    }
}

/// The planted release counts nothing on a pass the fill of key 2 has released. The fill's release starts the
/// replacement pass, and the run passes as `wl2-fill-in-pass-lost` does, with no change planted.
#[test]
fn a_planted_release_counts_nothing_on_a_pass_the_fill_released() {
    for root in ROOTS {
        let name = "released-by-the-fill";
        let first = run(name, &RELEASED_BY_THE_FILL, Expect::Pass, &[], 1, root);
        assert!(!PLANTED.with(Cell::get), "{name} at {root}");
        assert!(
            REPLACED.with(Cell::get),
            "{name} at {root}: a replacement pass started"
        );
        assert_eq!(first, Ok(None), "{name} at {root}");
    }
}

/// A script whose `suffix-landed` step returns `STAY` on every turn ends at a run limit, and `run`
/// returns `Err` with an `Inconclusive` terminal. A passing case requires `Ok(None)`.
#[test]
fn a_run_that_stalls_before_its_judgment_is_no_pass() {
    for root in ROOTS {
        let ended = run("stalled", &STALLED, Expect::Pass, &[], 1, root);
        assert!(PLANTED.with(Cell::get), "stalled at {root}");
        assert!(
            matches!(
                ended,
                Err(Terminal::Complete {
                    outcome: Ending::Inconclusive,
                    ..
                })
            ),
            "{ended:?} at {root}"
        );
    }
}

/// The warm successor fingerprints key 2 under its own key pair: the
/// fingerprint differs from the first tenure's, and the run passes, so the
/// load ended `Open` and key 2 served its exact bytes.
#[test]
fn a_warm_successor_fingerprints_a_restored_key_under_its_own_pair() {
    for root in ROOTS {
        let first = run("sampled", &SAMPLED, Expect::Pass, &[], 1, root);
        assert_eq!(first, Ok(None), "sampled at {root}");
        let (before, after) = FINGERPRINTS.with(Cell::get);
        assert!(
            before.is_some() && after.is_some(),
            "{before:?} {after:?} at {root}"
        );
        assert_ne!(before, after, "at {root}");
    }
}

/// A cold, a warm and a cold attach on one media take strictly rising
/// sessions, the warm owner's session is its record bump's, and the warm
/// relaunch draws no fixture session.
#[test]
fn a_cold_attach_after_a_warm_one_takes_a_higher_session() {
    for root in ROOTS {
        let first = run(
            "cold-after-warm",
            &COLD_AFTER_WARM,
            Expect::Pass,
            &[],
            2,
            root,
        );
        assert_eq!(first, Ok(None), "cold-after-warm at {root}");
        let [cold, bumped, warm, later] = SESSIONS.with(Cell::get);
        assert_eq!(warm, bumped, "at {root}");
        assert_eq!(DRAWN.with(Cell::get), 0, "at {root}");
        assert!(
            cold < warm && warm < later,
            "{cold} {warm} {later} at {root}"
        );
    }
}

#[test]
fn a_reversed_burst_without_key_1_served_ends_unsuccessful() {
    for root in ROOTS {
        let expect = Expect::Unsuccessful(KEY_2_ALONE);
        let first = run("key-1-unserved", &KEY_1_UNSERVED, expect, &[], 1, root);
        assert!(PLANTED.with(Cell::get), "key-1-unserved at {root}");
        assert_eq!(first, Ok(expect.failure()), "key-1-unserved at {root}");
    }
}

#[test]
fn a_covered_warm_successor_holds_a_fresh_invalidate() {
    for root in ROOTS {
        PLANTED.with(|planted| planted.set(false));
        let built = warm_load("holds", &SUCCESSOR_HOLDS, WL5_WITNESSES, Expect::Pass);
        let (terminal, first) = ended(Box::leak(Box::new(built)), root);
        assert!(PLANTED.with(Cell::get), "holds at {root}");
        assert_eq!(first, None, "holds at {root}");
        let passed = matches!(
            terminal,
            Terminal::Complete {
                outcome: Ending::Pass,
                ..
            }
        );
        assert!(passed, "holds at {root}: {terminal:?}");
    }
}

thread_local! {
    static OWNER_STARTED: Cell<bool> = const { Cell::new(true) };
}

fn note_owner(world: &Mixed<'_, '_, '_>) {
    OWNER_STARTED.with(|started| started.set(!world.closed));
}

fn relaunch_wide_under_capped(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |_| true);
    let ran = relaunched_under(world, now, CAPPED);
    note_owner(world);
    ran
}

static REFUSED_OPEN: [Step; 16] = replaced(
    WL3_WIDE,
    "relaunch-capped",
    step("relaunch-capped", relaunchable, relaunch_wide_under_capped),
);

#[test]
fn a_refused_open_of_an_earlier_tenures_checkpoint_fails_the_loss_rule_before_the_owner_starts() {
    let lost = Expect::Violation(Obligation::Restart, LOST);
    for root in ROOTS {
        let first = run("refused-open", &REFUSED_OPEN, lost, &[], 1, root);
        assert!(PLANTED.with(Cell::get), "refused-open at {root}");
        assert_eq!(first, Ok(lost.failure()), "refused-open at {root}");
        assert!(!OWNER_STARTED.with(Cell::get), "refused-open at {root}");
    }
}

thread_local! {
    static COVERED: Cell<Option<(bool, bool, [bool; 2])>> = const { Cell::new(None) };
}

fn relaunch_covering_key_1(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    relaunched_covering_key_1(world, now, None)
}

fn relaunch_covering_key_1_clocked(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match load_clock(world, -30 * SECOND_I64, SUCCESSOR_TICK) {
        Some(clock) => relaunched_covering_key_1(world, now, Some(clock)),
        None => premised(world, false, DEADLINE_READ),
    }
}

fn relaunched_covering_key_1(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    clock: Option<LoadClock>,
) -> u64 {
    plant_once(world, |_| true);
    let Some((record, session)) = bumped(world) else {
        return premised(world, false, RELAUNCHED);
    };
    let layout = warm_state(world).layout;
    let coverage = crate::storage::volume_fixture::fenced(&[key(1)]);
    let inputs = (clock, Some(&*coverage));
    let open = relaunched_covered(world, now, (&record, layout, session), inputs);
    note_owner(world);
    let started = world.history.marks.contains(&LOADED_OPEN);
    let kept = resident_keys(world)(world.storage());
    let warm = world.history.warm.as_ref().expect("the warm-load state");
    let agreed = warm.probe_kept.as_ref() == Some(&kept);
    let resident = [kept.contains(&1), kept.contains(&2)];
    COVERED.with(|covered| covered.set(Some((started, agreed, resident))));
    open
}

static COVERING: [Step; 12] = replaced(
    WL2_KEPT,
    "relaunch",
    step("relaunch-covering", relaunchable, relaunch_covering_key_1),
);

static COVERING_CLOCKED: [Step; 12] = replaced(
    WL2_KEPT,
    "relaunch",
    step(
        "relaunch-covering-clocked",
        relaunchable,
        relaunch_covering_key_1_clocked,
    ),
);

#[test]
fn a_probe_under_the_successors_coverage_keeps_the_keys_the_successor_keeps() {
    for (name, script) in [("covering", &COVERING), ("clocked", &COVERING_CLOCKED)] {
        for root in ROOTS {
            COVERED.with(|covered| covered.set(None));
            OWNER_STARTED.with(|started| started.set(false));
            let expect = Expect::Violation(Obligation::Restart, LOST);
            let first = run(name, script, expect, &[], 1, root);
            assert!(PLANTED.with(Cell::get), "{name} at {root}");
            assert!(OWNER_STARTED.with(Cell::get), "{name} at {root}");
            assert_eq!(
                COVERED.with(Cell::get),
                Some((true, true, [false, true])),
                "{name} at {root}: the covered key 1 leaves and the uncovered key 2 stays"
            );
            assert_eq!(first, Ok(expect.failure()), "{name} at {root}");
        }
    }
}

fn relaunch_over_a_cleared_record(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |world| {
        let warm = warm_state(world);
        let Some(read) = warm.read.take() else {
            return false;
        };
        let bumped = warm.host.bump(&read).ok();
        let later = bumped.as_ref().map(|bumped| bumped.committed().clone());
        let session = bumped.and_then(|bumped| crate::storage::Session::activate(bumped).ok());
        let cleared = later
            .as_ref()
            .zip(session.as_ref())
            .and_then(|(later, session)| {
                let named = later.value().checkpoint?;
                let account = crate::failover::report::FellBack {
                    refusal: LoadRefusal::StaleWrite,
                    cause: crate::storage::LoadCause::Saved,
                };
                (warm.host)
                    .drop_checkpoint(later, session, named, account)
                    .ok()
            });
        let planted = cleared.is_some();
        warm.read = cleared.or(later).or(Some(read));
        planted
    });
    let ran = relaunch_warm(world, now);
    note_owner(world);
    ran
}

static CLEARED_RECORD: [Step; 12] = replaced(
    WL2_KEPT,
    "relaunch",
    step(
        "relaunch-unnamed",
        relaunchable,
        relaunch_over_a_cleared_record,
    ),
);

#[test]
fn a_bumped_record_that_names_no_checkpoint_ends_unsuccessful_with_no_relaunch() {
    let expect = Expect::Unsuccessful(LOADED_OPEN);
    for root in ROOTS {
        OWNER_STARTED.with(|started| started.set(true));
        let first = run("unnamed", &CLEARED_RECORD, expect, &[], 1, root);
        assert!(PLANTED.with(Cell::get), "unnamed at {root}");
        assert_eq!(first, Ok(expect.failure()), "unnamed at {root}");
        assert!(!OWNER_STARTED.with(Cell::get), "unnamed at {root}");
    }
}

type Routed = (Option<u64>, Option<u64>);
type Probing = (Option<u64>, Option<Routed>, Option<u64>, u64);

thread_local! {
    static CLAMPED: Cell<Option<(bool, bool)>> = const { Cell::new(None) };
    static ROUTED: Cell<Option<Probing>> = const { Cell::new(None) };
    static PROBE_TICK: Cell<Option<(Option<u64>, u64)>> = const { Cell::new(None) };
}

const NEAR_CLAMP: u64 = (u32::MAX as u64 - 2) * SECOND_NS;

fn relaunch_near_the_clamp(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |_| true);
    let Some(clock) = load_clock(world, -5 * SECOND_I64, NEAR_CLAMP) else {
        return premised(world, false, DEADLINE_READ);
    };
    let Some((record, session)) = bumped(world) else {
        return premised(world, false, RELAUNCHED);
    };
    let layout = warm_state(world).layout;
    let probed = |world: &Mixed<'_, '_, '_>, clock| {
        let session = crate::storage::session_at(record.generation.get(), record.attempts - 1);
        let held = |storage: &Storage<TestPlatform>| resident_unit(storage, 2).is_some();
        world.probe_warm(now, (&record, layout, session), (Some(clock), None), held)
    };
    let early = LoadClock {
        monotonic_ns: SECOND_NS,
        ..clock
    };
    let opened = probed(world, early) == Some(Ok(true));
    let refusal = MetadataOutcome::Unloadable(LoadRefusal::Unrestorable);
    let refused = probed(world, clock) == Some(Err(refusal));
    CLAMPED.with(|clamped| clamped.set(Some((opened, refused))));
    let ran = relaunched_covered(world, now, (&record, layout, session), (Some(clock), None));
    note_owner(world);
    ran
}

static NEAR_THE_CLAMP: [Step; 10] = replaced(
    WL4_KEPT,
    "relaunch-expired",
    step("relaunch-near-clamp", relaunchable, relaunch_near_the_clamp),
);

#[test]
fn a_load_refused_at_the_successors_sample_fails_the_loss_rule_before_the_owner_starts() {
    let lost = Expect::Violation(Obligation::Restart, LOST);
    for root in ROOTS {
        CLAMPED.with(|clamped| clamped.set(None));
        OWNER_STARTED.with(|started| started.set(true));
        let first = run("near-clamp", &NEAR_THE_CLAMP, lost, &[], 1, root);
        assert!(PLANTED.with(Cell::get), "near-clamp at {root}");
        assert_eq!(
            CLAMPED.with(Cell::get),
            Some((true, true)),
            "near-clamp at {root}"
        );
        assert_eq!(first, Ok(lost.failure()), "near-clamp at {root}");
        assert!(!OWNER_STARTED.with(Cell::get), "near-clamp at {root}");
    }
}

fn relaunch_probing_key_2(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |_| true);
    let first = key_2_fingerprint(world);
    let Some((record, session)) = bumped(world) else {
        return premised(world, false, RELAUNCHED);
    };
    let layout = warm_state(world).layout;
    let probe = crate::storage::session_at(record.generation.get(), record.attempts - 1);
    let routed = |storage: &Storage<TestPlatform>| {
        let fingerprint = storage.fingerprint_of(&key(2)).map(|route| route.2);
        (
            fingerprint,
            crate::storage::owner_fixture::last_sample(storage),
        )
    };
    let probed = world.probe_warm(now, (&record, layout, probe), (None, None), routed);
    let probed = probed.and_then(Result::ok);
    let ran = relaunched_covered(world, now, (&record, layout, session), (None, None));
    let successor = key_2_fingerprint(world);
    ROUTED.with(|routed| routed.set(Some((first, probed, successor, ticks(now)))));
    ran
}

static PROBING: [Step; 12] = replaced(
    WL2_KEPT,
    "relaunch",
    step("relaunch-probing", relaunchable, relaunch_probing_key_2),
);

#[test]
fn a_probe_routes_a_restored_key_under_the_successors_hasher_at_the_relaunchs_tick() {
    for root in ROOTS {
        ROUTED.with(|routed| routed.set(None));
        let first = run("probing", &PROBING, Expect::Pass, &[], 1, root);
        assert_eq!(first, Ok(None), "probing at {root}");
        let Some((first, Some((probed, sampled)), successor, tick)) = ROUTED.with(Cell::get) else {
            panic!("probing at {root}: {:?}", ROUTED.with(Cell::get));
        };
        assert!(probed.is_some() && probed == successor, "probing at {root}");
        assert_ne!(probed, first, "probing at {root}");
        assert_eq!(sampled, Some(tick), "probing at {root}");
    }
}

fn relaunch_after_an_unfinished_probe(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |_| true);
    let Some((record, session)) = bumped(world) else {
        return premised(world, false, RELAUNCHED);
    };
    let layout = warm_state(world).layout;
    let unfinished = Some(Err(MetadataOutcome::Bootstrapping));
    let named = (&record, layout, session);
    let ran = relaunched_after(world, now, named, (None, None), unfinished);
    note_owner(world);
    ran
}

static UNFINISHED: [Step; 12] = replaced(
    WL2_KEPT,
    "relaunch",
    step(
        "relaunch-unfinished",
        relaunchable,
        relaunch_after_an_unfinished_probe,
    ),
);

#[test]
fn a_probe_that_ends_in_no_refusal_and_no_open_ends_unsuccessful_with_no_relaunch() {
    let expect = Expect::Unsuccessful(LOADED_OPEN);
    for root in ROOTS {
        OWNER_STARTED.with(|started| started.set(true));
        let first = run("unfinished", &UNFINISHED, expect, &[], 1, root);
        assert!(PLANTED.with(Cell::get), "unfinished at {root}");
        assert_eq!(first, Ok(expect.failure()), "unfinished at {root}");
        assert!(!OWNER_STARTED.with(Cell::get), "unfinished at {root}");
    }
}

fn probe_record_changed(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    change: fn(&mut crate::failover::records::NamedCheckpoint),
) -> u64 {
    let mut probing = probing_session(world, true);
    plant_once(world, |_| {
        let named = probing
            .as_mut()
            .and_then(|probing| probing.0.checkpoint.as_mut());
        named.map(change).is_some()
    });
    probe_under(world, now, true, probing)
}

fn probe_past_generation(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    probe_record_changed(world, now, |named| named.session += 1 << 32)
}

fn probe_below_epoch(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    probe_record_changed(world, now, |named| named.session |= 0xFFFF_FFFE)
}

static NEXT_PAST_GENERATION: [Step; 14] = replaced(
    WL6_REFUSED,
    "probe-next-generation",
    step("probe-past-generation", relaunchable, probe_past_generation),
);

static NEXT_BELOW_EPOCH: [Step; 14] = replaced(
    WL6_REFUSED,
    "probe-next-generation",
    step("probe-below-epoch", relaunchable, probe_below_epoch),
);

#[test]
fn a_probe_outside_the_next_generation_premise_ends_the_case_unsuccessful_under_it() {
    let expect = Expect::Unsuccessful(NEXT_GENERATION);
    let scripts: [(&str, &'static [Step], bool); 3] = [
        ("next-past-generation", &NEXT_PAST_GENERATION, true),
        ("next-below-epoch", &NEXT_BELOW_EPOCH, true),
        ("next-same-generation", &WL6_SAME, false),
    ];
    for (name, script, planted) in scripts {
        for root in ROOTS {
            let witnessed = (script, WL6_REFUSED_WITNESSES);
            let first = run_witnessed(name, witnessed, expect, &[], 1, root);
            assert_eq!(PLANTED.with(Cell::get), planted, "{name} at {root}");
            assert_eq!(first, Ok(expect.failure()), "{name} at {root}");
        }
    }
}

#[test]
fn an_open_probe_ends_unsuccessful_under_the_refusal_witness() {
    let asked = |&witness: &&'static str| match witness {
        PROBE_OPEN => STALE_REFUSED,
        witness => witness,
    };
    let witnesses: Vec<&'static str> = WL6_SAME_WITNESSES.iter().map(asked).collect();
    assert!(witnesses.contains(&STALE_REFUSED) && !witnesses.contains(&NEXT_GENERATION));
    let witnesses: &'static [&'static str] = witnesses.leak();
    let expect = Expect::Unsuccessful(STALE_REFUSED);
    for root in ROOTS {
        let ended = ended_witnessed("open-probe", (&WL6_SAME, witnesses), expect, root);
        assert_eq!(ended.1, expect.failure(), "at {root}");
        assert_eq!(ended.0, completed(Ending::Unsuccessful), "at {root}");
    }
}

/// `probe_opened_as_next` loads under the family's own bump of generation
/// `g`, then replaces the recorded probe's session and cut with those of
/// the generation `g + 1` session. The change is planted when the load kept
/// keys 1 and 2 resident.
fn probe_opened_as_next(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let next = probing_session(world, true);
    let same = probing_session(world, false);
    let ran = probe_under(world, now, false, same);
    plant_once(world, |world| {
        let probe = warm_state(world).probe.as_mut();
        let (Some((_, cut, session)), Some(probe)) = (next, probe) else {
            return false;
        };
        if probe.resident != [1, 2] {
            return false;
        }
        (probe.session, probe.cut) = (session.get(), cut);
        true
    });
    ran
}

static NEXT_OPENED: [Step; 14] = replaced(
    WL6_REFUSED,
    "probe-next-generation",
    step("probe-opened-as-next", relaunchable, probe_opened_as_next),
);

/// A probe that kept keys 1 and 2 resident, judged under the generation
/// `g + 1` session, fails `Obligation::History` by `UNNAMED` under each
/// pinned root.
#[test]
fn a_next_generation_probe_that_kept_keys_resident_fails_by_the_restore_rule() {
    let expect = Expect::Violation(Obligation::History, UNNAMED);
    for root in ROOTS {
        let witnessed = (&NEXT_OPENED[..], WL6_REFUSED_WITNESSES);
        let ended = ended_witnessed("next-opened", witnessed, expect, root);
        assert!(PLANTED.with(Cell::get), "next-opened at {root}");
        assert_eq!(ended.1, expect.failure(), "next-opened at {root}");
        assert_eq!(ended.0, completed(Ending::Violation), "at {root}");
    }
}

fn probe_same_generation_sampled(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    plant_once(world, |_| true);
    let ran = probe_generation(world, now, false);
    let sampled = warm_state(world).probe_sampled;
    PROBE_TICK.with(|tick| tick.set(Some((sampled, ticks(now)))));
    ran
}

static SAME_SAMPLED: [Step; 14] = replaced(
    WL6_SAME,
    "probe-same-generation",
    step("probe-sampled", relaunchable, probe_same_generation_sampled),
);

#[test]
fn a_same_generation_probe_loads_at_its_steps_tick() {
    for root in ROOTS {
        PROBE_TICK.with(|tick| tick.set(None));
        let witnessed = (&SAME_SAMPLED[..], WL6_SAME_WITNESSES);
        let first = run_witnessed("probe-sampled", witnessed, Expect::Pass, &[], 1, root);
        assert!(PLANTED.with(Cell::get), "probe-sampled at {root}");
        assert_eq!(first, Ok(None), "probe-sampled at {root}");
        let Some((sampled, tick)) = PROBE_TICK.with(Cell::get) else {
            panic!("probe-sampled at {root}: the step did not run");
        };
        assert!(tick > 0, "probe-sampled at {root}");
        assert_eq!(sampled, Some(tick), "probe-sampled at {root}");
    }
}

/// `probe_capped` probes under the family's own bump of generation `g` with
/// a layout whose entry cap of 1 lies below the two published keys.
fn probe_capped(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    warm_state(world).layout = Layout {
        entries: 1,
        ..LAYOUT
    };
    let probing = probing_session(world, false);
    let Some((reader, probed)) = probe_loaded(world, now, false, probing) else {
        return 0;
    };
    let refused = Some(Err(MetadataOutcome::Unloadable(LoadRefusal::Entries)));
    plant_once(world, |_| probed == refused);
    probe_kept(world, reader, probed)
}

static PROBE_CAPPED: [Step; 14] = replaced(
    WL6_SAME,
    "probe-same-generation",
    step("probe-capped", relaunchable, probe_capped),
);

#[test]
fn a_probe_refused_by_the_entry_cap_ends_unsuccessful_under_probed() {
    let expect = Expect::Unsuccessful(PROBED);
    for root in ROOTS {
        let witnessed = (&PROBE_CAPPED[..], WL6_SAME_WITNESSES);
        let ended = ended_witnessed("probe-capped", witnessed, expect, root);
        assert!(PLANTED.with(Cell::get), "probe-capped at {root}");
        assert_eq!(ended.1, expect.failure(), "probe-capped at {root}");
        assert_eq!(ended.0, completed(Ending::Unsuccessful), "at {root}");
    }
}
