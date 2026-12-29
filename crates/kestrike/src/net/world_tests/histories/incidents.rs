//! Incident histories and their controls.

use super::*;

use super::super::super::frame::{Kind, Status, retry_wait};
use super::super::super::link::Landed;
use super::super::super::observe::UNCHECKED_RECORD;
use super::super::super::owner_tests::client_config;
use super::super::super::rules::{Capture, Chain, Effect, MANIFEST, Rule, Selector};
pub(crate) mod descending;
pub(super) mod unknowns;
use crate::storage::FillPublishError;
use crate::storage::device::sim::Unwind;
use crate::storage::owner_fixture::set_clock;

const EXPIRY_S: u64 = 1;

const NANOS: u64 = 1_000_000_000;

fn publish_expiring(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let fill = world.history.fill.take().expect("a written fill");
    let deadline = (ticks(now) / NANOS + EXPIRY_S + 1) * NANOS;
    world.history.deadline = deadline;
    match world
        .scene
        .owner
        .publish_fill(fill, deadline, 2, &mut budget())
    {
        Ok(_) => {
            world.owner_due = now;
            mark(world, "replacement published with a finite expiry")
        }
        Err(_) => fail(
            world,
            Obligation::Progress,
            rule!("the replacement never published"),
        ),
    }
}

fn hold_clock_now(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if ticks(now) >= world.history.deadline {
        return fail(
            world,
            Obligation::History,
            rule!("the held sample began at or past the deadline"),
        );
    }
    world.history.clock = Some(ticks(now));
    world.history.wake = Some(world.history.deadline / 1_000 + 1);
    mark(world, "owner clock held below the deadline")
}

fn hold_clock_deadline(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.clock = Some(world.history.deadline);
    mark(world, "owner clock held at the deadline")
}

fn hold_clock_below(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.clock = Some(world.history.deadline - 1);
    mark(world, "owner clock held one tick below the deadline")
}

fn release_clock(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.clock = None;
    mark(world, "owner clock released")
}

/// The uploading client's session is active and the owner holds no request
/// of its peer.
pub(super) fn uploader_idle(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    let census = world.scene.owner.peer_census(PeerId(0));
    active_put(world, now) && census.active + census.draining == 0
}

fn past_deadline(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    ticks(now) > world.history.deadline
}

fn samples_projected(world: &Mixed<'_, '_, '_>) -> bool {
    world
        .clocks
        .iter()
        .all(|clock| clock.last == Some(clock.projection))
}

fn check_samples(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if !samples_projected(world) {
        return fail(
            world,
            Obligation::History,
            rule!("an owner turn sampled a tick other than its projection"),
        );
    }
    mark(world, "actor samples equal their projections")
}

fn served_under_held(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (outcome, bytes) = fresh_result(world);
    if outcome != Some(Outcome::Complete) || bytes != version_b() {
        return fail(
            world,
            Obligation::Bytes,
            rule!("a sample below the deadline missed the live version"),
        );
    }
    mark(world, "a held sample served before its expiry")
}

fn missed_expired(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (outcome, bytes) = fresh_result(world);
    if outcome != Some(Outcome::Missing) || !bytes.is_empty() {
        return fail(
            world,
            Obligation::History,
            rule!("a GET at its expiry sample served the version"),
        );
    }
    mark(world, "a sample at the deadline missed")
}

fn stayed_missing(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if missed_expired(world, now) == 0 {
        return 0;
    }
    mark(world, "the expired version stayed missing")
}

/// I1 for GET: under an owner clock held below the deadline, a GET after
/// the deadline in world time reads the replacement exactly; under a clock
/// held at the deadline, and once the clock follows world time again, a
/// GET misses.
const I1_GET: [Step; 15] = [
    step("fill-replacement", always, fill_b),
    step("publish-expiring", fill_written, publish_expiring),
    step("hold-clock", always, hold_clock_now),
    step("past-deadline-get", past_deadline, fresh_get),
    step("held-read", fresh_decided, served_under_held),
    step("hold-at-deadline", always, hold_clock_deadline),
    step("deadline-get", uploader_idle, fresh_get),
    step("deadline-read", fresh_decided, missed_expired),
    step("unrelated-get", active_get, unrelated_get),
    step("unrelated-read", old_decided, unrelated_read),
    step("release-clock", always, release_clock),
    step("qualified-get", uploader_idle, fresh_get),
    step("qualified-read", fresh_decided, stayed_missing),
    step("samples", always, check_samples),
    JUDGE,
];

const I1_GET_EQUALITY: [Step; 15] = replaced(
    I1_GET,
    "hold-at-deadline",
    step("hold-below-deadline", always, hold_clock_below),
);

const I1_WITNESSES: &[&str] = &[
    "replacement published with a finite expiry",
    "owner clock held below the deadline",
    "a held sample served before its expiry",
    "owner clock held at the deadline",
    "a sample at the deadline missed",
    "owner clock released",
    "the expired version stayed missing",
    "actor samples equal their projections",
    "unrelated work progressed",
];

fn note_sources(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.refs = withheld(world);
    allow(world, version_a());
    mark(world, "upload DATA held by the device")
}

fn note_write(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.wake = Some(world.history.since + super::super::WAIT_US + 1);
    mark(world, "owner write held")
}

fn put_deadline_passed(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    now > world.history.since + super::super::WAIT_US
}

fn deadline_kept(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    judge_deadline(world, outcome)
}

fn deadline_recycled(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    for net in &world.scene.nets {
        net.borrow_mut().release_tx();
    }
    deadline_kept(world, now)
}

fn deadline_no_effect(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_deadline(world, Some(UploadOutcome::NotStarted))
}

/// A control: the client reports publication at its deadline while the
/// owner's write is still held, before any RESULT could have reached it.
fn deadline_published(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_deadline(world, Some(UploadOutcome::Published))
}

/// The source and write are still held at the release, after the unrelated
/// work's polls of the uploading client; then every hold releases.
fn kept_then_release(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let kept = source_kept(&world.scene.clients[0], &version_b());
    if withheld(world) < world.history.refs || !writes_pending(world) || !kept {
        return fail(
            world,
            Obligation::Custody,
            rule!("a deadline recycled sources the device still held"),
        );
    }
    release_everything(world, now)
}

fn source_kept<'m>(
    client: &super::super::super::client::Client<'m, super::super::super::link::LinkEnd<'m>>,
    object: &[u8],
) -> bool {
    client
        .sources()
        .iter()
        .any(|slot| slot.piece().is_some() && slot.bytes() == object)
}

/// Judges the upload's outcome at its deadline, while the owner's write and
/// the NIC's DATA references are still held: no RESULT can have reached the
/// client, so the only outcome the client may hold is `Unknown`.
fn judge_deadline(world: &mut Mixed<'_, '_, '_>, outcome: Option<UploadOutcome>) -> u64 {
    match outcome {
        None => return STAY,
        Some(UploadOutcome::NotStarted | UploadOutcome::Failed(_)) => {
            return fail(
                world,
                Obligation::History,
                rule!("a timed-out upload claimed no effect after its DATA reached the owner"),
            );
        }
        Some(UploadOutcome::Published) => {
            return fail(
                world,
                Obligation::History,
                rule!("a timed-out upload claimed publication before its RESULT"),
            );
        }
        Some(UploadOutcome::Unknown) => {}
    }
    let kept = source_kept(&world.scene.clients[0], &version_b());
    if withheld(world) < world.history.refs || !writes_pending(world) || !kept {
        return fail(
            world,
            Obligation::Custody,
            rule!("a deadline recycled sources the device still held"),
        );
    }
    mark(world, "the client deadline passed with the write held")
}

fn judge_actual(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    world.history.allowed = match outcome {
        Some(UploadOutcome::Published) => vec![version_b()],
        Some(UploadOutcome::Unknown) => {
            let _ = world.scene.clients[0].abandon(id);
            vec![version_a(), version_b()]
        }
        Some(UploadOutcome::Failed(_)) => vec![version_a()],
        _ => {
            return fail(
                world,
                Obligation::History,
                rule!("a timed-out upload claimed no effect after its DATA reached the owner"),
            );
        }
    };
    let _ = world.scene.clients[0].retire(id);
    mark(world, "the upload's actual outcome judged")
}

pub(super) fn actual_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (outcome, bytes) = fresh_result(world);
    judge_exact(world, outcome, &bytes)
}

fn judge_exact(world: &mut Mixed<'_, '_, '_>, outcome: Option<Outcome>, bytes: &[u8]) -> u64 {
    if outcome != Some(Outcome::Complete) || !world.history.allowed.iter().any(|v| v == bytes) {
        return fail(
            world,
            Obligation::Bytes,
            rule!("a GET disagreed with the upload's judged outcome"),
        );
    }
    mark(world, "the GET agreed with the upload's outcome");
    mark(world, "qualified exact read")
}

/// Every `allowed` set `judge_actual` writes holds `version_a()`,
/// `version_b()` or both, so the control's `version_c()` fails `judge_exact`.
fn exact_against_other(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let _ = fresh_result(world);
    judge_exact(world, Some(Outcome::Complete), &version_c())
}

const I1_PUT: [Step; 14] = [
    step("arm", always, arm_nic_writes),
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("source-held", sources_withheld, note_sources),
    step("write-held", write_held, note_write),
    step("deadline-passed", put_deadline_passed, deadline_kept),
    step("unrelated-get", active_get, unrelated_get),
    step("unrelated-read", old_decided, unrelated_read),
    step("resume", always, kept_then_release),
    step("decided", put_decided, judge_actual),
    step("qualified-get", uploader_idle, fresh_get),
    step("qualified-read", fresh_decided, actual_exact),
    JUDGE,
];

const I1_PUT_RECYCLED: [Step; 14] = replaced(
    I1_PUT,
    "deadline-passed",
    step("deadline-recycled", put_deadline_passed, deadline_recycled),
);

const I1_PUT_NO_EFFECT: [Step; 14] = replaced(
    I1_PUT,
    "deadline-passed",
    step(
        "deadline-no-effect",
        put_deadline_passed,
        deadline_no_effect,
    ),
);

const I1_PUT_PUBLISHED: [Step; 14] = replaced(
    I1_PUT,
    "deadline-passed",
    step(
        "deadline-published",
        put_deadline_passed,
        deadline_published,
    ),
);

const I1_PUT_DISAGREED: [Step; 14] = replaced(
    I1_PUT,
    "qualified-read",
    step("qualified-read-other", fresh_decided, exact_against_other),
);

const I1_PUT_WITNESSES: &[&str] = &[
    "upload DATA supplied",
    "upload DATA held by the device",
    "owner write held",
    "the client deadline passed with the write held",
    "the upload's actual outcome judged",
    "qualified exact read",
    "unrelated work progressed",
    "the GET agreed with the upload's outcome",
];

const I1_PUT_PREMISE: &[&str] = &["upload DATA held by the device", "owner write held"];

const BY_DEADLINE: &str = "the deadline decided the upload unknown";
const LINKS_HOLD: &str = "the links still withheld the DATA";
const WRITE_PENDING: &str = "the owner's write was still held";

/// A link withholds the upload's DATA reference: records the references
/// the links withhold.
fn count_sources(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.refs = withheld(world);
    mark(world, "upload DATA held by the device")
}

/// Judges the client's source slots once its deadline decided the upload,
/// while the links withhold the DATA references and the device holds the
/// owner's write. Three premises must form, each read from the links, the
/// device or the client's reported outcome, none of which the client's
/// source table changes: the outcome is `Unknown`, which only the deadline
/// can produce while no RESULT can reach the client; the links withhold no
/// fewer references than before the deadline; and every held write is
/// still pending. A control passes `planted`, the reading of the source
/// slots its judgment takes in place of the client's; the premises are
/// the world's own.
fn judge_kept_past_deadline(world: &mut Mixed<'_, '_, '_>, planted: Option<bool>) -> u64 {
    let id = world.history.put.expect("a PUT");
    let Some(outcome) = world.collect_put(id) else {
        return STAY;
    };
    if premised(world, outcome == UploadOutcome::Unknown, BY_DEADLINE) == 0 {
        return 0;
    }
    let links_hold = withheld(world) >= world.history.refs;
    if premised(world, links_hold, LINKS_HOLD) == 0 {
        return 0;
    }
    let pending = writes_pending(world);
    if premised(world, pending, WRITE_PENDING) == 0 {
        return 0;
    }
    let kept = source_kept(&world.scene.clients[0], &version_b());
    if !planted.unwrap_or(kept) {
        return fail(
            world,
            Obligation::Custody,
            rule!("a deadline recycled sources the device still held"),
        );
    }
    mark(world, "the client deadline passed with the write held")
}

fn kept_past_deadline(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_kept_past_deadline(world, None)
}

/// A control: the client's source slots are read as recycled at the
/// deadline's judgment, as a client that recycles them at its deadline
/// would show.
fn recycled_past_deadline(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_kept_past_deadline(world, Some(false))
}

/// I1 for PUT, judged at the deadline alone and with each premise of the
/// judgment named: the upload's deadline passes with every hold in place,
/// the client's source slots are read, and the holds are then released.
const I1_PUT_KEPT: [Step; 9] = [
    step("arm", always, arm_nic_writes),
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("source-held", sources_withheld, count_sources),
    step("write-held", write_held, note_write),
    step("deadline-passed", put_deadline_passed, kept_past_deadline),
    step("release", always, release_everything),
    JUDGE,
];

/// The control of the judgment at the deadline: the steps of `i1-put-kept`,
/// with the source slots judged as recycled.
const I1_PUT_KEPT_RECYCLED: [Step; 9] = replaced(
    I1_PUT_KEPT,
    "deadline-passed",
    step(
        "deadline-judged-recycled",
        put_deadline_passed,
        recycled_past_deadline,
    ),
);

/// The marks the deadline's step holds before it judges the source slots.
const I1_PUT_KEPT_PREMISE: &[&str] = &[BY_DEADLINE, LINKS_HOLD, WRITE_PENDING];

/// The same upload, held the same way, with the holds released before the
/// deadline: the upload publishes.
const I1_PUT_RELEASED: [Step; 9] = [
    step("arm", always, arm_nic_writes),
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("source-held", sources_withheld, count_sources),
    step("write-held", write_held, mark_write_held),
    step("release", always, release_everything),
    step("put-result", put_decided, put_published),
    JUDGE,
];

const I1_PUT_KEPT_WITNESSES: &[&str] = &[
    "upload DATA supplied",
    "upload DATA held by the device",
    "owner write held",
    BY_DEADLINE,
    LINKS_HOLD,
    WRITE_PENDING,
    "the client deadline passed with the write held",
    "holds released",
];

const I1_PUT_RELEASED_WITNESSES: &[&str] = &[
    "upload DATA supplied",
    "upload DATA held by the device",
    "owner write held",
    "holds released",
    "upload published",
];

pub(super) const CLIENT: usize = 0;
const OWNER_SIDE: usize = 1;

pub(super) fn set_rules(world: &mut Mixed<'_, '_, '_>, rules: Vec<Rule>) {
    let taps = [rules.len()];
    let chain = Chain::new(rules, &taps, &MANIFEST).expect("a bounded chain");
    world.scene.nets[0].borrow_mut().set_rules(chain);
}

pub(super) fn clear_rules(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.results += captured(world, Kind::PutResult, false);
    let tap = Chain::new(Vec::new(), &[0], &MANIFEST).expect("a bounded chain");
    world.scene.nets[0].borrow_mut().set_rules(tap);
    mark(world, "the link's rules cleared")
}

pub(super) fn captured(world: &Mixed<'_, '_, '_>, kind: Kind, dropped: bool) -> usize {
    world.scene.nets[0]
        .borrow()
        .rules()
        .captures()
        .iter()
        .filter(|capture| capture.kind == Some(kind) && capture.decision.drop.is_some() == dropped)
        .count()
}

fn drop_final_data(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let last = fragments() - 1;
    let selector = Selector::All(vec![
        Selector::Kind(Kind::Data),
        Selector::Toward(CLIENT),
        Selector::Fragments { first: last, last },
    ]);
    set_rules(world, vec![Rule::new(selector, Effect::Drop).window(0, 1)]);
    mark(world, "the final DATA drop armed")
}

/// A control: every final DATA toward the client is dropped, so the GET
/// can never complete.
fn drop_every_final_data(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let last = fragments() - 1;
    let selector = Selector::All(vec![
        Selector::Kind(Kind::Data),
        Selector::Toward(CLIENT),
        Selector::Fragments { first: last, last },
    ]);
    set_rules(world, vec![Rule::new(selector, Effect::Drop)]);
    mark(world, "the final DATA drop armed")
}

pub(super) fn drop_complete(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let selector = Selector::All(vec![
        Selector::Kind(Kind::Complete),
        Selector::Toward(CLIENT),
    ]);
    set_rules(world, vec![Rule::new(selector, Effect::Drop).window(0, 1)]);
    mark(world, "the COMPLETE drop armed")
}

/// The GET after the one dropped final frame completes with the object's
/// exact bytes: the loss is recovered, never surfaced as a failure or a
/// prefix.
pub(super) fn long_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (outcome, bytes) = fresh_result(world);
    if outcome != Some(Outcome::Complete) {
        return fail(
            world,
            Obligation::Bytes,
            rule!("a GET after a lost final frame ended without the object"),
        );
    }
    if bytes != long_b() {
        return fail(
            world,
            Obligation::Bytes,
            rule!("a GET after a lost final frame reported bytes other than the object's"),
        );
    }
    mark(world, "the GET after the loss ended exactly")
}

fn lost(world: &mut Mixed<'_, '_, '_>, kind: Kind, witness: &'static str) -> u64 {
    if captured(world, kind, true) == 0 {
        return 1;
    }
    mark(world, witness)
}

fn data_lost(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    lost(world, Kind::Data, "the final DATA was lost")
}

fn complete_lost(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    lost(world, Kind::Complete, "the COMPLETE was lost")
}

fn publish_long(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    allow(world, long_b());
    publish_fill(world, now)
}

const I3_GET_DATA: [Step; 11] = [
    step("fill-long", always, fill_long),
    step("publish-long", fill_written, publish_long),
    step("release-lease", always, release_reads),
    step("arm-drop", always, drop_final_data),
    step("lossy-get", active_put, fresh_get),
    step("peer-get", active_get, unrelated_get),
    step("lossy-read", fresh_decided, long_exact),
    step("lost", always, data_lost),
    step("peer-read", old_decided, unrelated_read),
    step("clear", always, clear_rules),
    JUDGE,
];

const I3_GET_COMPLETE: [Step; 11] = replaced(
    replaced(
        I3_GET_DATA,
        "arm-drop",
        step("arm-drop", always, drop_complete),
    ),
    "lost",
    step("lost", always, complete_lost),
);

const I3_GET_DATA_NEVER_RESENT: [Step; 11] = replaced(
    I3_GET_DATA,
    "arm-drop",
    step("arm-drop", always, drop_every_final_data),
);

const I3_DATA_WITNESSES: &[&str] = &[
    "the final DATA drop armed",
    "the GET after the loss ended exactly",
    "the final DATA was lost",
    "unrelated work progressed",
];

const I3_COMPLETE_WITNESSES: &[&str] = &[
    "the COMPLETE drop armed",
    "the GET after the loss ended exactly",
    "the COMPLETE was lost",
    "unrelated work progressed",
];

pub(super) fn prepare_len(world: &mut Mixed<'_, '_, '_>, body: usize) -> u64 {
    let id = world.history.put.expect("a PUT");
    match world.scene.clients[0].prepare(id, 0, body as u32, super::super::TTL_MS) {
        Ok(()) => mark(world, "upload prepared"),
        Err(_) => STAY,
    }
}

pub(super) fn long_prepare(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    prepare_len(world, LONG_B_LEN)
}

pub(super) fn long_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    begin_fragmented(world, long_b(), now)
}

/// Begins the upload of `object`, which its supply step sends fragment by
/// fragment.
pub(super) fn begin_fragmented(world: &mut Mixed<'_, '_, '_>, object: Vec<u8>, now: u64) -> u64 {
    world.history.fragment = 0;
    world.history.allowed = vec![version_a(), object.clone()];
    world.history.deadline = now + super::super::WAIT_US + RETENTION_US;
    world.history.wake = Some(world.history.deadline + 1);
    put_begin_with(world, CacheVersion(0), object, LABEL_B, now)
}

/// Microseconds the owner keeps a finished upload's result past the later
/// of its deadline and its end.
pub(super) const RETENTION_US: u64 = super::super::OWNER.serve.linger_us;

pub(super) fn past_retention(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    now > world.history.deadline
}

pub(super) fn delay_results(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let result = Selector::All(vec![
        Selector::Kind(Kind::PutResult),
        Selector::Toward(CLIENT),
    ]);
    let turns = super::super::WAIT_US / super::super::LINK_TURN_US;
    set_rules(world, vec![Rule::new(result, Effect::Delay(turns))]);
    mark(world, "a RESULT delay armed")
}

pub(super) fn went_unknown(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .put
        .is_some_and(|id| world.scene.clients[0].put_outcome(id) == Some(UploadOutcome::Unknown))
}

pub(super) fn mark_unknown(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.results_received = world.scene.clients[0].put_results();
    mark(world, "the upload went unknown before its RESULT arrived")
}

/// The delayed RESULT has reached the client: its uploads accepted a RESULT
/// frame after the upload went unknown.
pub(super) fn result_received(world: &Mixed<'_, '_, '_>) -> bool {
    world.scene.clients[0].put_results() > world.history.results_received
}

pub(super) fn resolved_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    result_received(world) || past_retention(world, now)
}

fn resolved(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    judge_resolved(world, outcome)
}

fn left_unknown(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_resolved(world, Some(UploadOutcome::Unknown))
}

/// A control: the client reports publication on a timer before the
/// delayed RESULT reaches it.
fn resolved_early(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_resolved(world, Some(UploadOutcome::Published))
}

pub(super) fn judge_resolved(world: &mut Mixed<'_, '_, '_>, outcome: Option<UploadOutcome>) -> u64 {
    if !result_received(world) {
        return fail(
            world,
            Obligation::History,
            rule!("an upload resolved its unknown outcome before its RESULT was received"),
        );
    }
    if outcome != Some(UploadOutcome::Published) {
        return fail(
            world,
            Obligation::History,
            rule!("a delayed matching RESULT left the unknown upload unresolved"),
        );
    }
    world.history.allowed = vec![long_b()];
    mark(
        world,
        "a later matching RESULT resolved the unknown outcome",
    )
}

const STALE_ACK_ARMED: &str = "a fragment drop and a RESULT delay armed";
const STALE_ACK_DELAYED: &str = "the link delayed the first ACK of base 1 toward the client";
const STALE_ACK_PROMPT: &str =
    "the link carried the first ACK of base 1 toward the client without delay";
const STALE_ACK_LOWER: &str =
    "the first ACK of base 1 carried a base and a grant below the complete receipt's";
const STALE_ACK_AHEAD: &str =
    "the client's receipt named every fragment before the first ACK of base 1 reached it";
const STALE_ACK_BEHIND: &str =
    "the client's receipt named every fragment after the first ACK of base 1 reached it";
const STALE_ACK_UNDECIDED: &str =
    "the upload was undecided after the first ACK of base 1 reached the client";
const STALE_ACK_KEPT: &str = "the client's receipt stayed at or above the one read earlier";

/// The fragment `lost_middle` drops once, which the owner's first ACK
/// names as its receipt base.
const STALE_ACK_LOST: u32 = 1;

/// Link turns the link holds the first ACK of base 1: twice the upload's
/// retry of 3,000 us.
const STALE_ACK_DELAY_TURNS: u64 = 60;
/// Link turns both histories hold every PUT RESULT, so the upload is
/// undecided while the ACKs cross.
const STALE_ACK_RESULT_DELAY_TURNS: u64 = 300;

/// Drops the first send of the lost fragment and delays every PUT RESULT
/// toward the client; with `delay_ack`, also delays the first PUT ACK of
/// base 1 toward the client.
fn stale_ack_arm(world: &mut Mixed<'_, '_, '_>, delay_ack: bool) -> u64 {
    let results = Selector::All(vec![
        Selector::Kind(Kind::PutResult),
        Selector::Toward(CLIENT),
    ]);
    let mut rules = vec![
        lost_middle(),
        Rule::new(results, Effect::Delay(STALE_ACK_RESULT_DELAY_TURNS)),
    ];
    if delay_ack {
        let first_ack = Selector::All(vec![
            Selector::Kind(Kind::PutAck),
            Selector::Toward(CLIENT),
            Selector::Fragments {
                first: STALE_ACK_LOST,
                last: STALE_ACK_LOST,
            },
        ]);
        rules.push(Rule::new(first_ack, Effect::Delay(STALE_ACK_DELAY_TURNS)).window(0, 1));
    }
    set_rules(world, rules);
    mark(world, STALE_ACK_ARMED)
}

/// The fault: the first ACK of base 1 is delayed past the retry's ACK.
fn stale_ack_arm_delayed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    stale_ack_arm(world, true)
}

/// The history without the fault: no ACK is delayed.
fn stale_ack_arm_prompt(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    stale_ack_arm(world, false)
}

/// The link's capture of the first PUT ACK of base 1 it carried toward the
/// client, or `None` while it carried none.
fn stale_ack_first(world: &Mixed<'_, '_, '_>) -> Option<Capture> {
    let net = world.scene.nets[0].borrow();
    net.rules()
        .captures()
        .iter()
        .filter(|capture| {
            capture.kind == Some(Kind::PutAck)
                && capture.toward == CLIENT
                && capture.index == Some(STALE_ACK_LOST)
                && capture.decision.drop.is_none()
        })
        .min_by_key(|capture| capture.ordinal)
        .copied()
}

fn stale_ack_first_carried(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    stale_ack_first(world).is_some()
}

/// Whether the client's end took the datagram of the first ACK of base 1
/// whole, by the link's delivery log: the log gains the entry in the
/// client poll that receives the datagram. A delivery the log left out
/// reads as not taken, so no step passes on it.
fn stale_ack_reached(world: &Mixed<'_, '_, '_>) -> bool {
    let Some(first) = stale_ack_first(world) else {
        return false;
    };
    let net = world.scene.nets[0].borrow();
    net.deliveries().0.iter().any(|delivery| {
        delivery.toward == CLIENT
            && delivery.ordinal == first.ordinal
            && delivery.landed == Landed::Delivered
    })
}

/// The first ACK of base 1 is on the link, delayed.
fn stale_ack_delayed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let delayed = stale_ack_first(world).is_some_and(|first| first.decision.delay.is_some());
    premised(world, delayed, STALE_ACK_DELAYED)
}

/// The first ACK of base 1 is on the link with no delay.
fn stale_ack_prompt(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let prompt = stale_ack_first(world).is_some_and(|first| first.decision.delay.is_none());
    premised(world, prompt, STALE_ACK_PROMPT)
}

/// The receipt base and grant the client holds for the upload.
fn stale_ack_receipt(world: &Mixed<'_, '_, '_>) -> Option<(u32, u32)> {
    world
        .history
        .put
        .and_then(|id| world.scene.clients[0].put_receipt(id))
        .map(|(_, base, grant)| (base, grant))
}

/// Begins the upload of the six-fragment object on the armed rule chain,
/// and has the run reach the first microsecond past the upload's deadline
/// and the owner's retention.
fn stale_ack_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.deadline = now + super::super::WAIT_US + RETENTION_US;
    world.history.wake = Some(world.history.deadline + 1);
    many_begin_untapped(world, now)
}

/// The client holds fewer supplied fragments above its receipt base than
/// it has source slots, so the next supply finds a slot. A supply step
/// that is ready while every slot is full keeps the world's time from
/// reaching the upload's retry.
fn stale_ack_supply_ready(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    let base = stale_ack_receipt(world).map_or(0, |(base, _)| base);
    let slots = world.scene.clients[0].sources().len() as u32;
    world.history.fragment < base + slots
}

/// The client holds the owner's receipt of every fragment.
fn stale_ack_receipt_complete(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    let count = (MANY_FRAGMENTS_LEN as u32).div_ceil(FRAGMENT_LEN);
    stale_ack_receipt(world).is_some_and(|(base, _)| base >= count)
}

/// Reads the complete receipt, and reports whether the first ACK of base 1
/// carried a base and a grant below it: an arrival of that ACK behind the
/// receipt then lowers both where a client takes them as sent.
fn stale_ack_read(world: &mut Mixed<'_, '_, '_>) -> bool {
    let (base, grant) = stale_ack_receipt(world).expect("the guard read a receipt");
    world.history.receipt = (base, grant);
    let lower = STALE_ACK_LOST < base
        && stale_ack_first(world)
            .and_then(|first| first.grant)
            .is_some_and(|sent| sent < grant);
    premised(world, lower, STALE_ACK_LOWER) != 0
}

/// Reads the complete receipt of the history whose first ACK of base 1 is
/// delayed. The client must hold it while that ACK has not reached it.
fn stale_ack_read_ahead(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if !stale_ack_read(world) {
        return 0;
    }
    let ahead = !stale_ack_reached(world);
    premised(world, ahead, STALE_ACK_AHEAD)
}

/// Reads the complete receipt of the history with no ACK delayed, in which
/// the first ACK of base 1 reached the client before its receipt named
/// every fragment.
fn stale_ack_read_behind(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if !stale_ack_read(world) {
        return 0;
    }
    let behind = stale_ack_reached(world);
    premised(world, behind, STALE_ACK_BEHIND)
}

/// The client's receipt lies below the one read earlier in its base or its
/// grant.
fn stale_ack_regressed(world: &Mixed<'_, '_, '_>) -> bool {
    let (base, grant) = world.history.receipt;
    stale_ack_receipt(world)
        .is_some_and(|(now_base, now_grant)| now_base < base || now_grant < grant)
}

/// The receipt regressed, or a client poll took the first ACK of base 1.
fn stale_ack_arrived(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    stale_ack_regressed(world) || stale_ack_reached(world)
}

/// After the first ACK of base 1 reached the client, the receipt the
/// client holds is not below the one read earlier.
fn stale_ack_receipt_kept(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if stale_ack_regressed(world) {
        return fail(
            world,
            Obligation::Resources,
            rule!("the attempt's receipt base or grant regressed"),
        );
    }
    let id = world.history.put.expect("a PUT");
    let undecided =
        world.scene.clients[0].put_outcome(id).is_none() && stale_ack_receipt(world).is_some();
    if premised(world, undecided, STALE_ACK_UNDECIDED) == 0 {
        return 0;
    }
    mark(world, STALE_ACK_KEPT)
}

/// The control judges the client's receipt against one whose base lies one
/// above the receipt read earlier, as a late ACK that lowered the base
/// would leave it.
fn stale_ack_judged_regressed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.receipt.0 += 1;
    stale_ack_receipt_kept(world, now)
}

/// The control judges the client's receipt against one whose grant lies
/// one above the receipt read earlier and whose base is the one read, as a
/// late ACK that lowered the grant alone would leave it. The base clause
/// of the comparison holds, so the violation comes through the grant
/// clause.
fn stale_ack_judged_grant_regressed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.receipt.1 += 1;
    stale_ack_receipt_kept(world, now)
}

/// Marks a published upload once the delayed RESULT decided it; any other
/// end leaves the publication unmarked, which the last step reports as an
/// unsuccessful run. A receipt that regressed on the way is the rule here
/// as well.
fn stale_ack_result(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if stale_ack_regressed(world) {
        return fail(
            world,
            Obligation::Resources,
            rule!("the attempt's receipt base or grant regressed"),
        );
    }
    let id = world.history.put.expect("a PUT");
    if world.collect_put(id) != Some(UploadOutcome::Published) {
        return 1;
    }
    mark(world, "upload published")
}

const UNTIL_RESULT_UNDELAYED: &str = "no RESULT delay armed";
const UNTIL_RESULT_FIRST: &str = "the upload published on its first RESULT";

/// The history without the delay: the link carries every PUT RESULT in its
/// turn.
fn until_result_no_delay(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, UNTIL_RESULT_UNDELAYED)
}

/// Begins the upload, notes the RESULT frames the client's uploads have
/// accepted so far and wakes the run once the owner's retention of the
/// upload's result has passed.
fn until_result_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let begun = put_begin(world, now);
    if begun == STAY {
        return STAY;
    }
    world.history.results_received = world.scene.clients[0].put_results();
    world.history.deadline = now + super::super::WAIT_US + RETENTION_US;
    world.history.wake = Some(world.history.deadline + 1);
    begun
}

/// The premise: the upload ended `Unknown` and no RESULT has been accepted
/// since it began.
fn until_result_unknown(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let formed = went_unknown(world, now) && !result_received(world);
    premised(
        world,
        formed,
        "the upload went unknown before its RESULT arrived",
    )
}

/// The upload left `Unknown`, a RESULT was accepted since the upload began,
/// or the owner's retention of the result has passed.
fn until_result_settled(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    !went_unknown(world, now) || result_received(world) || past_retention(world, now)
}

/// Judges the upload that went `Unknown` at the first of the three ends
/// [`until_result_settled`] names.
fn until_result_resolved(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    let errors = put_errors_sent(world);
    until_result_judge(world, outcome, errors)
}

/// A control: the judgment is handed `Published` once the upload went
/// `Unknown`, before a RESULT is accepted.
fn until_result_resolved_early(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let errors = put_errors_sent(world);
    until_result_judge(world, Some(UploadOutcome::Published), errors)
}

/// A control: the judgment is handed `Failed` once the upload went
/// `Unknown`, before the owner sent a RESULT the client accepted or a PUT
/// ERROR.
fn until_result_resolved_failed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let errors = put_errors_sent(world);
    let planted = Some(UploadOutcome::Failed(Status::DeviceError));
    until_result_judge(world, planted, errors)
}

/// The judgment of an upload that went `Unknown`, given its `outcome` and
/// the PUT ERRORs the owner sent the client, `errors`. A RESULT alone
/// publishes, so `Published` with no RESULT accepted since the upload
/// began is the rule. A RESULT or a PUT ERROR settles the upload, so any
/// other decided outcome than `Unknown` is the rule when no RESULT was
/// accepted and the owner sent no PUT ERROR. The witness is that a RESULT
/// was accepted and the upload is `Published`.
fn until_result_judge(
    world: &mut Mixed<'_, '_, '_>,
    outcome: Option<UploadOutcome>,
    errors: usize,
) -> u64 {
    let received = result_received(world);
    let answered = match outcome {
        None | Some(UploadOutcome::Unknown) => true,
        Some(UploadOutcome::Published) => received,
        Some(UploadOutcome::Failed(_) | UploadOutcome::NotStarted) => received || errors > 0,
    };
    if !answered {
        return fail(
            world,
            Obligation::History,
            rule!("an upload resolved its unknown outcome before its RESULT was received"),
        );
    }
    let formed = received && outcome == Some(UploadOutcome::Published);
    let witness = "a later matching RESULT resolved the unknown outcome";
    if premised(world, formed, witness) == 0 {
        return 0;
    }
    let id = world.history.put.expect("a PUT");
    let _ = world.scene.clients[0].retire(id);
    mark(world, "upload published")
}

/// The undelayed history's end: the upload is `Published` and its client
/// accepted exactly one RESULT.
fn until_result_first(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let accepted = world.scene.clients[0].put_results() - world.history.results_received;
    let outcome = world.collect_put(id);
    let formed = accepted == 1 && outcome == Some(UploadOutcome::Published);
    if premised(world, formed, UNTIL_RESULT_FIRST) == 0 {
        return 0;
    }
    let _ = world.scene.clients[0].retire(id);
    mark(world, "upload published")
}

/// The control judges the decided upload's receipt against one whose base
/// lies one above the receipt read earlier. The check at the late ACK's
/// arrival has passed by then, so the violation comes through the check
/// at the upload's result.
fn stale_ack_result_judged_regressed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.receipt.0 += 1;
    stale_ack_result(world, now)
}

pub(super) fn long_supply(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let object = long_b();
    supply_below(world, &object, (object.len() as u32).div_ceil(FRAGMENT_LEN))
}

/// Supplies the fragments of `object` below `end` the client has yet to
/// take, in order, and stays at the first one it refuses.
pub(super) fn supply_below(world: &mut Mixed<'_, '_, '_>, object: &[u8], end: u32) -> u64 {
    let id = world.history.put.expect("a PUT");
    while world.history.fragment < end {
        let at = (world.history.fragment * FRAGMENT_LEN) as usize;
        let stop = object.len().min(at + FRAGMENT_LEN as usize);
        if world.scene.clients[0]
            .supply(id, world.history.fragment, &object[at..stop])
            .is_err()
        {
            return STAY;
        }
        world.history.fragment += 1;
    }
    mark(world, "upload DATA supplied")
}

pub(super) const ENDED_PUBLISHED: &str = "the upload ended published";

/// Collects the decided upload's outcome and lets the upload go, so the
/// uploading client is idle. The publication is a premise of the steps that
/// follow: any other outcome ends the run unsuccessful under its witness.
pub(super) fn ended_published(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    let _ = world.scene.clients[0].abandon(id);
    let _ = world.scene.clients[0].retire(id);
    premised(
        world,
        outcome == Some(UploadOutcome::Published),
        ENDED_PUBLISHED,
    )
}

fn lost_middle() -> Rule {
    let lost = Selector::All(vec![
        Selector::Kind(Kind::PutData),
        Selector::Toward(OWNER_SIDE),
        Selector::Fragments { first: 1, last: 1 },
    ]);
    Rule::new(lost, Effect::Drop).window(0, 1)
}

fn drop_middle_fragment(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    set_rules(world, vec![lost_middle()]);
    mark(world, "a fragment drop armed")
}

pub(super) fn duplicate_fragments(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let data = Selector::All(vec![
        Selector::Kind(Kind::PutData),
        Selector::Toward(OWNER_SIDE),
    ]);
    set_rules(
        world,
        vec![lost_middle(), Rule::new(data, Effect::Duplicate)],
    );
    mark(world, "a fragment drop armed");
    mark(world, "every fragment duplicated")
}

fn drop_results(world: &mut Mixed<'_, '_, '_>, take: u32) -> u64 {
    let result = Selector::All(vec![
        Selector::Kind(Kind::PutResult),
        Selector::Toward(CLIENT),
    ]);
    set_rules(world, vec![Rule::new(result, Effect::Drop).window(0, take)]);
    mark(world, "a RESULT drop armed")
}

pub(super) fn drop_one_result(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    drop_results(world, 1)
}

pub(super) fn drop_every_result(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    drop_results(world, u32::MAX)
}

fn fragment_dropped(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    captured(world, Kind::PutData, true) > 0
}

pub(crate) const LOST_SOURCE_RELEASED: &str =
    "a lost fragment's source was released before its receipt";

/// The premise of the custody judgment on a lost fragment: a turn saw its
/// source held.
const LOST_SOURCE_SEEN: &str = "the lost fragment's source was seen held";

/// A lost fragment retains its source bytes for resends until the cumulative
/// receipt covers it. The witness needs an observed hold: a turn before the
/// receipt that saw the source held, or a source still held after it. A first
/// turn after the release observes no hold and cannot tell a source freed
/// behind its receipt from one freed ahead of it, so the premise is unformed:
/// the step notes that and advances unmarked, and `lost_source_seen` ends
/// the run under the premise's name behind the history's other judgments.
fn lost_source_held(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let object = long_b();
    let at = FRAGMENT_LEN as usize;
    let lost = &object[at..object.len().min(2 * at)];
    let held = source_kept(&world.scene.clients[0], lost);
    if receipt_base(world) >= 2 {
        if !held && !world.history.lost_held {
            world.history.lost_unseen = true;
            return 1;
        }
        return mark(world, "the lost fragment's source stayed held");
    }
    if !held {
        return fail(world, Obligation::Custody, rule!(LOST_SOURCE_RELEASED));
    }
    world.history.lost_held = true;
    STAY
}

/// Ends a run in which no turn saw the lost fragment's source held
/// unsuccessful under that premise. The step stands behind the history's
/// other judgments, so a violation of one of them is recorded first. A run
/// with an observed hold, and a history whose script replaces `lost-held`,
/// passes it as a removed step.
fn lost_source_seen(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if world.history.lost_unseen {
        world.first.record(Failure::Unsuccessful(LOST_SOURCE_SEEN));
        return 0;
    }
    1
}

fn mark_hole(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    lost(world, Kind::PutData, "a fragment was lost before its ACK")
}

const RECEIPT_AT_HOLE: &str = "the receipt base stood at the lost fragment";

/// Copies of the middle fragment the link drops before `sources_judged`
/// lifts the rule: the first send, the resend the hole's receipt makes due,
/// and one resend of the retry timer.
const RESENDS: usize = 3;

/// Drops every PUT DATA of the middle fragment toward the owner until a step
/// replaces the chain, so the upload's receipt stalls at base 1.
fn drop_every_middle_fragment(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let lost = Selector::All(vec![
        Selector::Kind(Kind::PutData),
        Selector::Toward(OWNER_SIDE),
        Selector::Fragments { first: 1, last: 1 },
    ]);
    set_rules(world, vec![Rule::new(lost, Effect::Drop)]);
    mark(world, "a fragment drop armed")
}

/// The first fragment at or above `base` whose bytes no source slot of the
/// uploading client holds.
fn first_released(world: &Mixed<'_, '_, '_>, base: u32) -> Option<u32> {
    let object = long_b();
    (base..fragments()).find(|&index| {
        !source_kept(
            &world.scene.clients[0],
            fragment_of(&object, index as usize),
        )
    })
}

/// Whether the upload is still undecided with the drop armed and its
/// receipt at the lost fragment: the state `sources_judged` waits in.
fn stalled_at_hole(world: &Mixed<'_, '_, '_>) -> bool {
    let undecided = world
        .history
        .put
        .is_some_and(|id| world.scene.clients[0].put_outcome(id).is_none());
    undecided && world.history.marks.contains(&"a fragment drop armed") && receipt_base(world) == 1
}

/// The client holds a receipt that some fragment's retention could end by,
/// and `sources_judged` has what it judges: at the hole, a fragment with no
/// slot or `RESENDS` dropped copies, which only a client that still holds
/// the source can send; elsewhere, the receipt. A slot whose retention ended
/// while the NIC still reads its buffer parks and is freed by a later tick,
/// so one read at the receipt could see a parked slot as held; the wait is
/// in the step's readiness, so the run spends no turn on it.
fn sources_judgeable(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    let base = receipt_base(world);
    base >= 1
        && (!stalled_at_hole(world)
            || first_released(world, base).is_some()
            || captured(world, Kind::PutData, true) >= RESENDS)
}

/// Judges the client's source slots against its receipt base. An undecided
/// upload must hold the bytes of every fragment at or above the base; a
/// decision ends every retention and a base past the last fragment leaves
/// none to judge, so either advances unmarked. With the drop armed and the
/// receipt at the lost fragment, the step runs after the link dropped
/// `RESENDS` copies of it and lifts the drop. A control passes `planted`,
/// the reading of the source slots its judgment takes in place of the
/// client's; the receipt, the decision and the marks are the world's own.
fn judge_sources(world: &mut Mixed<'_, '_, '_>, now: u64, planted: Option<bool>) -> u64 {
    let id = world.history.put.expect("a PUT");
    let decided = world.scene.clients[0].put_outcome(id).is_some();
    let base = receipt_base(world);
    let armed = world.history.marks.contains(&"a fragment drop armed");
    if decided || base >= fragments() || (armed && base != 1) {
        return 1;
    }
    if armed {
        mark(world, RECEIPT_AT_HOLE);
    }
    let released = first_released(world, base).is_some();
    if planted.unwrap_or(released) {
        return fail(
            world,
            Obligation::Custody,
            rule!("retransmission retention ended before the receipt base passed its fragment"),
        );
    }
    if !armed {
        return 1;
    }
    mark(world, "the lost fragment's source stayed held");
    clear_rules(world, now)
}

fn sources_judged(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_sources(world, now, None)
}

/// A control: a fragment at or above the receipt base is read as held by
/// no source slot, as a client whose retention ended before the base
/// passed the fragment would show.
fn sources_judged_released(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_sources(world, now, Some(true))
}

/// Collects the upload's outcome. Publication is credited only once a
/// RESULT reached the client; any other outcome leaves the publication
/// unmarked, which the judging step ends unsuccessful. A control passes
/// `planted`, the count of RESULT frames its judgment takes in place of the
/// client's.
fn judge_publication(world: &mut Mixed<'_, '_, '_>, planted: Option<u64>) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    let received = planted.unwrap_or(world.scene.clients[0].put_results());
    match outcome {
        Some(UploadOutcome::Published) if received == 0 => fail(
            world,
            Obligation::History,
            rule!("an upload claimed publication without a delivered RESULT"),
        ),
        Some(UploadOutcome::Published) => {
            world.history.allowed = vec![long_b()];
            mark(world, "upload published")
        }
        _ => 1,
    }
}

fn publication_judged(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_publication(world, None)
}

/// A control: the client is read as having received no RESULT when the
/// upload's outcome is collected, as a client that claims publication
/// before a RESULT reaches it would show.
fn publication_judged_unreceived(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_publication(world, Some(0))
}

/// Judges the upload's outcome against the RESULT frames its client
/// received, so publication is credited only once a RESULT reached the
/// client, not once the owner sent one.
fn judge_result(world: &mut Mixed<'_, '_, '_>, outcome: Option<UploadOutcome>) -> u64 {
    let received = world.scene.clients[0].put_results();
    let dropped = captured(world, Kind::PutResult, true);
    match outcome {
        Some(UploadOutcome::Published) if received == 0 => fail(
            world,
            Obligation::History,
            rule!("an upload claimed publication without a delivered RESULT"),
        ),
        Some(UploadOutcome::Published) => {
            if dropped > 0 {
                mark(world, "a retained RESULT replayed after a lost one");
            }
            world.history.allowed = vec![long_b()];
            mark(world, "upload published")
        }
        Some(UploadOutcome::Unknown) => {
            world.history.allowed = vec![version_a(), long_b()];
            mark(world, "the upload went unknown before its RESULT arrived")
        }
        _ => fail(
            world,
            Obligation::History,
            rule!("a lost RESULT ended the upload as a failure"),
        ),
    }
}

pub(super) fn result_judged(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    judge_result(world, outcome)
}

pub(super) fn later_outcome(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    judge_later(world, outcome)
}

fn later_invented(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_later(world, Some(UploadOutcome::Published))
}

/// If `world.plan.premise` lists `upload published` and the mark is missing,
/// `fail` records `Failure::Unsuccessful` for the first missing premise.
/// After the mark the upload's outcome is known, so the `Unknown` handed to
/// `judge_later` is a regression from a known outcome.
fn later_regressed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if !world.history.marks.contains(&"upload published") {
        return fail(
            world,
            Obligation::History,
            rule!("a known upload outcome regressed"),
        );
    }
    judge_later(world, Some(UploadOutcome::Unknown))
}

fn judge_later(world: &mut Mixed<'_, '_, '_>, outcome: Option<UploadOutcome>) -> u64 {
    let id = world.history.put.expect("a PUT");
    if outcome == Some(UploadOutcome::Unknown) {
        mark(world, "the upload stayed unknown after its RESULT evidence");
    }
    let _ = world.scene.clients[0].abandon(id);
    let _ = world.scene.clients[0].retire(id);
    let delivered = world.history.results + captured(world, Kind::PutResult, false);
    let earlier = world.history.allowed.len() == 1;
    if outcome == Some(UploadOutcome::Published) && delivered == 0 {
        return fail(
            world,
            Obligation::History,
            rule!("an upload resolved its unknown outcome without a matching RESULT"),
        );
    }
    if earlier && outcome != Some(UploadOutcome::Published) {
        return fail(
            world,
            Obligation::History,
            rule!("a known upload outcome regressed"),
        );
    }
    mark(world, "the upload's outcome stayed consistent")
}

fn result_as_published(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_result(world, Some(UploadOutcome::Published))
}

fn result_as_failed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_result(world, Some(UploadOutcome::Failed(Status::DeviceError)))
}

pub(super) fn receipt_base(world: &Mixed<'_, '_, '_>) -> u32 {
    world
        .history
        .put
        .and_then(|id| world.scene.clients[0].put_receipt(id))
        .map_or(0, |(_, base, _)| base)
}

fn fragments() -> u32 {
    (LONG_B_LEN as u32).div_ceil(FRAGMENT_LEN)
}

fn credit_bounded(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_credit(world, |ack| ack.base)
}

/// One PUT ACK the owner sent toward the client, beside the PUT DATA the
/// link had carried toward the owner before it.
pub(super) struct Acked {
    /// The cumulative receipt base the ACK carried.
    pub(super) base: u32,
    /// The cumulative grant the ACK carried.
    pub(super) grant: u32,
    /// The contiguous PUT DATA fragment prefix carried before the ACK, which
    /// bounds a correct owner's receipt base.
    pub(super) prefix: u32,
    pub(super) copies: u32,
    /// The upload's fragment count.
    pub(super) count: u32,
}

/// The ACKs of the upload of `LONG_B` in link order.
fn acks(world: &Mixed<'_, '_, '_>) -> Vec<Acked> {
    acks_of(world, fragments())
}

/// The ACKs of an upload of `count` fragments in link order.
pub(super) fn acks_of(world: &Mixed<'_, '_, '_>, count: u32) -> Vec<Acked> {
    let net = world.scene.nets[0].borrow();
    let mut captures: Vec<_> = net.rules().captures().to_vec();
    captures.sort_by_key(|capture| capture.ordinal);
    let mut carried = vec![false; count as usize];
    let mut copies = 0;
    let mut acks = Vec::new();
    for capture in &captures {
        match capture.kind {
            Some(Kind::PutData)
                if capture.toward == OWNER_SIDE && capture.decision.drop.is_none() =>
            {
                if let Some(seen) = capture
                    .index
                    .and_then(|index| carried.get_mut(index as usize))
                {
                    *seen = true;
                }
                copies += 1 + u32::from(capture.decision.duplicate);
            }
            Some(Kind::PutAck) if capture.toward == CLIENT => {
                let prefix = carried.iter().position(|seen| !seen);
                acks.push(Acked {
                    base: capture.index.unwrap_or(0),
                    grant: capture.grant.unwrap_or(0),
                    prefix: prefix.map_or(count, |at| at as u32),
                    copies,
                    count,
                });
            }
            _ => {}
        }
    }
    acks
}

/// A control: the receipt an owner that credits every carried copy as a
/// new fragment would acknowledge.
fn credit_counted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_credit(world, copies_counted)
}

/// The receipt of such an owner at `ack`: every copy the link had carried
/// before it, up to the fragment count.
fn copies_counted(ack: &Acked) -> u32 {
    ack.copies.min(ack.count)
}

/// Some ACK carries credit no carried fragment gave it: a receipt, as
/// `receipt` reads it, above the contiguous prefix the link had carried
/// before the ACK, or a grant above that prefix plus the owner's window,
/// capped at the fragment count. While the object has no more fragments
/// than the owner's window, as `LONG_B` has, that cap is the fragment count
/// at every prefix, and the frame parser refuses a PUT ACK whose grant is
/// above its count: only the receipt can break the bound. An upload of more
/// fragments than the window, as in `histories/window_grants.rs`, can break
/// it with a grant.
pub(super) fn credit_exceeded(acks: &[Acked], receipt: fn(&Acked) -> u32) -> bool {
    let window = super::super::OWNER.caps.window;
    acks.iter()
        .any(|ack| receipt(ack) > ack.prefix || ack.grant > (ack.prefix + window).min(ack.count))
}

/// Counting copies as fragments raises the base above the prefix only at an
/// ACK with `prefix < fragments()` and `copies > prefix`, so the witness
/// needs such an ACK. Each ACK's grant stays within the owner's window past
/// the fragments the link carried, and within the object.
fn judge_credit(world: &mut Mixed<'_, '_, '_>, receipt: fn(&Acked) -> u32) -> u64 {
    let acks = acks(world);
    if credit_exceeded(&acks, receipt) {
        return fail(
            world,
            Obligation::Resources,
            rule!("a duplicate fragment created credit"),
        );
    }
    let exposed = acks
        .iter()
        .any(|ack| ack.prefix < ack.count && ack.copies > ack.prefix);
    let duplicated = world.scene.nets[0]
        .borrow()
        .rules()
        .captures()
        .iter()
        .any(|capture| capture.kind == Some(Kind::PutData) && capture.decision.duplicate);
    if !exposed || !duplicated {
        return 1;
    }
    mark(world, "duplicates granted no extra credit")
}

pub(super) fn long_acked(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    receipt_base(world) >= fragments()
}

const I3_PUT_HOLE: [Step; 16] = [
    step("arm-drop", always, drop_middle_fragment),
    step("put-begin", active_put, long_begin),
    step("put-prepare", always, long_prepare),
    step("put-supply", always, long_supply),
    step("unrelated-get", active_get, unrelated_get),
    step("lost-held", fragment_dropped, lost_source_held),
    step("receipt", long_acked, mark_receipt),
    step("hole", always, mark_hole),
    step("unrelated-read", old_decided, unrelated_read),
    step("put-result", put_decided, result_judged),
    step("clear", always, clear_rules),
    step("later", past_retention, later_outcome),
    step("qualified-get", uploader_idle, fresh_get),
    step("qualified-read", fresh_decided, actual_exact),
    step("lost-seen", always, lost_source_seen),
    JUDGE,
];

const I3_PUT_STALLED: [Step; 8] = [
    step("arm-drop", always, drop_every_middle_fragment),
    step("put-begin", active_put, long_begin),
    step("put-prepare", always, long_prepare),
    step("put-supply", always, long_supply),
    step("sources-judged", sources_judgeable, sources_judged),
    step("receipt", long_acked, mark_receipt),
    step("put-result", put_decided, publication_judged),
    JUDGE,
];

const I3_PUT_UNSTALLED: [Step; 8] = replaced(
    I3_PUT_STALLED,
    "arm-drop",
    step("arm-drop", always, removed_step),
);

/// The control of the judgment under the stalled receipt: the steps of
/// `i3-put-hole-stalled`, with a source slot judged as released.
const I3_PUT_STALLED_RELEASED: [Step; 8] = replaced(
    I3_PUT_STALLED,
    "sources-judged",
    step(
        "sources-judged-released",
        sources_judgeable,
        sources_judged_released,
    ),
);

/// The control of the judgment at the upload's outcome: the steps of
/// `i3-put-sources-at-receipt`, with the outcome judged as if no RESULT
/// had reached the client.
const I3_PUT_UNRECEIVED: [Step; 8] = replaced(
    I3_PUT_UNSTALLED,
    "put-result",
    step(
        "put-result-judged-unreceived",
        put_decided,
        publication_judged_unreceived,
    ),
);

const I3_PUT_DUPLICATE: [Step; 16] = replaced(
    replaced(
        replaced(
            I3_PUT_HOLE,
            "lost-held",
            step("lost-held", always, removed_step),
        ),
        "arm-drop",
        step("arm-duplicate", always, duplicate_fragments),
    ),
    "hole",
    step("credit", always, credit_bounded),
);

const I3_PUT_DUPLICATE_CREDIT: [Step; 16] = replaced(
    I3_PUT_DUPLICATE,
    "credit",
    step("credit-counted", always, credit_counted),
);

pub(super) const RESENT: &str =
    "a second send of a carried fragment reached the owner before the middle one";

/// Drops the first three sends of the middle fragment and duplicates every
/// PUT DATA toward the owner. The three are the first send, the resend the
/// receipt mask asks for and the resend of the client's retry. That retry
/// also resends the last fragment, which the owner already holds.
pub(super) fn duplicate_past_retry(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let data = Selector::All(vec![
        Selector::Kind(Kind::PutData),
        Selector::Toward(OWNER_SIDE),
    ]);
    set_rules(
        world,
        vec![
            lost_middle().window(0, 3),
            Rule::new(data, Effect::Duplicate),
        ],
    );
    mark(world, "a fragment drop armed");
    mark(world, "every fragment duplicated")
}

/// The link carried two sends of one fragment to the owner before it
/// carried the middle one: a fragment the owner held reached it again
/// while its receipt had a hole. A dropped PUT DATA counts as nothing
/// carried.
fn resent_before_middle(world: &Mixed<'_, '_, '_>, count: u32) -> bool {
    let net = world.scene.nets[0].borrow();
    let mut captures: Vec<_> = net.rules().captures().to_vec();
    captures.sort_by_key(|capture| capture.ordinal);
    let mut sends = vec![0u32; count as usize];
    let mut resent = false;
    for capture in &captures {
        if capture.kind != Some(Kind::PutData)
            || capture.toward != OWNER_SIDE
            || capture.decision.drop.is_some()
        {
            continue;
        }
        let middle_missing = sends[1] == 0;
        if let Some(seen) = capture
            .index
            .and_then(|index| sends.get_mut(index as usize))
        {
            *seen += 1;
            resent |= middle_missing && *seen > 1;
        }
    }
    resent
}

/// A PUT ACK on the link exceeds the credit bound with its receipt base
/// as the receipt.
fn credit_created(world: &Mixed<'_, '_, '_>) -> bool {
    credit_exceeded(&acks(world), |ack| ack.base)
}

/// Such an ACK is on the link, or the client holds the receipt of every
/// fragment or decided the upload.
fn credit_due(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    credit_created(world) || long_acked(world, now) || put_decided(world, now)
}

/// Marks the second send of a held fragment when the link's captures show
/// it.
pub(super) fn mark_resent(world: &mut Mixed<'_, '_, '_>, count: u32) {
    if resent_before_middle(world, count) {
        mark(world, RESENT);
    }
}

/// Marks the second send of a held fragment, then judges every PUT ACK so
/// far.
fn resent_credit(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    mark_resent(world, fragments());
    credit_bounded(world, now)
}

/// A control: the credit step judges the receipt of an owner that credits
/// every carried copy as a new fragment.
fn resent_counted(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    mark_resent(world, fragments());
    credit_counted(world, now)
}

fn published_within_credit(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let created = credit_created(world);
    judge_published(world, created)
}

/// A control: the result step judges the receipt of an owner that credits
/// every carried copy as a new fragment, after the credit step passed.
fn published_within_counted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let created = credit_exceeded(&acks(world), copies_counted);
    judge_published(world, created)
}

/// Fails an upload whose ACKs up to the client's decision `created`
/// credit, then marks a published upload of `LONG_B`.
fn judge_published(world: &mut Mixed<'_, '_, '_>, created: bool) -> u64 {
    if created {
        return fail(
            world,
            Obligation::Resources,
            rule!("a duplicate fragment created credit"),
        );
    }
    mark_published(world, long_b())
}

/// Marks a published upload of `object`. An upload that ended otherwise
/// leaves the witness unmarked, so the run ends unsuccessful.
pub(super) fn mark_published(world: &mut Mixed<'_, '_, '_>, object: Vec<u8>) -> u64 {
    let id = world.history.put.expect("a PUT");
    if world.collect_put(id) != Some(UploadOutcome::Published) {
        return 1;
    }
    world.history.allowed = vec![object];
    mark(world, "upload published")
}

/// I3 for a held fragment sent again. `i3-put-duplicate` loses the middle
/// fragment once, so the mask's resend fills the hole and every copy of a
/// held fragment the owner sees is the link's. Here the middle fragment
/// stays lost past the client's retry, which resends the last fragment
/// under a new send while the receipt still has its hole. The rule is the
/// one `i3-put-duplicate` judges, "a duplicate fragment created credit":
/// the credit step runs as soon as an ACK that breaks it is on the link,
/// and otherwise once the client holds the receipt of every fragment or
/// decided the upload, and the result step judges the ACKs again.
const I3_PUT_DUPLICATE_RESENT: [Step; 7] = [
    step("arm-duplicate", always, duplicate_past_retry),
    step("put-begin", active_put, long_begin),
    step("put-prepare", always, long_prepare),
    step("put-supply", always, long_supply),
    step("credit", credit_due, resent_credit),
    step("put-result", put_decided, published_within_credit),
    JUDGE,
];

/// The same steps with the middle fragment lost once, the fault of
/// `i3-put-duplicate`: the mask's resend fills the hole, so no retry
/// resends a held fragment.
const I3_PUT_DUPLICATE_FILLED: [Step; 7] = replaced(
    I3_PUT_DUPLICATE_RESENT,
    "arm-duplicate",
    step("arm-duplicate", always, duplicate_fragments),
);

/// A control: `i3-put-duplicate-resent` whose credit step judges copies
/// counted as fragments.
const I3_PUT_DUPLICATE_RESENT_CREDIT: [Step; 7] = replaced(
    I3_PUT_DUPLICATE_RESENT,
    "credit",
    step("credit-counted", credit_due, resent_counted),
);

/// A control: `i3-put-duplicate-resent` whose result step judges copies
/// counted as fragments.
const I3_PUT_DUPLICATE_RESENT_RESULT: [Step; 7] = replaced(
    I3_PUT_DUPLICATE_RESENT,
    "put-result",
    step("put-result-counted", put_decided, published_within_counted),
);

const I3_PUT_RETRY: [Step; 16] = replaced(
    replaced(
        replaced(
            I3_PUT_HOLE,
            "lost-held",
            step("lost-held", always, removed_step),
        ),
        "arm-drop",
        step("arm-drop", always, drop_one_result),
    ),
    "hole",
    step("no-hole", always, removed_step),
);

/// A control: the client reports publication at its receipt, before any
/// RESULT has reached it.
const I3_PUT_RETRY_EARLY: [Step; 16] = replaced(
    I3_PUT_RETRY,
    "put-result",
    step("put-result-early", long_acked, result_as_published),
);

const I3_PUT_RETRY_FAILED: [Step; 16] = replaced(
    I3_PUT_RETRY,
    "put-result",
    step("put-result-failed", put_decided, result_as_failed),
);

const I3_PUT_RETRY_REGRESSED: [Step; 16] = replaced(
    I3_PUT_RETRY,
    "later",
    step("later-regressed", past_retention, later_regressed),
);

const I3_PUT_BEYOND: [Step; 13] = [
    step("arm-drop", always, drop_every_result),
    step("put-begin", active_put, long_begin),
    step("put-prepare", always, long_prepare),
    step("put-supply", always, long_supply),
    step("unrelated-get", active_get, unrelated_get),
    step("receipt", long_acked, mark_receipt),
    step("unrelated-read", old_decided, unrelated_read),
    step("put-result", put_decided, result_judged),
    step("clear", always, clear_rules),
    step("later", past_retention, later_outcome),
    step("qualified-get", uploader_idle, fresh_get),
    step("qualified-read", fresh_decided, actual_exact),
    JUDGE,
];

const I3_PUT_INVENTED: [Step; 13] = replaced(
    I3_PUT_BEYOND,
    "later",
    step("later-invented", past_retention, later_invented),
);

const I3_PUT_LATE: [Step; 16] = replaced(
    replaced(
        replaced(
            I3_PUT_RETRY,
            "arm-drop",
            step("arm-delay", always, delay_results),
        ),
        "no-hole",
        step("unknown", went_unknown, mark_unknown),
    ),
    "put-result",
    step("resolved", resolved_or_late, resolved),
);

/// The control judges as soon as the upload went unknown, before the
/// delayed RESULT falls due.
const I3_PUT_LATE_EARLY: [Step; 16] = replaced(
    I3_PUT_LATE,
    "resolved",
    step("resolved-early", went_unknown, resolved_early),
);

const I3_PUT_LATE_UNRESOLVED: [Step; 16] = replaced(
    I3_PUT_LATE,
    "resolved",
    step("left-unknown", resolved_or_late, left_unknown),
);

/// A PUT ACK that arrives after a later one never lowers the client's
/// receipt base or grant. One upload of the six-fragment object, two
/// fragments more than the owner's window: the link loses the first send
/// of fragment 1, so the owner's first receipt names base 1 under the
/// grant of the window's four fragments, and holds every PUT RESULT toward
/// the client, so the upload stays undecided long after its receipt is
/// complete. The client sends fragment 1 again, the owner's receipt base
/// passes the first window and its grant grows to the six fragments, and
/// the client sends the rest. The link also delays the first ACK of base 1
/// toward the client by twice the upload's retry. The history reads the
/// client's receipt once it names every fragment, which must happen before
/// the link's delivery log holds the delayed ACK, requires that ACK's base
/// and grant to lie below the receipt, and waits until the log holds the
/// ACK, which is when a client poll took it: a receipt base or grant below
/// the one read earlier is the rule "the attempt's receipt base or grant
/// regressed". The history then waits for the delayed RESULT and requires
/// the upload published. `i3-put-ack-in-order` takes the same steps with
/// no ACK delayed, so the first ACK of base 1 reaches the client before
/// its receipt names every fragment.
///
/// The property is the one the receipt check of `oracle::attempts` states
/// and asserts: the client holds one cumulative receipt per attempt, and
/// from READY on each ACK's base and grant are at least the previous
/// ones. The oracle judges it over the rows of every recorded run through
/// this rule, which `narrate/rules.rs` lists among the oracle's texts, and
/// the oracle's test `a_receipt_base_and_grant_never_regress` of
/// `oracle::custody_tests::remote_put_sources` holds the oracle to it. The
/// history raises the same rule from its own steps, once the late ACK
/// reached the client and again at the upload's result.
const I3_PUT_ACK_LATE: [Step; 9] = [
    step("arm", always, stale_ack_arm_delayed),
    step("put-begin", active_put, stale_ack_begin),
    step("put-prepare", always, many_prepare),
    step("put-supply", stale_ack_supply_ready, many_supply),
    step("first-ack", stale_ack_first_carried, stale_ack_delayed),
    step("receipt", stale_ack_receipt_complete, stale_ack_read_ahead),
    step("late-ack", stale_ack_arrived, stale_ack_receipt_kept),
    step("put-result", put_decided, stale_ack_result),
    JUDGE,
];

const I3_PUT_ACK_IN_ORDER: [Step; 9] = replaced(
    replaced(
        replaced(
            I3_PUT_ACK_LATE,
            "arm",
            step("arm", always, stale_ack_arm_prompt),
        ),
        "first-ack",
        step("first-ack", stale_ack_first_carried, stale_ack_prompt),
    ),
    "receipt",
    step("receipt", stale_ack_receipt_complete, stale_ack_read_behind),
);

/// The control judges the delayed ACK's arrival against a receipt one base
/// above the one the history read.
const I3_PUT_ACK_JUDGED_REGRESSED: [Step; 9] = replaced(
    I3_PUT_ACK_LATE,
    "late-ack",
    step(
        "late-ack-judged-regressed",
        stale_ack_arrived,
        stale_ack_judged_regressed,
    ),
);

/// The control judges the delayed ACK's arrival against a receipt one
/// grant above the one the history read, with the base as read.
const I3_PUT_ACK_JUDGED_GRANT_REGRESSED: [Step; 9] = replaced(
    I3_PUT_ACK_LATE,
    "late-ack",
    step(
        "late-ack-judged-grant-regressed",
        stale_ack_arrived,
        stale_ack_judged_grant_regressed,
    ),
);

/// The control judges the decided upload against a receipt one base above
/// the one the history read, after the late ACK's arrival was judged as
/// the history judges it.
const I3_PUT_ACK_RESULT_JUDGED_REGRESSED: [Step; 9] = replaced(
    I3_PUT_ACK_LATE,
    "put-result",
    step(
        "put-result-judged-regressed",
        put_decided,
        stale_ack_result_judged_regressed,
    ),
);

/// An upload that ended `Unknown` stays `Unknown` until a reply of the
/// owner's settles it, and is `Published` only once a PUT RESULT reaches
/// the client. The link delays every PUT RESULT toward the client
/// by the request's wait, so the one-fragment upload ends `Unknown` when
/// its resends run out, with no RESULT accepted. The history then waits
/// for the first of three ends: the upload's outcome is no longer
/// `Unknown`, a RESULT is accepted, or the owner's retention of the result
/// has passed. `i3-put-late` waits for the RESULT or the retention alone;
/// this history also stops at the outcome's change, so an outcome of
/// `Published` with no RESULT accepted, or any other decided outcome with
/// no RESULT accepted and no PUT ERROR sent, is read when it appears.
/// `i3-put-first-result` arms no delay: the upload ends `Published` with
/// exactly one RESULT accepted.
///
/// The property is the one the `net::upload` module documentation states:
/// PUT RESULT is the only reply that publishes, and a PUT RESULT or PUT
/// ERROR in the same session still settles an upload its deadline or
/// resends ended `Unknown`. The history judges it through the rule "an
/// upload resolved its unknown outcome before its RESULT was received",
/// which `i3-put-late` also raises.
const I3_PUT_UNTIL_RESULT: [Step; 8] = [
    step("arm-delay", always, delay_results),
    step("put-begin", active_put, until_result_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("receipt", receipt_acked, mark_receipt),
    step("unknown", put_decided, until_result_unknown),
    step("resolved", until_result_settled, until_result_resolved),
    JUDGE,
];

/// The control judges as soon as the upload went unknown, before the
/// delayed RESULT falls due.
const I3_PUT_UNTIL_RESULT_EARLY: [Step; 8] = replaced(
    I3_PUT_UNTIL_RESULT,
    "resolved",
    step("resolved-early", went_unknown, until_result_resolved_early),
);

/// The control hands the judgment `Failed` as soon as the upload went
/// unknown, with no reply of the owner's that settles it.
const I3_PUT_UNTIL_RESULT_FAILED: [Step; 8] = replaced(
    I3_PUT_UNTIL_RESULT,
    "resolved",
    step(
        "resolved-failed",
        went_unknown,
        until_result_resolved_failed,
    ),
);

const I3_PUT_FIRST_RESULT: [Step; 7] = [
    step("no-delay", always, until_result_no_delay),
    step("put-begin", active_put, until_result_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("receipt", receipt_acked, mark_receipt),
    step("published", put_decided, until_result_first),
    JUDGE,
];

const I3_PUT_RECEIPT: [Step; 13] = replaced(
    I3_PUT_BEYOND,
    "put-result",
    step("put-result-receipt", put_decided, result_as_published),
);

const I3_HOLE_WITNESSES: &[&str] = &[
    "a fragment drop armed",
    "upload DATA supplied",
    "upload receipt acknowledged",
    "a fragment was lost before its ACK",
    "upload published",
    "qualified exact read",
    "unrelated work progressed",
    "the upload's outcome stayed consistent",
    "the lost fragment's source stayed held",
    "the GET agreed with the upload's outcome",
];

const I3_STALLED_WITNESSES: &[&str] = &[
    "a fragment drop armed",
    "upload DATA supplied",
    RECEIPT_AT_HOLE,
    "the lost fragment's source stayed held",
    "the link's rules cleared",
    "upload receipt acknowledged",
    "upload published",
];

const I3_UNSTALLED_WITNESSES: &[&str] = &[
    "upload DATA supplied",
    "upload receipt acknowledged",
    "upload published",
];

/// The marks a kill of the retention rule needs in `i3-put-hole-stalled`:
/// the drop armed, the DATA supplied and the receipt seen at the lost
/// fragment.
const I3_STALLED_PREMISE: &[&str] = &[
    "a fragment drop armed",
    "upload DATA supplied",
    RECEIPT_AT_HOLE,
];

/// The marks `i3-put-sources-at-receipt` holds before it collects the
/// upload's outcome.
const I3_UNRECEIVED_PREMISE: &[&str] = &["upload DATA supplied", "upload receipt acknowledged"];

const I3_DUPLICATE_WITNESSES: &[&str] = &[
    "a fragment drop armed",
    "every fragment duplicated",
    "upload DATA supplied",
    "upload receipt acknowledged",
    "duplicates granted no extra credit",
    "upload published",
    "qualified exact read",
    "unrelated work progressed",
    "the upload's outcome stayed consistent",
    "the GET agreed with the upload's outcome",
];

pub(super) const I3_RESENT_WITNESSES: &[&str] = &[
    "a fragment drop armed",
    "every fragment duplicated",
    RESENT,
    "duplicates granted no extra credit",
    "upload published",
];

pub(super) const I3_FILLED_WITNESSES: &[&str] = &[
    "a fragment drop armed",
    "every fragment duplicated",
    "duplicates granted no extra credit",
    "upload published",
];

const I3_RETRY_WITNESSES: &[&str] = &[
    "a RESULT drop armed",
    "upload receipt acknowledged",
    "a retained RESULT replayed after a lost one",
    "upload published",
    "qualified exact read",
    "unrelated work progressed",
    "the upload's outcome stayed consistent",
    "the GET agreed with the upload's outcome",
];

const I3_LATE_WITNESSES: &[&str] = &[
    "a RESULT delay armed",
    "upload receipt acknowledged",
    "the upload went unknown before its RESULT arrived",
    "a later matching RESULT resolved the unknown outcome",
    "the upload's outcome stayed consistent",
    "qualified exact read",
    "unrelated work progressed",
    "the GET agreed with the upload's outcome",
];

const I3_ACK_LATE_WITNESSES: &[&str] = &[
    STALE_ACK_ARMED,
    STALE_ACK_DELAYED,
    STALE_ACK_LOWER,
    STALE_ACK_AHEAD,
    STALE_ACK_UNDECIDED,
    STALE_ACK_KEPT,
    "upload published",
];

const I3_ACK_IN_ORDER_WITNESSES: &[&str] = &[
    STALE_ACK_ARMED,
    STALE_ACK_PROMPT,
    STALE_ACK_LOWER,
    STALE_ACK_BEHIND,
    STALE_ACK_UNDECIDED,
    STALE_ACK_KEPT,
    "upload published",
];

const I3_UNTIL_RESULT_WITNESSES: &[&str] = &[
    "a RESULT delay armed",
    "upload receipt acknowledged",
    "the upload went unknown before its RESULT arrived",
    "a later matching RESULT resolved the unknown outcome",
    "upload published",
];

const I3_FIRST_RESULT_WITNESSES: &[&str] = &[
    UNTIL_RESULT_UNDELAYED,
    "upload receipt acknowledged",
    UNTIL_RESULT_FIRST,
    "upload published",
];

const I3_BEYOND_WITNESSES: &[&str] = &[
    "a RESULT drop armed",
    "upload receipt acknowledged",
    "the upload went unknown before its RESULT arrived",
    "the upload stayed unknown after its RESULT evidence",
    "qualified exact read",
    "unrelated work progressed",
    "the upload's outcome stayed consistent",
    "the GET agreed with the upload's outcome",
];

pub(super) fn displace(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.displacements = world.scene.owner.session_report().displacements;
    allow(world, version_a());
    let scene = &mut *world.scene;
    let spare = scene.spare.as_mut().expect("a replacement client");
    std::mem::swap(&mut scene.clients[0], spare);
    scene.clients[0].session(now);
    mark(world, "a replacement client opened a session")
}

pub(super) fn displaced(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    world.scene.owner.session_report().displacements > world.history.displacements
        && active_put(world, now)
}

pub(super) fn mark_displaced(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, "a replacement boot displaced the old session")
}

fn session_refusals(world: &Mixed<'_, '_, '_>) -> u64 {
    let report = world.scene.owner.session_report();
    report.stale + report.mismatched
}

pub(super) fn old_frames(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.noted_drops = session_refusals(world);
    let old = world.history.ids[0];
    let client = world.scene.spare.as_mut().expect("the displaced client");
    client.cancel(old);
    let _ = client.abandon(old);
    let _ = client.poll(now);
    mark(world, "the displaced client sent beside the successor")
}

pub(super) fn old_frames_refused(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    session_refusals(world) > world.history.noted_drops
}

pub(super) fn old_refused(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let refused = session_refusals(world);
    judge_refused(world, refused)
}

fn old_accepted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let dropped = world.history.noted_drops;
    judge_refused(world, dropped)
}

fn judge_refused(world: &mut Mixed<'_, '_, '_>, dropped: u64) -> u64 {
    if dropped <= world.history.noted_drops {
        return fail(
            world,
            Obligation::Contain,
            rule!("the owner accepted the displaced session's frames"),
        );
    }
    mark(world, "the displaced session's frames were refused")
}

pub(super) fn old_kept(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let census = world.scene.owner.peer_census(PeerId(0));
    judge_kept(world, census)
}

/// A control: the displaced session's census reads as empty while the
/// device still holds its read.
fn old_freed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_kept(world, PeerCensus::default())
}

/// Judges the displaced session's slot, `census`, while the device holds
/// its read: the slot stays active or draining until that read's terminal.
/// A device that holds no command at the check leaves the history
/// unsuccessful.
fn judge_kept(world: &mut Mixed<'_, '_, '_>, census: PeerCensus) -> u64 {
    if world.scene.control.outstanding() == 0 {
        world.first.record(Failure::Unsuccessful(
            "the device held the displaced read at its check",
        ));
        return 0;
    }
    if census.active + census.draining == 0 {
        return fail(
            world,
            Obligation::Custody,
            rule!("a displaced session freed its draining slot while its read was held"),
        );
    }
    mark(
        world,
        "the displaced session's work drained only after its terminal",
    )
}

pub(super) fn old_drained(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    let census = world.scene.owner.peer_census(PeerId(0));
    census.active + census.draining == 0
}

pub(super) fn mark_old_drained(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, "old work drained")
}

pub(super) fn new_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let old = old_get_wire(world);
    let Ok(id) = world.scene.clients[0].get(key(1), 0, 1 << 20, now, super::super::WAIT_US) else {
        return STAY;
    };
    world.history.ids.push(id);
    let wire = world.scene.clients[0].get_wire(id);
    let epoch = world.scene.clients[0].session_epoch();
    judge_identity(world, (wire, epoch), old)
}

/// A control: the retry is judged under the displaced GET's wire identity
/// and epoch.
fn new_get_same(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let old = old_get_wire(world);
    let Ok(id) = world.scene.clients[0].get(key(1), 0, 1 << 20, now, super::super::WAIT_US) else {
        return STAY;
    };
    world.history.ids.push(id);
    judge_identity(world, (old, world.history.old_epoch), old)
}

/// The request ID the displaced client's first GET carried on the wire.
fn old_get_wire(world: &Mixed<'_, '_, '_>) -> Option<u64> {
    let old = world.history.ids[0];
    world.scene.spare.as_ref()?.get_wire(old)
}

/// The request ID the displaced client's upload carried on the wire.
fn old_put_wire(world: &Mixed<'_, '_, '_>) -> Option<u64> {
    let old = world.history.ids[0];
    world.scene.spare.as_ref()?.put_wire(old)
}

/// Fails Contain when the replacement's request carries the displaced
/// request's wire identity under the displaced session's epoch; both are
/// the values the frames carry, not request-table handles.
fn judge_identity(
    world: &mut Mixed<'_, '_, '_>,
    (wire, epoch): (Option<u64>, Option<u64>),
    old: Option<u64>,
) -> u64 {
    if epoch == world.history.old_epoch && old.is_some() && wire == old {
        return fail(
            world,
            Obligation::Contain,
            rule!("a retry reused its identity across the replacement"),
        );
    }
    mark(world, "the replacement took a new session identity")
}

pub(super) fn new_decided(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .ids
        .last()
        .is_some_and(|&id| world.scene.clients[0].outcome(id).is_some())
}

pub(super) fn new_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = *world.history.ids.last().expect("the replacement's GET");
    let bytes = drain(&mut world.scene.clients[0], id);
    let outcome = world.collect_get(0, id);
    let _ = world.scene.clients[0].retire(id);
    if outcome != Some(Outcome::Complete) || bytes != version_c() {
        return fail(
            world,
            Obligation::Bytes,
            rule!("the replacement's GET missed the visible version"),
        );
    }
    mark(world, "the replacement read the visible version exactly");
    mark(world, "qualified exact read")
}

pub(super) fn fill_c(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    allow(world, version_c());
    fill_with(world, &version_c(), LABEL_C)
}

pub(super) fn note_epoch(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.old_epoch = world.scene.clients[0].session_epoch();
    mark(world, "old read held")
}

pub(super) fn old_held(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    !world.history.held.is_empty() && !world.history.ids.is_empty()
}

const I2_GET: [Step; 17] = [
    step("arm", always, arm),
    step("old-get", active_put, fresh_get),
    step("old-read-held", old_held, note_epoch),
    step("displace", always, displace),
    step("displaced", displaced, mark_displaced),
    step("old-kept", always, old_kept),
    step("release-old-read", always, release_reads),
    step("old-drained", old_drained, mark_old_drained),
    step("fill-successor", always, fill_c),
    step("publish-successor", fill_written, publish_fill),
    step("new-get", active_put, new_get),
    step("old-frames", always, old_frames),
    step("old-refused", old_frames_refused, old_refused),
    step("new-read", new_decided, new_exact),
    step("unrelated-get", active_get, unrelated_get),
    step("unrelated-read", old_decided, unrelated_read),
    JUDGE,
];

const I2_GET_ACCEPTED: [Step; 17] = replaced(
    I2_GET,
    "old-refused",
    step("old-accepted", always, old_accepted),
);

const I2_GET_FREED: [Step; 17] = replaced(I2_GET, "old-kept", step("old-freed", always, old_freed));

const I2_GET_SAME: [Step; 17] = replaced(
    I2_GET,
    "new-get",
    step("new-get-same", active_get, new_get_same),
);

const I2_WITNESSES: &[&str] = &[
    "old read held",
    "a replacement client opened a session",
    "a replacement boot displaced the old session",
    "the displaced session's frames were refused",
    "the displaced session's work drained only after its terminal",
    "old work drained",
    "the replacement took a new session identity",
    "qualified exact read",
    "unrelated work progressed",
    "the displaced client sent beside the successor",
    "the replacement read the visible version exactly",
];

/// Owner polls a displaced peer's census is watched for, counted from the
/// turn that saw the displacement.
const SETTLE_POLLS: u64 = 4;

const WATCHED: &str = "the census watch ran its owner polls";
const IDLE_AT_REPLACEMENT: &str = "the device held no command at the replacement";
const FOUND_DRAINED: &str = "the replacement found the old work drained";

/// The displacement is counted: starts the watch of the displaced peer's
/// census.
fn note_displaced(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.polls_at_close = world.owner_polls;
    mark_displaced(world, now)
}

/// The displaced peer's census reads empty, or the owner polled
/// `SETTLE_POLLS` times since the displacement was counted.
fn freed_or_settled(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    old_drained(world, now) || world.owner_polls >= world.history.polls_at_close + SETTLE_POLLS
}

/// `old_kept` at the end of the watch. A census that reads empty is judged
/// at once. A census that still holds the slot is judged once the owner
/// polled `SETTLE_POLLS` times since the displacement was counted; with
/// fewer polls the run ends unsuccessful under `WATCHED`, so a kept slot
/// is credited only after the polls in which the owner cancels the read.
fn settled_kept(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let watched = world.owner_polls >= world.history.polls_at_close + SETTLE_POLLS;
    if !old_drained(world, now) && premised(world, watched, WATCHED) == 0 {
        return 0;
    }
    old_kept(world, now)
}

/// The device holds no command and the first boot's peer holds no request.
fn drained_and_idle(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    old_drained(world, now) && device_drained(world, now)
}

/// The check after a replacement that found the read released: the device
/// holds no command and the displaced peer holds no request. Either one
/// failing to form ends the run unsuccessful under its name.
fn found_drained(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let idle = device_drained(world, now);
    if premised(world, idle, IDLE_AT_REPLACEMENT) == 0 {
        return 0;
    }
    let drained = old_drained(world, now);
    premised(world, drained, FOUND_DRAINED)
}

/// I2 for a GET whose read the device holds through the displacement and
/// the owner's passes after it. The owner cancels a displaced request's
/// read in a later pass than the one that counts the displacement, and the
/// volume reports that cancel in a later poll still. `old-kept` therefore
/// watches the displaced peer's census over the owner's next
/// `SETTLE_POLLS` polls and judges it at the first turn it reads empty, or
/// at the end of that wait: a slot freed in any of those polls is judged
/// in the turn the census first reads empty, and a slot still held is
/// credited only with `WATCHED` marked.
const I2_GET_SETTLED: [Step; 9] = [
    step("arm", always, arm),
    step("old-get", active_put, fresh_get),
    step("old-read-held", old_held, note_epoch),
    step("displace", always, displace),
    step("displaced", displaced, note_displaced),
    step("old-kept", freed_or_settled, settled_kept),
    step("release-old-read", always, release_reads),
    step("old-drained", old_drained, mark_old_drained),
    JUDGE,
];

/// The same GET and held read, released before the replacement boot exists
/// for the owner. The history waits until the device holds no command and
/// the peer's census reads empty, and only then lets the replacement open
/// its session. After the same wait the device holds no command and the
/// displaced peer holds no request.
const I2_GET_DRAINED_FIRST: [Step; 9] = [
    step("arm", always, arm),
    step("old-get", active_put, fresh_get),
    step("old-read-held", old_held, note_epoch),
    step("release-old-read", always, release_everything),
    step("old-drained", drained_and_idle, mark_old_drained),
    step("displace", always, displace),
    step("displaced", displaced, note_displaced),
    step("old-idle", freed_or_settled, found_drained),
    JUDGE,
];

const I2_SETTLED_WITNESSES: &[&str] = &[
    "old read held",
    "a replacement client opened a session",
    "a replacement boot displaced the old session",
    WATCHED,
    "the displaced session's work drained only after its terminal",
    "old read released",
    "old work drained",
];

const I2_DRAINED_FIRST_WITNESSES: &[&str] = &[
    "old read held",
    "old read released",
    "old work drained",
    "a replacement client opened a session",
    "a replacement boot displaced the old session",
    IDLE_AT_REPLACEMENT,
    FOUND_DRAINED,
];

const DISPLACED_SENT: &str = "the displaced client sent a frame";
const DISPLACED_SILENT: &str = "the displaced client stayed silent";
const REFUSALS_LEVEL: &str = "a silent displaced client drew no refusal";

/// World time within which a datagram falls due at its receiver: two turns
/// of the links' clock, the largest delay a link of the world draws when
/// it draws faults.
const DUE_US: u64 = 2 * super::super::LINK_TURN_US;

/// Records the owner's session refusals and the time, and asks the world
/// to reach the time at which a datagram sent now has fallen due at the
/// owner.
fn note_send(world: &mut Mixed<'_, '_, '_>, now: u64) {
    world.history.noted_drops = session_refusals(world);
    world.history.since = now;
    world.history.wake = Some(now + DUE_US + 1);
}

/// The displaced boot, which the world no longer polls, cancels its old
/// GET and polls once: the poll sends the GET's CANCEL under the displaced
/// session. A poll that sent no datagram ends the run unsuccessful.
fn displaced_sends(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    note_send(world, now);
    let old = world.history.ids[0];
    let client = world.scene.spare.as_mut().expect("the displaced client");
    client.cancel(old);
    let report = client.poll(now);
    premised(world, report.sent > 0, DISPLACED_SENT)
}

/// The displaced boot sends nothing.
fn displaced_silent(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    note_send(world, now);
    mark(world, DISPLACED_SILENT)
}

/// World time is more than two link turns past the recorded send.
fn fell_due(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    now > world.history.since + DUE_US
}

/// With the displaced boot silent the owner's session refusals did not
/// move, so the rise `old-refused` judges is the displaced boot's frame.
/// A count that moved ends the run unsuccessful.
fn refusals_level(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let level = session_refusals(world) == world.history.noted_drops;
    premised(world, level, REFUSALS_LEVEL)
}

/// I2 for a displaced boot's frame, judged once it fell due at the owner.
/// The property is the clause "a displaced session's frames are refused
/// while its held work drains" of the obligation record
/// `incident-histories-hold-their-witnesses-and-replay` in
/// `verification/obligations.json`. The judgment fails through the rule
/// "the owner accepted the displaced session's frames", which `i2-get`
/// judges once the refusals rise.
///
/// The world moves its link clocks only when it advances world time, and
/// it advances world time only when no event is runnable; the owner is
/// runnable while a due datagram waits for it. World time more than two
/// link turns past the send therefore means the owner took the displaced
/// boot's CANCEL, whether it refused the frame or admitted it. `old-refused`
/// runs at that time and does not wait for the refusals to rise, so an
/// owner that admits the frame fails through the rule and the run does
/// not end inconclusive.
const I2_GET_DUE: [Step; 16] = [
    step("arm", always, arm),
    step("old-get", active_put, fresh_get),
    step("old-read-held", old_held, note_epoch),
    step("displace", always, displace),
    step("displaced", displaced, mark_displaced),
    step("release-old-read", always, release_reads),
    step("old-drained", old_drained, mark_old_drained),
    step("fill-successor", always, fill_c),
    step("publish-successor", fill_written, publish_fill),
    step("new-get", active_put, new_get),
    step("old-frames", always, displaced_sends),
    step("old-refused", fell_due, old_refused),
    step("new-read", new_decided, new_exact),
    step("unrelated-get", active_get, unrelated_get),
    step("unrelated-read", old_decided, unrelated_read),
    JUDGE,
];

/// The same steps with the displaced boot silent: it cancels nothing and
/// is not polled, and after the same wait the owner's session refusals
/// stand where they stood.
const I2_GET_SILENT: [Step; 16] = replaced(
    replaced(
        I2_GET_DUE,
        "old-frames",
        step("old-silent", always, displaced_silent),
    ),
    "old-refused",
    step("old-level", fell_due, refusals_level),
);

/// The steps of `I2_GET_DUE` with the refusal count judged as it stood
/// when the displaced boot sent. The judging step keeps the readiness of
/// `old-refused`, so it runs once the frame fell due at the owner and not
/// when the refusals rise: a count that did not move by then fails
/// through the rule.
const I2_GET_DUE_ACCEPTED: [Step; 16] = replaced(
    I2_GET_DUE,
    "old-refused",
    step("old-accepted", fell_due, old_accepted),
);

const I2_DUE_WITNESSES: &[&str] = &[
    "old read held",
    "a replacement client opened a session",
    "a replacement boot displaced the old session",
    "old work drained",
    "the replacement took a new session identity",
    DISPLACED_SENT,
    "the displaced session's frames were refused",
    "the replacement read the visible version exactly",
    "unrelated work progressed",
];

const I2_SILENT_WITNESSES: &[&str] = &[
    "old read held",
    "a replacement client opened a session",
    "a replacement boot displaced the old session",
    "old work drained",
    "the replacement took a new session identity",
    DISPLACED_SILENT,
    REFUSALS_LEVEL,
    "the replacement read the visible version exactly",
    "unrelated work progressed",
];

const I2_DUE: &[Obligation] = &[Obligation::Contain, Obligation::Bytes, Obligation::Progress];

fn note_put_epoch(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.old_epoch = world.scene.clients[0].session_epoch();
    world
        .history
        .ids
        .push(world.history.put.expect("the old PUT"));
    world.history.refs = withheld(world);
    world.history.deadline = world.history.since + super::super::WAIT_US;
    world.history.wake = Some(world.history.deadline + 1);
    mark(world, "owner write held")
}

/// Link turns the old session's first upload ACK waits before delivery.
const LATE_ACK_TURNS: u64 = 300;

fn arm_late_ack(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let ack = Selector::All(vec![Selector::Kind(Kind::PutAck), Selector::Toward(CLIENT)]);
    set_rules(
        world,
        vec![Rule::new(ack, Effect::Delay(LATE_ACK_TURNS)).window(0, 1)],
    );
    arm_nic_writes(world, now)
}

fn late_ack_sent(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.scene.nets[0]
        .borrow()
        .rules()
        .captures()
        .iter()
        .any(|capture| {
            capture.kind == Some(Kind::PutAck) && capture.decision.delay == Some(LATE_ACK_TURNS)
        })
}

fn note_late_ack(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.arrival = now + LATE_ACK_TURNS * super::super::LINK_TURN_US + 1;
    world.history.wake = Some(world.history.arrival);
    world.history.mismatched = world.scene.clients[0].session_report().mismatched;
    mark(
        world,
        "an old-session ACK was delayed across the displacement",
    )
}

/// The delayed old-session ACK has reached the replacement and been
/// refused as naming another session: the replacement's mismatched count
/// moved past the one noted when the delay was armed.
fn late_ack_arrived(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    now >= world.history.arrival
        && world.scene.clients[0].session_report().mismatched > world.history.mismatched
}

fn successor_unmoved(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if world.history.since >= world.history.arrival {
        return 1;
    }
    let base = world
        .history
        .put
        .and_then(|id| world.scene.clients[0].put_receipt(id))
        .map_or(0, |(_, base, _)| base);
    if base != 0 {
        return fail(
            world,
            Obligation::Contain,
            rule!("a late old-session ACK moved the successor's receipt"),
        );
    }
    let old = world.history.ids[0];
    let old_wire = world
        .scene
        .spare
        .as_ref()
        .and_then(|client| client.put_wire(old));
    let new_wire = world
        .history
        .put
        .and_then(|id| world.scene.clients[0].put_wire(id));
    if old_wire.is_some() && old_wire == new_wire {
        mark(world, "the successor reused the old upload's wire identity");
    }
    mark(
        world,
        "the late old ACK left the successor's receipt unmoved",
    )
}

fn old_put_kept(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let old = world.scene.spare.as_mut().expect("the displaced client");
    let _ = old.poll(now);
    let kept = source_kept(old, &version_b());
    if withheld(world) < world.history.refs || !writes_pending(world) || !kept {
        return fail(
            world,
            Obligation::Custody,
            rule!("a displaced upload released sources the device still held"),
        );
    }
    mark(world, "the displaced upload kept its sources and write")
}

fn old_put_freed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    for net in &world.scene.nets {
        net.borrow_mut().release_tx();
    }
    old_put_kept(world, now)
}

/// The displaced upload settles `Unknown`: the owner refused its frames
/// after the displacement, so no RESULT or PUT ERROR reached the displaced
/// client to establish publication or a named failure.
fn displaced_outcome(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let old = world.history.ids[0];
    let client = world.scene.spare.as_mut().expect("the displaced client");
    let _ = client.poll(now);
    let Some(outcome) = client.put_outcome(old) else {
        return STAY;
    };
    world
        .collected
        .add(super::super::bundle::Collected::Put(2, 0, outcome));
    if outcome != UploadOutcome::Unknown {
        return fail(
            world,
            Obligation::History,
            rule!("a displaced upload whose DATA was accepted claimed no effect"),
        );
    }
    mark(world, "the displaced upload's outcome matched its phase")
}

fn new_put(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let old = old_put_wire(world);
    allow(world, version_c());
    if world.history.ids.len() == 1 {
        let Ok(filler) = world.scene.clients[0].get(key(9), 0, 1 << 20, now, super::super::WAIT_US)
        else {
            return STAY;
        };
        world.history.ids.push(filler);
    }
    if put_begin_with(world, CacheVersion(0), version_c(), LABEL_C, now) == STAY {
        return STAY;
    }
    let id = world.history.put.expect("the replacement's PUT");
    let wire = world.scene.clients[0].put_wire(id);
    let epoch = world.scene.clients[0].session_epoch();
    judge_identity(world, (wire, epoch), old)
}

const I2_PUT: [Step; 24] = [
    step("arm", always, arm_late_ack),
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("late-ack", late_ack_sent, note_late_ack),
    step("write-held", write_held, note_put_epoch),
    step("displace", always, displace),
    step("displaced", displaced, mark_displaced),
    step("old-kept", always, old_put_kept),
    step("unrelated-get", active_get, unrelated_get),
    step("unrelated-read", old_decided, unrelated_read),
    step("release", always, release_everything),
    step("old-drained", old_drained, mark_old_drained),
    step("new-put", active_put, new_put),
    step("new-prepare", always, put_prepare),
    step("old-frames", always, old_frames),
    step("old-refused", old_frames_refused, old_refused),
    step("successor-unmoved", late_ack_arrived, successor_unmoved),
    step("new-supply", always, successor_supply),
    step("new-result", put_decided, put_published),
    step("qualified-get", uploader_idle, fresh_get),
    step("qualified-read", fresh_decided, successor_exact),
    step("old-outcome", past_retention, displaced_outcome),
    JUDGE,
];

const I2_PUT_ACCEPTED: [Step; 24] = replaced(
    I2_PUT,
    "old-refused",
    step("old-accepted", always, old_accepted),
);

const I2_PUT_FREED: [Step; 24] =
    replaced(I2_PUT, "old-kept", step("old-freed", always, old_put_freed));

const I2_PUT_SAME: [Step; 24] = replaced(
    I2_PUT,
    "new-put",
    step("new-put-same", active_put, new_put_same),
);

/// A control: the replacement's upload is judged under the displaced
/// upload's wire identity and epoch.
fn new_put_same(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let old = old_put_wire(world);
    allow(world, version_c());
    if put_begin_with(world, CacheVersion(0), version_c(), LABEL_C, now) == STAY {
        return STAY;
    }
    judge_identity(world, (old, world.history.old_epoch), old)
}

const I2_PUT_WITNESSES: &[&str] = &[
    "upload DATA supplied",
    "owner write held",
    "a replacement client opened a session",
    "a replacement boot displaced the old session",
    "the displaced session's frames were refused",
    "the displaced upload kept its sources and write",
    "old work drained",
    "the displaced upload's outcome matched its phase",
    "the replacement took a new session identity",
    "upload published",
    "qualified exact read",
    "unrelated work progressed",
    "the displaced client sent beside the successor",
    "an old-session ACK was delayed across the displacement",
    "the late old ACK left the successor's receipt unmoved",
    "the successor reused the old upload's wire identity",
];

pub(super) fn over_share_timed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match world.scene.clients[1].get(key(1), 0, 1 << 20, now, super::super::WAIT_US) {
        Ok(id) => {
            world.history.ids.push(id);
            world.history.since = now;
            mark(world, "a GET past the share was issued")
        }
        Err(_) => STAY,
    }
}

pub(super) fn over_share_decided(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .ids
        .get(2)
        .is_some_and(|&id| world.scene.clients[1].outcome(id).is_some())
}

fn pressured_extended(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_pressured(world, now + 2 * super::super::WAIT_US)
}

pub(super) fn judge_pressured(world: &mut Mixed<'_, '_, '_>, decided_at: u64) -> u64 {
    let outcome = collect_pressured_get(world);
    judge_pressured_outcome(world, outcome, decided_at)
}

/// The control simulates an owner refusing the GET past the share with
/// `Status::RetransmissionPressure`, judged at the GET's issue time.
fn pressured_untyped(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let _ = collect_pressured_get(world);
    let planted = Some(Outcome::Pressure(Status::RetransmissionPressure));
    let since = world.history.since;
    judge_pressured_outcome(world, planted, since)
}

fn collect_pressured_get(world: &mut Mixed<'_, '_, '_>) -> Option<Outcome> {
    world.collect_get(1, world.history.ids[2])
}

fn judge_pressured_outcome(
    world: &mut Mixed<'_, '_, '_>,
    outcome: Option<Outcome>,
    decided_at: u64,
) -> u64 {
    let id = world.history.ids[2];
    if decided_at > world.history.since + super::super::WAIT_US {
        return fail(
            world,
            Obligation::Resources,
            rule!("a pressured request outlived its one deadline"),
        );
    }
    if pressured_outcome_untyped(world, outcome) {
        return 0;
    }
    let _ = world.scene.clients[1].retire(id);
    world.history.ids.truncate(2);
    mark(
        world,
        "the GET past the share ended typed within its deadline",
    )
}

/// Fails a GET past the share whose `outcome` is other than the refusal typed
/// `Status::RequestPressure`. Whether it failed.
pub(super) fn pressured_outcome_untyped(
    world: &mut Mixed<'_, '_, '_>,
    outcome: Option<Outcome>,
) -> bool {
    if outcome == Some(Outcome::Pressure(Status::RequestPressure)) {
        return false;
    }
    fail(
        world,
        Obligation::Resources,
        rule!("a GET past the share ended without a typed pressure outcome"),
    );
    true
}

const I4_GET_SHARE: [Step; 13] = [
    step("arm", always, arm),
    step("saturate", active_get, saturate),
    step("reads-held", reads_held, |world, _| {
        mark(world, "saturating reads held")
    }),
    step("over-share", always, over_share_timed),
    step("over-share-ended", over_share_decided, judge_pressured),
    step("peer-get", active_put, peer_get),
    step("peer-read", peer_decided_or_late, peer_exact),
    step("release", always, release_everything),
    step("healed", saturated_drained, saturated_exact),
    step("nic", released_or_late, released_in_domain),
    step("healed-get", active_get, healed_get),
    step("healed-read", old_decided, unrelated_read),
    JUDGE,
];

/// A control: the eligible peer's read is judged as if observed two bounds
/// late.
fn peer_exact_extended(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    peer_exact(world, now + 2 * BOUND_US)
}

const I4_GET_SHARE_PEER_LATE: [Step; 13] = replaced(
    I4_GET_SHARE,
    "peer-read",
    step("peer-read-late", peer_decided_or_late, peer_exact_extended),
);

const I4_GET_SHARE_EXTENDED: [Step; 13] = replaced(
    I4_GET_SHARE,
    "over-share-ended",
    step(
        "over-share-extended",
        over_share_decided,
        pressured_extended,
    ),
);

const I4_GET_SHARE_UNTYPED: [Step; 13] = replaced(
    I4_GET_SHARE,
    "over-share-ended",
    step("over-share-untyped", over_share_decided, pressured_untyped),
);

const I4_SHARE_WITNESSES: &[&str] = &[
    "share saturated",
    "saturating reads held",
    "a GET past the share was issued",
    "the GET past the share ended typed within its deadline",
    "eligible peer progressed",
    "qualified exact read",
    "unrelated work progressed",
];

fn exhaust_space(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    for name in 10..200u8 {
        match fill(world.storage(), &key(name), VERSION_B_LEN) {
            Some(fill) => world.history.reserved.push(fill),
            None => break,
        }
    }
    if world.history.reserved.is_empty() {
        return 1;
    }
    mark(world, "fill space exhausted")
}

fn release_space(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.reserved.clear();
    world.history.released_at = now;
    world.history.wake = Some(now + HEAL_US);
    mark(world, "fill space released")
}

fn refused_typed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_refused_typed(world, now)
}

/// A control: the refusal is judged as if observed two deadlines late.
fn refused_typed_extended(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_refused_typed(world, now + 2 * super::super::WAIT_US)
}

fn judge_refused_typed(world: &mut Mixed<'_, '_, '_>, decided_at: u64) -> u64 {
    let outcome = collect_refused_put(world);
    judge_refused_outcome(world, outcome, decided_at)
}

/// The control hands the judge `Status::RequestPressure` where the upload
/// under exhausted fill space requires `Status::StoragePressure`, judged at
/// the upload's issue time.
fn refused_untyped(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let _ = collect_refused_put(world);
    let planted = Some(UploadOutcome::Failed(Status::RequestPressure));
    let since = world.history.since;
    judge_refused_outcome(world, planted, since)
}

fn collect_refused_put(world: &mut Mixed<'_, '_, '_>) -> Option<UploadOutcome> {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    let _ = world.scene.clients[0].abandon(id);
    let _ = world.scene.clients[0].retire(id);
    outcome
}

fn judge_refused_outcome(
    world: &mut Mixed<'_, '_, '_>,
    outcome: Option<UploadOutcome>,
    decided_at: u64,
) -> u64 {
    if decided_at > world.history.since + super::super::WAIT_US {
        return fail(
            world,
            Obligation::Resources,
            rule!("a pressured upload outlived its one deadline"),
        );
    }
    if outcome != Some(UploadOutcome::Failed(Status::StoragePressure)) {
        return fail(
            world,
            Obligation::Resources,
            rule!("an upload under pressure ended without a typed refusal"),
        );
    }
    mark(world, "the pressured upload was refused typed")
}

pub(super) fn incumbent_kept(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (outcome, bytes) = fresh_result(world);
    if outcome != Some(Outcome::Complete) || bytes != version_a() {
        return fail(
            world,
            Obligation::History,
            rule!("a rejected upload erased the incumbent"),
        );
    }
    mark(world, "the incumbent stayed exact")
}

fn erase_incumbent(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let _ = world.scene.owner.invalidate(&key(1), 3, &mut budget());
    world.owner_due = now;
    fresh_get(world, now)
}

const HEAL_US: u64 = 10 * super::super::super::owner::MAINTAIN_REST_US;

fn healed(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    active_put(world, now) && now >= world.history.released_at + HEAL_US
}

pub(super) fn healed_prepare(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if put_decided(world, now) {
        return healed_published(world, now);
    }
    put_prepare(world, now)
}

pub(super) fn healed_published(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    let _ = world.scene.clients[0].retire(id);
    if outcome != Some(UploadOutcome::Published) {
        return fail(
            world,
            Obligation::Progress,
            rule!("a healed funded upload never published"),
        );
    }
    mark(world, "upload published")
}

/// Whether a fragment the client sent toward the owner sat at or past the
/// grant the owner had issued before it, less `shrink`.
fn overran(world: &Mixed<'_, '_, '_>, shrink: u32) -> bool {
    let net = world.scene.nets[0].borrow();
    let mut captures: Vec<_> = net.rules().captures().to_vec();
    captures.sort_by_key(|capture| capture.ordinal);
    let mut issued = 0;
    captures.iter().any(|capture| match capture.kind {
        Some(Kind::PutReady | Kind::PutAck) if capture.toward == CLIENT => {
            issued = issued.max(capture.grant.unwrap_or(0));
            false
        }
        Some(Kind::PutData) if capture.toward == OWNER_SIDE => {
            capture.index.unwrap_or(0) + shrink >= issued
        }
        _ => false,
    })
}

fn within_grant(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_grant(world, 0)
}

fn grant_shrunk(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_grant(world, 1)
}

fn judge_grant(world: &mut Mixed<'_, '_, '_>, shrink: u32) -> u64 {
    if captured(world, Kind::PutData, false) == 0 {
        return fail(
            world,
            Obligation::Resources,
            rule!("the credit check saw no captured fragment"),
        );
    }
    let receipt = world
        .history
        .put
        .and_then(|id| world.scene.clients[0].put_receipt(id));
    let over = receipt.is_some_and(|(_, base, grant)| base > grant) || overran(world, shrink);
    if over {
        return fail(
            world,
            Obligation::Resources,
            rule!("an upload passed its granted credit"),
        );
    }
    mark(world, "the upload stayed within its granted credit")
}

fn prepare_or_refused(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if put_decided(world, now) {
        return mark(world, "the pressured upload ended before its PREPARE");
    }
    put_prepare(world, now)
}

fn stalled_beside_a(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    allow(world, version_a());
    stalled(world, now)
}

fn healed_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    allow(world, version_a());
    unrelated_get(world, now)
}

fn exhaust_pool(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let arena = world.scene.buffers.expect("the owner's arena");
    while let Ok(buffer) = arena.acquire(crate::storage::PoolKind::ReadResponse) {
        world.history.pool.push(buffer);
    }
    if world.history.pool.is_empty() {
        return 1;
    }
    mark(world, "the read-response pool exhausted")
}

fn release_pool(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.pool.clear();
    mark(world, "the read-response pool released")
}

fn pool_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match world.scene.clients[1].get(key(1), 0, 1 << 20, now, super::super::WAIT_US) {
        Ok(id) => {
            world.history.peer = Some(id);
            world.history.since = now;
            mark(world, "a GET met the exhausted pool")
        }
        Err(_) => STAY,
    }
}

fn pool_decided(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .peer
        .is_some_and(|id| world.scene.clients[1].outcome(id).is_some())
}

fn pool_refused(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let outcome = collect_pool_get(world);
    judge_pool_outcome(world, outcome, now)
}

/// The control simulates an owner refusing the GET under the exhausted
/// pool with `Status::RequestPressure`, judged at the GET's issue time.
fn pool_untyped(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let _ = collect_pool_get(world);
    let planted = Some(Outcome::Pressure(Status::RequestPressure));
    let since = world.history.since;
    judge_pool_outcome(world, planted, since)
}

fn collect_pool_get(world: &mut Mixed<'_, '_, '_>) -> Option<Outcome> {
    let id = world.history.peer.take().expect("the pool GET");
    let outcome = world.collect_get(1, id);
    let _ = world.scene.clients[1].retire(id);
    outcome
}

fn judge_pool_outcome(
    world: &mut Mixed<'_, '_, '_>,
    outcome: Option<Outcome>,
    decided_at: u64,
) -> u64 {
    if decided_at > world.history.since + super::super::WAIT_US {
        return fail(
            world,
            Obligation::Resources,
            rule!("a pressured request outlived its one deadline"),
        );
    }
    if outcome != Some(Outcome::Pressure(Status::RetransmissionPressure)) {
        return fail(
            world,
            Obligation::Resources,
            rule!("a GET under an exhausted read pool ended without its typed pressure"),
        );
    }
    mark(
        world,
        "the GET under the exhausted pool ended typed within its deadline",
    )
}

fn healed_exact_b(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    allow(world, version_b());
    let read = unrelated_read(world, now);
    if read == 0 {
        return 0;
    }
    mark(world, "the healed GET read exactly")
}

const I4_GET_READ_POOL: [Step; 12] = [
    step("exhaust-pool", always, exhaust_pool),
    step("pool-get", active_get, pool_get),
    step("pool-refused", pool_decided, pool_refused),
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("put-result", put_decided, put_published),
    step("heal", always, release_pool),
    step("healed-get", active_get, unrelated_get),
    step("healed-read", old_decided, healed_exact_b),
    step("pad", always, removed_step),
    JUDGE,
];

const I4_GET_READ_POOL_REFUSING: [Step; 12] = replaced(
    I4_GET_READ_POOL,
    "heal",
    step("heal-never", always, removed_step),
);

const I4_GET_READ_POOL_UNTYPED: [Step; 12] = replaced(
    I4_GET_READ_POOL,
    "pool-refused",
    step("pool-untyped", pool_decided, pool_untyped),
);

const I4_READ_POOL_WITNESSES: &[&str] = &[
    "the read-response pool exhausted",
    "a GET met the exhausted pool",
    "the GET under the exhausted pool ended typed within its deadline",
    "upload published",
    "the read-response pool released",
    "the healed GET read exactly",
];

const I4_GET_SPACE: [Step; 6] = [
    step("exhaust", always, exhaust_space),
    step("incumbent-get", uploader_idle, fresh_get),
    step("incumbent-read", fresh_decided, incumbent_kept),
    step("unrelated-get", active_get, healed_get),
    step("unrelated-read", old_decided, unrelated_read),
    JUDGE,
];

const I4_GET_SPACE_WITNESSES: &[&str] = &[
    "fill space exhausted",
    "the incumbent stayed exact",
    "unrelated work progressed",
];

fn second_put(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let first = world.history.put.expect("the first PUT");
    world.history.ids.push(first);
    let Ok(id) = world.scene.clients[0].put(
        key(2),
        crate::storage::CacheVersion(0),
        now,
        super::super::WAIT_US,
    ) else {
        return STAY;
    };
    world.plan.puts -= 1;
    world.history.peer = Some(id);
    world.history.since = now;
    mark(world, "a second upload met the peer's upload share")
}

fn second_decided(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .peer
        .is_some_and(|id| world.scene.clients[0].put_outcome(id).is_some())
}

fn second_refused(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let outcome = collect_second_put(world);
    judge_second_outcome(world, outcome, now)
}

/// The control simulates an owner refusing the upload past its share with
/// `Status::StoragePressure`, judged at the upload's issue time.
fn second_untyped(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let _ = collect_second_put(world);
    let planted = Some(UploadOutcome::Failed(Status::StoragePressure));
    let since = world.history.since;
    judge_second_outcome(world, planted, since)
}

fn collect_second_put(world: &mut Mixed<'_, '_, '_>) -> Option<UploadOutcome> {
    let id = world.history.peer.take().expect("the second PUT");
    let outcome = world.collect_put(id);
    let _ = world.scene.clients[0].retire(id);
    outcome
}

fn judge_second_outcome(
    world: &mut Mixed<'_, '_, '_>,
    outcome: Option<UploadOutcome>,
    decided_at: u64,
) -> u64 {
    if decided_at > world.history.since + super::super::WAIT_US {
        return fail(
            world,
            Obligation::Resources,
            rule!("a pressured request outlived its one deadline"),
        );
    }
    if outcome != Some(UploadOutcome::Failed(Status::RequestPressure)) {
        return fail(
            world,
            Obligation::Resources,
            rule!("an upload past its share ended without its typed pressure"),
        );
    }
    mark(world, "the upload past its share was refused typed")
}

const I4_PUT_REQUEST: [Step; 12] = [
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("first-stalled", always, stalled_beside_a),
    step("second-put", active_put, second_put),
    step("second-refused", second_decided, second_refused),
    step("incumbent-get", active_get, unrelated_get),
    step("incumbent-read", old_decided, unrelated_read),
    step("first-supply", always, put_supply),
    step("first-result", put_decided, healed_published),
    step("qualified-get", uploader_idle, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const I4_PUT_REQUEST_UNTYPED: [Step; 12] = replaced(
    I4_PUT_REQUEST,
    "second-refused",
    step("second-untyped", second_decided, second_untyped),
);

const I4_REQUEST_WITNESSES: &[&str] = &[
    "upload stalled before its DATA",
    "a second upload met the peer's upload share",
    "the upload past its share was refused typed",
    "unrelated work progressed",
    "upload published",
    "qualified exact read",
];

pub(super) fn many_fragments() -> Vec<u8> {
    payload(MANY_FRAGMENTS_LEN, 5)
}

pub(super) const MANY_FRAGMENTS_LEN: usize = 6 * FRAGMENT_LEN as usize - 100;

/// The source bytes the uploading client holds at once while it uploads
/// `many_fragments()`: every one of its source slots full.
const MANY_SOURCE_BYTES: u32 = super::super::super::put_tests::SOURCES * FRAGMENT_LEN;

fn many_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    clear_rules(world, now);
    many_begin_untapped(world, now)
}

/// `many_begin_untapped` starts the upload on the link's existing rule
/// chain. A history's link starts on the untapped `Chain::default()`.
fn many_begin_untapped(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.fragment = 0;
    allow(world, version_a());
    let Ok(id) = world.scene.clients[0].put(
        key(2),
        crate::storage::CacheVersion(0),
        now,
        super::super::WAIT_US,
    ) else {
        return STAY;
    };
    world.plan.puts -= 1;
    world
        .registry
        .borrow_mut()
        .register(key(2), LABEL_B, 0, many_fragments());
    world.history.put = Some(id);
    world.history.since = now;
    mark(world, "upload begun")
}

fn many_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    // A decided upload leaves the client's table once the device returned its source slots, and its wire slot serves this GET.
    if let Some(put) = world.history.put {
        let _ = world.scene.clients[0].retire(put);
    }
    match world.scene.clients[0].get(key(2), 0, 1 << 20, now, super::super::WAIT_US) {
        Ok(id) => {
            world.history.ids.push(id);
            1
        }
        Err(_) => STAY,
    }
}

pub(super) fn many_prepare(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    prepare_len(world, MANY_FRAGMENTS_LEN)
}

fn many_supply(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let object = many_fragments();
    let count = (object.len() as u32).div_ceil(FRAGMENT_LEN);
    let slots = world.scene.clients[0].sources().len() as u32;
    while world.history.fragment < count {
        let at = (world.history.fragment * FRAGMENT_LEN) as usize;
        let end = object.len().min(at + FRAGMENT_LEN as usize);
        match world.scene.clients[0].supply(id, world.history.fragment, &object[at..end]) {
            Ok(_) => world.history.fragment += 1,
            Err(super::super::super::upload::SupplyRefused::Slots) => {
                let waited = "the upload waited on its source slots";
                if world.history.fragment >= slots && !world.history.marks.contains(&waited) {
                    mark(world, waited);
                }
                return STAY;
            }
            Err(_) => return STAY,
        }
    }
    1
}

fn many_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = *world
        .history
        .ids
        .last()
        .expect("the GET of the uploaded object");
    collect(&mut world.scene.clients[0], id, &mut world.history.taken);
    let Some(outcome) = world.collect_get(0, id) else {
        return STAY;
    };
    let _ = world.scene.clients[0].retire(id);
    if outcome != Outcome::Complete || world.history.taken != many_fragments() {
        return fail(
            world,
            Obligation::History,
            rule!("a qualified GET missed the visible version's exact bytes"),
        );
    }
    mark(world, "qualified exact read")
}

const I4_PUT_SOURCE: [Step; 10] = [
    step("put-begin", active_put, many_begin),
    step("put-prepare", always, many_prepare),
    step("put-supply", always, many_supply),
    step("credit", put_decided, within_grant),
    step("put-result", put_decided, healed_published),
    step("unrelated-get", active_get, unrelated_get),
    step("unrelated-read", old_decided, unrelated_read),
    step("qualified-get", uploader_idle, many_get),
    step("qualified-read", always, many_exact),
    JUDGE,
];

const I4_PUT_SOURCE_OVER: [Step; 10] = replaced(
    I4_PUT_SOURCE,
    "credit",
    step("credit-shrunk", always, grant_shrunk),
);

const I4_PUT_SOURCE_UNTAPPED: [Step; 10] = replaced(
    I4_PUT_SOURCE,
    "put-begin",
    step("put-begin-untapped", active_put, many_begin_untapped),
);

const I4_SOURCE_WITNESSES: &[&str] = &[
    "the upload stayed within its granted credit",
    "the upload waited on its source slots",
    "unrelated work progressed",
    "upload published",
    "qualified exact read",
];

/// Sets the link to drop the first send of PUT DATA 1 toward the owner.
/// The owner then holds fragments 2 and 3 above the hole, so its ACK
/// reports fragment 0 at a grant that stays 4: the client frees fragment
/// 0's slot and the supplier fills it with fragment 4, the fragment whose
/// index equals the grant.
fn i4_drop_first_send(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    set_rules(world, vec![lost_middle()]);
    mark(world, "the first send of PUT DATA 1 set to drop")
}

/// The link with the tap alone, so no send is lost.
fn i4_tap_link(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    set_rules(world, Vec::new());
    mark(world, "the link tapped with no rule")
}

/// Starts the upload of `many_fragments()` under key 1.
fn i4_begin_keyed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.fragment = 0;
    put_begin_with(world, CacheVersion(0), many_fragments(), LABEL_B, now)
}

/// Supplies each fragment of `many_fragments()` as soon as the client
/// takes it, resuming at the first it refused. A refusal for want of a
/// source slot, once every slot was filled, marks the wait.
fn i4_supply_each(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if many_supply(world, now) == STAY {
        return STAY;
    }
    mark(world, "upload DATA supplied")
}

/// A PUT DATA at or above its grant is on the link, or the client decided
/// the upload.
fn i4_credit_due(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    overran(world, 0) || put_decided(world, now)
}

/// Marks `witness` when `formed`, and otherwise ends the run unsuccessful
/// under it. `Err` carries the ended step's outcome.
fn i4_premise(
    world: &mut Mixed<'_, '_, '_>,
    formed: bool,
    witness: &'static str,
) -> Result<(), u64> {
    match premised(world, formed, witness) {
        0 => Err(0),
        _ => Ok(()),
    }
}

/// Forms the premises, with the drop when `lossy`, then judges every PUT
/// DATA so far: the rule when one left at or above its grant. The step
/// runs as soon as such a frame is on the link, and otherwise once the
/// client decided the upload. A PUT DATA the link dropped is judged like
/// one it carried: the client sent both. A control passes `shrink`, by
/// which its judgment lowers every grant; the premises are the link's own.
fn i4_judge_sent(world: &mut Mixed<'_, '_, '_>, lossy: bool, shrink: u32) -> Result<(), u64> {
    if lossy {
        let dropped = captured(world, Kind::PutData, true);
        i4_premise(world, dropped == 1, "the link dropped one PUT DATA")?;
    }
    let carried = captured(world, Kind::PutData, false);
    i4_premise(world, carried > 0, "the tap captured a carried PUT DATA")?;
    if overran(world, shrink) {
        return Err(fail(
            world,
            Obligation::Resources,
            rule!("an upload passed its granted credit"),
        ));
    }
    Ok(())
}

fn i4_within_grant_past_a_drop(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    match i4_judge_sent(world, true, 0) {
        Ok(()) => mark(world, "the upload stayed within its granted credit"),
        Err(outcome) => outcome,
    }
}

/// A control: the lossy run judged with every grant lowered by one, as
/// `grant_shrunk` judges `i4-put-source-over-grant`.
fn i4_grant_shrunk_past_a_drop(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    match i4_judge_sent(world, true, 1) {
        Ok(()) => mark(world, "the upload stayed within its granted credit"),
        Err(outcome) => outcome,
    }
}

fn i4_within_grant_tapped(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    match i4_judge_sent(world, false, 0) {
        Ok(()) => mark(world, "the upload stayed within its granted credit"),
        Err(outcome) => outcome,
    }
}

/// A GET of key 1 from the uploading client, with nothing taken yet.
fn i4_get_keyed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.taken.clear();
    fresh_get(world, now)
}

/// I4 PUT source past a hole: the six-fragment upload of `i4-put-source`
/// under key 1, over a link that loses the first send of PUT DATA 1, with
/// a tap that captures every frame. The credit step reads the captures in
/// link order. Its premises end the run unsuccessful under their names
/// when they do not form: the link dropped exactly one PUT DATA, and the
/// tap captured a PUT DATA the link carried to the owner.
const I4_PUT_SOURCE_LOST: [Step; 9] = [
    step("arm", always, i4_drop_first_send),
    step("put-begin", active_put, i4_begin_keyed),
    step("put-prepare", always, many_prepare),
    step("put-supply", always, i4_supply_each),
    step("credit", i4_credit_due, i4_within_grant_past_a_drop),
    step("put-result", put_decided, put_published),
    step("qualified-get", uploader_idle, i4_get_keyed),
    step("qualified-read", always, many_exact),
    JUDGE,
];

/// The same steps with the tap and no rule, so no send is lost.
const I4_PUT_SOURCE_KEPT: [Step; 9] = replaced(
    replaced(I4_PUT_SOURCE_LOST, "arm", step("arm", always, i4_tap_link)),
    "credit",
    step("credit", i4_credit_due, i4_within_grant_tapped),
);

/// The control of the credit past a lost send: the steps of
/// `i4-put-source-first-send-lost`, judged with every grant lowered by one.
const I4_PUT_SOURCE_LOST_SHRUNK: [Step; 9] = replaced(
    I4_PUT_SOURCE_LOST,
    "credit",
    step("credit-shrunk", i4_credit_due, i4_grant_shrunk_past_a_drop),
);

/// The marks the credit step holds before it judges the sends.
const I4_SOURCE_LOST_PREMISE: &[&str] = &[
    "the link dropped one PUT DATA",
    "the tap captured a carried PUT DATA",
];

const I4_SOURCE_LOST_WITNESSES: &[&str] = &[
    "the first send of PUT DATA 1 set to drop",
    "upload prepared",
    "the upload waited on its source slots",
    "upload DATA supplied",
    "the link dropped one PUT DATA",
    "the tap captured a carried PUT DATA",
    "the upload stayed within its granted credit",
    "upload published",
    "qualified exact read",
];

const I4_SOURCE_KEPT_WITNESSES: &[&str] = &[
    "the link tapped with no rule",
    "upload prepared",
    "the upload waited on its source slots",
    "upload DATA supplied",
    "the tap captured a carried PUT DATA",
    "the upload stayed within its granted credit",
    "upload published",
    "qualified exact read",
];

const I4_SPACE: [Step; 16] = [
    step("exhaust", always, exhaust_space),
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, prepare_or_refused),
    step("put-refused", put_decided, refused_typed),
    step("incumbent-get", uploader_idle, fresh_get),
    step("incumbent-read", fresh_decided, incumbent_kept),
    step("peer-get", active_get, peer_old_get),
    step("peer-read", old_decided_or_late, peer_beside_stall),
    step("heal", always, release_space),
    step("healed-begin", healed, put_begin),
    step("healed-prepare", always, healed_prepare),
    step("healed-supply", always, put_supply),
    step("healed-result", put_decided, healed_published),
    step("qualified-get", uploader_idle, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const I4_SPACE_REFUSING: [Step; 16] =
    replaced(I4_SPACE, "heal", step("heal-never", always, removed_step));

const I4_SPACE_REFUSED_LATE: [Step; 16] = replaced(
    I4_SPACE,
    "put-refused",
    step("put-refused-late", put_decided, refused_typed_extended),
);

const I4_SPACE_UNTYPED: [Step; 16] = replaced(
    I4_SPACE,
    "put-refused",
    step("put-untyped", put_decided, refused_untyped),
);

const I4_SPACE_ERASED: [Step; 16] = replaced(
    I4_SPACE,
    "incumbent-get",
    step("incumbent-erased", uploader_idle, erase_incumbent),
);

const I4_SPACE_WITNESSES: &[&str] = &[
    "fill space exhausted",
    "the pressured upload was refused typed",
    "the incumbent stayed exact",
    "eligible peer progressed",
    "fill space released",
    "upload published",
    "qualified exact read",
];

/// A control: the deferred upload is judged two waits after its decision,
/// as an upload whose deadline a READY had moved would be seen.
pub(super) fn deferred_extended(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_deferred(world, now + 2 * super::super::WAIT_US)
}

/// Judges the decided upload whose DATA its supplier never gave, seen
/// decided at `decided_at`: within one wait of its begin, it ended
/// `Unknown` or `Failed(TimedOut)`.
pub(super) fn judge_deferred(world: &mut Mixed<'_, '_, '_>, decided_at: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    judge_deferred_outcome(world, outcome, decided_at)
}

/// Judging at `world.history.since` keeps `decided_at` inside the deadline
/// check, so the planted `UploadOutcome::NotStarted` reaches the match on
/// `outcome` at any clock reading.
pub(super) fn deferred_no_effect(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let since = world.history.since;
    judge_deferred_outcome(world, Some(UploadOutcome::NotStarted), since)
}

/// The control simulates a deferred upload reporting
/// `UploadOutcome::Published`, judged at the upload's issue time.
fn deferred_published(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let since = world.history.since;
    judge_deferred_outcome(world, Some(UploadOutcome::Published), since)
}

/// Ends the upload at the client and returns whether `decided_at`, the
/// time a step observed the upload's outcome, is within the deadline. Each
/// upload starts one wait when it begins. An observation after the
/// deadline fails the run.
pub(super) fn deferred_in_time(world: &mut Mixed<'_, '_, '_>, decided_at: u64) -> bool {
    let id = world.history.put.expect("a PUT");
    let _ = world.scene.clients[0].abandon(id);
    let _ = world.scene.clients[0].retire(id);
    if decided_at > world.history.since + super::super::WAIT_US {
        fail(
            world,
            Obligation::Resources,
            rule!("a deferred upload outlived its one deadline"),
        );
        return false;
    }
    true
}

fn judge_deferred_outcome(
    world: &mut Mixed<'_, '_, '_>,
    outcome: Option<UploadOutcome>,
    decided_at: u64,
) -> u64 {
    if !deferred_in_time(world, decided_at) {
        return 0;
    }
    match outcome {
        Some(UploadOutcome::Published) => {
            return fail(
                world,
                Obligation::History,
                rule!("a deferred upload published bytes its supplier never gave"),
            );
        }
        // The BEGIN reached the owner, so the deadline ends the upload as
        // unknown at the client or timed out by the owner.
        Some(UploadOutcome::Unknown | UploadOutcome::Failed(Status::TimedOut)) => {}
        _ => {
            return fail(
                world,
                Obligation::History,
                rule!("a deferred upload ended with an outcome its deadline cannot give"),
            );
        }
    }
    mark(world, "the deferred upload ended at its one deadline")
}

const I4_PUT_DEFERRED: [Step; 15] = [
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("deferred", always, stalled_beside_a),
    step("unrelated-get", active_get, unrelated_get),
    step("unrelated-read", old_decided, unrelated_read),
    step("deadline", put_decided, judge_deferred),
    step("incumbent-get", uploader_idle, fresh_get),
    step("incumbent-read", fresh_decided, incumbent_kept),
    step("healed-begin", uploader_idle, put_begin),
    step("healed-prepare", always, healed_prepare),
    step("healed-supply", always, put_supply),
    step("healed-result", put_decided, healed_published),
    step("qualified-get", uploader_idle, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const I4_PUT_DEFERRED_EXTENDED: [Step; 15] = replaced(
    I4_PUT_DEFERRED,
    "deadline",
    step("deadline-extended", put_decided, deferred_extended),
);

const I4_PUT_DEFERRED_NO_EFFECT: [Step; 15] = replaced(
    I4_PUT_DEFERRED,
    "deadline",
    step("deadline-no-effect", put_decided, deferred_no_effect),
);

const I4_PUT_DEFERRED_PUBLISHED: [Step; 15] = replaced(
    I4_PUT_DEFERRED,
    "deadline",
    step("deadline-published", put_decided, deferred_published),
);

const I4_DEFERRED_WITNESSES: &[&str] = &[
    "upload stalled before its DATA",
    "the deferred upload ended at its one deadline",
    "the incumbent stayed exact",
    "upload published",
    "qualified exact read",
    "unrelated work progressed",
];

/// A's first GET, issued after the count of uploads the owner began is
/// recorded.
pub(super) fn a_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.begun = world.scene.owner.put_report().begun;
    fresh_get(world, now)
}

/// Draining records leave two slots in A's share for A's first GET and
/// its pending upload.
pub(super) fn a_get_in_a_drained_share(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if !share_left_two(world, 0, now) {
        return STAY;
    }
    a_get(world, now)
}

fn upload_charged(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let begun = world.scene.owner.put_report().begun > world.history.begun;
    let pending = world
        .history
        .put
        .is_some_and(|id| world.scene.clients[0].put_outcome(id).is_none());
    if !begun || !pending {
        return 1;
    }
    mark(world, "the pending upload holds A's share")
}

fn a_over(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    match world.scene.clients[0].get(key(1), 0, 1 << 20, now, super::super::WAIT_US) {
        Ok(id) => {
            world.history.peer = Some(id);
            world.history.issued = now;
            mark(world, "A issued a GET past its share")
        }
        Err(_) => STAY,
    }
}

/// A's client decided the GET that `world.history.peer` names.
pub(super) fn a_over_decided(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .peer
        .is_some_and(|id| world.scene.clients[0].outcome(id).is_some())
}

fn a_capped(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_a_capped(world, now)
}

/// A control: A's refusal is judged as if observed two deadlines late.
fn a_capped_extended(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    judge_a_capped(world, now + 2 * super::super::WAIT_US)
}

fn judge_a_capped(world: &mut Mixed<'_, '_, '_>, decided_at: u64) -> u64 {
    let id = world.history.peer.take().expect("A's GET past its share");
    let outcome = world.collect_get(0, id);
    let _ = world.scene.clients[0].retire(id);
    if decided_at > world.history.issued + super::super::WAIT_US {
        return fail(
            world,
            Obligation::Resources,
            rule!("a GET past a peer's share outlived its one deadline"),
        );
    }
    if outcome != Some(Outcome::Pressure(Status::RequestPressure)) {
        return fail(
            world,
            Obligation::Resources,
            rule!("a GET past a peer's share ended without a typed pressure outcome"),
        );
    }
    mark(world, "A's GET past its share was refused typed")
}

fn b_read(world: &mut Mixed<'_, '_, '_>) -> (Option<Outcome>, Vec<u8>) {
    world.read(1);
    let get = world.gets[1].as_ref().expect("B's GET");
    (get.outcome, get.bytes.clone())
}

fn b_census(world: &Mixed<'_, '_, '_>, peer: PeerId) -> PeerCensus {
    world.scene.owner.peer_census(peer)
}

/// B's GET beside A's saturated share, issued at `now`.
fn b_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.b_issued = now;
    unrelated_get(world, now)
}

fn b_exact(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let read = b_read(world);
    b_charged(world, now, read, b_census)
}

/// A control: B's exact read is judged as if observed two deadlines late.
fn b_exact_extended(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let read = b_read(world);
    b_charged(world, now + 2 * super::super::WAIT_US, read, b_census)
}

fn b_timed_out(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let _ = b_read(world);
    let starved = (Some(Outcome::Failed(Status::TimedOut)), Vec::new());
    b_charged(world, now, starved, b_census)
}

fn b_globalized(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let read = b_read(world);
    b_charged(world, now, read, |world, _| {
        let [a, b] = [0, 1].map(|peer| world.scene.owner.peer_census(PeerId(peer)));
        PeerCensus {
            active: a.active + b.active,
            draining: a.draining + b.draining,
        }
    })
}

fn b_wrong_peer(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let read = b_read(world);
    b_charged(world, now, read, |world, peer| {
        world.scene.owner.peer_census(PeerId(1 - peer.0))
    })
}

/// A control: B's completed GET is read as charged to no peer while its
/// response is still retained.
fn b_uncharged(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let read = b_read(world);
    b_charged(world, now, read, |world, peer| match peer {
        PeerId(1) => PeerCensus::default(),
        peer => world.scene.owner.peer_census(peer),
    })
}

/// Judges B's read as observed at `decided_at`: it completed exactly within
/// one deadline of its issue, and each peer's charge stayed in its share.
fn b_charged(
    world: &mut Mixed<'_, '_, '_>,
    decided_at: u64,
    (outcome, bytes): (Option<Outcome>, Vec<u8>),
    charged: impl Fn(&Mixed<'_, '_, '_>, PeerId) -> PeerCensus,
) -> u64 {
    if decided_at > world.history.b_issued + super::super::WAIT_US {
        return fail(
            world,
            Obligation::Progress,
            rule!("an eligible peer's GET starved behind a saturated share"),
        );
    }
    if judge_peer_read(world, outcome, &bytes) == 0 {
        return 0;
    }
    let a = charged(world, PeerId(0));
    let b = charged(world, PeerId(1));
    let share = world.plan.peer_share();
    if a.active + a.draining > share || b.active + b.draining > 1 || a.active + a.draining == 0 {
        return fail(
            world,
            Obligation::Resources,
            rule!("a peer's share was charged with another peer's work"),
        );
    }
    // B's completed GET drains in B's share while the history holds the
    // transmit references its response rode on.
    if world.history.hold_nic && b.active + b.draining != 1 {
        return fail(
            world,
            Obligation::Resources,
            rule!("a retained GET left its peer's share before its release"),
        );
    }
    let pending = world
        .history
        .marks
        .contains(&"the pending upload holds A's share");
    let attempts = world.scene.owner.put_report().begun - world.history.begun;
    if pending && (attempts != 1 || a.active + a.draining != share) {
        return fail(
            world,
            Obligation::Resources,
            rule!("a peer's share was charged with another peer's work"),
        );
    }
    mark(world, "B progressed beside A's capped share");
    mark(world, "charges reconciled by peer")
}

const I5: [Step; 16] = [
    step("arm", always, arm),
    step("a-get", active_put, a_get_in_a_drained_share),
    step("a-read-held", read_held, mark_read_held),
    step("a-put-begin", active_put, put_begin),
    step("a-put-prepare", always, put_prepare),
    step("a-upload-charged", always, upload_charged),
    step("a-over", always, a_over),
    step("a-capped", a_over_decided, a_capped),
    step("b-get", active_get, b_get),
    step("b-read", old_decided, b_exact),
    step("release", always, release_everything),
    step("a-supply", always, put_supply),
    step("a-result", put_decided, put_published),
    step("qualified-get", uploader_idle, fresh_get),
    step("qualified-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const I5_A_CAPPED_LATE: [Step; 16] = replaced(
    I5,
    "a-capped",
    step("a-capped-late", a_over_decided, a_capped_extended),
);

const I5_GLOBALIZED: [Step; 16] = replaced(
    I5,
    "b-read",
    step("b-read-globalized", old_decided, b_globalized),
);

const I5_B_UNCHARGED: [Step; 16] = replaced(
    I5,
    "b-read",
    step("b-read-uncharged", old_decided, b_uncharged),
);

const I5_WRONG_PEER: [Step; 16] = replaced(
    I5,
    "b-read",
    step("b-read-wrong-peer", old_decided, b_wrong_peer),
);

const I5_B_LATE: [Step; 16] = replaced(
    I5,
    "b-read",
    step("b-read-late", old_decided, b_exact_extended),
);

const I5_B_TIMED_OUT: [Step; 16] = replaced(
    I5,
    "b-read",
    step("b-read-timed-out", old_decided, b_timed_out),
);

const I5_MASKED: [Step; 16] = replaced(
    replaced(
        replaced(
            replaced(
                I5,
                "a-put-begin",
                step("a-second-get", active_put, fresh_get),
            ),
            "a-put-prepare",
            step("a-prepare-removed", always, removed_step),
        ),
        "a-supply",
        step("a-supply-removed", always, removed_step),
    ),
    "a-result",
    step("a-result-removed", always, removed_step),
);

const I5_MASKED_READ: [Step; 16] = replaced(
    replaced(
        I5_MASKED,
        "qualified-get",
        step("qualified-get-removed", always, removed_step),
    ),
    "qualified-read",
    step("qualified-read-removed", always, removed_step),
);

const I5_WITNESSES: &[&str] = &[
    "old read held",
    "the pending upload holds A's share",
    "A issued a GET past its share",
    "A's GET past its share was refused typed",
    "B progressed beside A's capped share",
    "charges reconciled by peer",
    "upload published",
    "qualified exact read",
];

pub(super) fn unrelated_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.hold_reads = false;
    old_get(world, now)
}

pub(super) fn unrelated_read(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.read(1);
    let get = world.gets[1].as_ref().expect("the unrelated GET");
    let (outcome, bytes) = (get.outcome, get.bytes.clone());
    let consistent = match outcome {
        Some(Outcome::Complete) => world.history.allowed.contains(&bytes),
        Some(Outcome::Missing) => world.history.allowed.is_empty() && bytes.is_empty(),
        _ => false,
    };
    if !consistent {
        return fail(
            world,
            Obligation::Progress,
            rule!("unrelated work stalled or read bytes outside the visible versions"),
        );
    }
    mark(world, "unrelated work progressed")
}

fn allow(world: &mut Mixed<'_, '_, '_>, object: Vec<u8>) {
    world.history.allowed = vec![object];
}

/// I6: the storage counts a local fill's write right before the driver
/// submit, so a submit that unwinds leaves the slot holding one right while
/// the reservation is not marked written. The storage holds the abandoned
/// extent until the write's terminal or the proven stop, so an abort of that
/// fill returns and the owner keeps operating on its lost volume.
pub(super) fn i6_receive(world: &mut Mixed<'_, '_, '_>, unwinds: bool) -> u64 {
    let Some(mut fill) = fill(world.storage(), &key(2), VERSION_B_LEN) else {
        return STAY;
    };
    let object = version_b();
    let io = &mut crate::storage::WorkBudget::with_io(0, usize::MAX, usize::MAX);
    if unwinds {
        world.scene.control.unwind_next(Some(Unwind::Submit));
    }
    let received = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        world.scene.owner.receive_fill(&mut fill, &object, io)
    }));
    world.scene.control.unwind_next(None);
    let progress = world.scene.owner.fill_progress(&fill);
    let premise = progress.outstanding_commands == 1
        && if unwinds {
            received.is_err() && progress.submitted_units == 0
        } else {
            received.is_ok_and(|taken| taken == Ok(object.len())) && progress.submitted_units > 0
        };
    world.history.fill = Some(fill);
    let witness = if unwinds {
        "the first write's submit unwound"
    } else {
        "the first write submitted"
    };
    if !premise {
        world.first.record(Failure::Unsuccessful(witness));
        return 0;
    }
    mark(world, witness)
}

fn i6_receive_unwound(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i6_receive(world, true)
}

fn i6_receive_submitted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i6_receive(world, false)
}

/// Aborts the kept fill while its one write command is still counted.
pub(super) fn i6_abort(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let fill = world.history.fill.take().expect("a kept fill");
    let aborted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fill.abort()));
    if aborted.is_err() {
        return fail(
            world,
            Obligation::Contain,
            rule!("an abort with a write outstanding unwound"),
        );
    }
    mark(world, "the fill aborted and returned")
}

const I6_UNWOUND: [Step; 3] = [
    step("receive-unwound", always, i6_receive_unwound),
    step("abort", always, i6_abort),
    JUDGE,
];

const I6_SUBMITTED: [Step; 3] = [
    step("receive-submitted", always, i6_receive_submitted),
    step("abort", always, i6_abort),
    JUDGE,
];

const I6_UNWOUND_WITNESSES: &[&str] = &[
    "the first write's submit unwound",
    "the fill aborted and returned",
];

const I6_SUBMITTED_WITNESSES: &[&str] =
    &["the first write submitted", "the fill aborted and returned"];

const I6: &[Obligation] = &[Obligation::Contain];

/// I7: an answer the owner gives on a fresh wire identity settles that
/// identity. A refused BEGIN, a refused GET and an `UnknownOutcome` to a
/// CANCEL that overtook its BEGIN each settle the client once the answer
/// arrives; a retransmission carrying the same identity that the owner
/// admitted meanwhile would hold the peer's share, a slot and the key's fill
/// attempt until its deadline with no client to drive it. Each history
/// delays the answer behind the client's retransmission and judges the
/// identity's wire row once the client settled.
pub(super) fn i7_rules_on(world: &mut Mixed<'_, '_, '_>, net: usize, rules: Vec<Rule>) {
    let taps = [rules.len()];
    let chain = Chain::new(rules, &taps, &MANIFEST).expect("a bounded chain");
    world.scene.nets[net].borrow_mut().set_rules(chain);
}

pub(super) fn toward_client(kind: Kind) -> Selector {
    Selector::All(vec![Selector::Kind(kind), Selector::Toward(CLIENT)])
}

/// The refusal's ERROR reaches the client after its BEGIN retries, and the
/// AUTHORITY those retries earn after the ERROR.
fn i7_delay_answers(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i7_rules_on(
        world,
        0,
        vec![
            Rule::new(toward_client(Kind::PutError), Effect::Delay(300)),
            Rule::new(toward_client(Kind::PutAuthority), Effect::Delay(600)),
        ],
    );
    mark(world, "the refusal and the admission delayed")
}

fn i7_prompt_answers(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i7_rules_on(world, 0, Vec::new());
    mark(world, "the refusal and the admission delivered promptly")
}

/// Client 0's second PUT beside its stalled first one, its wire identity
/// kept for the row judged after its release.
fn i7_second_put(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let Ok(id) = world.scene.clients[0].put(
        key(2),
        crate::storage::CacheVersion(0),
        now,
        super::super::WAIT_US,
    ) else {
        return STAY;
    };
    world.plan.puts -= 1;
    put_attempt(world, id);
    world.history.peer = Some(id);
    world.history.since = now;
    mark(world, "a second upload met the peer's upload share")
}

fn i7_put_decided(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .peer
        .is_some_and(|id| world.scene.clients[0].put_outcome(id).is_some())
}

/// Microseconds after the client settled before its identity's row is
/// judged: past the delayed admission's arrival and the client's last retry.
const I7_QUIET_US: u64 = 80_000;

fn i7_settle(world: &mut Mixed<'_, '_, '_>, now: u64, witness: &'static str) -> u64 {
    world.history.deadline = now + I7_QUIET_US;
    world.history.wake = Some(world.history.deadline + 1);
    mark(world, witness)
}

fn i7_second_refused(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let id = world.history.peer.expect("the second PUT");
    let outcome = world.collect_put(id);
    let _ = world.scene.clients[0].retire(id);
    if outcome != Some(UploadOutcome::Failed(Status::RequestPressure)) {
        world.first.record(Failure::Unsuccessful(
            "the upload past its share was refused typed",
        ));
        return 0;
    }
    i7_settle(world, now, "the upload past its share was refused typed")
}

fn i7_quiet(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    now > world.history.deadline
}

/// The wire identity client `actor`'s request `id` carried, kept at issue.
fn kept_attempt(world: &Mixed<'_, '_, '_>, actor: usize, id: RequestId) -> RequestId {
    RequestId::from_wire(kept_wire(world, actor, id).expect("the request's wire was kept"))
}

/// Keeps the wire identity client 0's upload `id` carries, read while the
/// upload is live, so steps after its retirement can still name it.
fn put_attempt(world: &mut Mixed<'_, '_, '_>, id: RequestId) {
    let wire = world.scene.clients[0]
        .put_wire(id)
        .expect("a live upload names its wire");
    world.history.attempts.push((0, id, wire));
}

/// Judges the settled request's wire row on peer `peer`: the client holds no
/// request for it, and the row binds no attempt at its generation. A row
/// bound at that generation is the admitted retransmission. A row whose
/// watermark is below that generation never settled it and leaves the
/// history unsuccessful.
fn i7_row(
    world: &mut Mixed<'_, '_, '_>,
    peer: PeerId,
    wire: RequestId,
    held: bool,
    rule: RuleText,
    witness: &'static str,
) -> u64 {
    if held {
        world.first.record(Failure::Unsuccessful(
            "the client retired the settled request",
        ));
        return 0;
    }
    let row = world
        .scene
        .owner
        .request_slot(peer, wire.slot())
        .unwrap_or_default();
    if row.watermark == Some(wire.generation()) && row.active.is_some() {
        return fail(world, Obligation::Resources, rule);
    }
    if row
        .watermark
        .is_none_or(|settled| settled < wire.generation())
    {
        world.first.record(Failure::Unsuccessful(witness));
        return 0;
    }
    mark(world, witness)
}

fn i7_put_row(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.peer.take().expect("the PUT");
    let wire = kept_attempt(world, 0, id);
    let held = world.scene.clients[0].put_wire(id).is_some();
    i7_row(
        world,
        PeerId(0),
        wire,
        held,
        rule!("a settled upload's row held an admitted attempt"),
        "the settled upload left no admitted attempt",
    )
}

const I7_BEGIN_DELAYED: [Step; 10] = [
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("first-stalled", always, stalled),
    step("delay", always, i7_delay_answers),
    step("second-put", active_put, i7_second_put),
    step("first-supply", always, put_supply),
    step("first-result", put_decided, put_published),
    step("second-refused", i7_put_decided, i7_second_refused),
    step("row", i7_quiet, i7_put_row),
    JUDGE,
];

const I7_BEGIN_PROMPT: [Step; 10] = replaced(
    I7_BEGIN_DELAYED,
    "delay",
    step("prompt", always, i7_prompt_answers),
);

const I7_BEGIN_DELAYED_WITNESSES: &[&str] = &[
    "upload stalled before its DATA",
    "the refusal and the admission delayed",
    "a second upload met the peer's upload share",
    "upload published",
    "the upload past its share was refused typed",
    "the settled upload left no admitted attempt",
];

const I7_BEGIN_PROMPT_WITNESSES: &[&str] = &[
    "upload stalled before its DATA",
    "the refusal and the admission delivered promptly",
    "a second upload met the peer's upload share",
    "upload published",
    "the upload past its share was refused typed",
    "the settled upload left no admitted attempt",
];

/// The BEGIN reaches the owner after the CANCEL sent behind it.
fn i7_delay_begin(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let begin = Selector::All(vec![
        Selector::Kind(Kind::PutBegin),
        Selector::Toward(OWNER_SIDE),
    ]);
    i7_rules_on(world, 0, vec![Rule::new(begin, Effect::Delay(100))]);
    mark(world, "the BEGIN delayed behind its CANCEL")
}

fn i7_prompt_begin(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i7_rules_on(world, 0, Vec::new());
    mark(world, "the BEGIN delivered ahead of its CANCEL")
}

fn i7_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let Ok(id) = world.scene.clients[0].put(
        key(2),
        crate::storage::CacheVersion(0),
        now,
        super::super::WAIT_US,
    ) else {
        return STAY;
    };
    world.plan.puts -= 1;
    put_attempt(world, id);
    world.history.peer = Some(id);
    world.history.since = now;
    mark(world, "upload begun")
}

/// The link toward the owner carried the BEGIN, so a CANCEL sent now
/// follows a BEGIN the client has already handed off.
fn i7_begin_sent(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.scene.nets[0]
        .borrow()
        .rules()
        .captures()
        .iter()
        .any(|capture| capture.kind == Some(Kind::PutBegin) && capture.toward == OWNER_SIDE)
}

fn i7_cancel(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.peer.expect("the PUT");
    world.scene.clients[0].cancel(id);
    mark(world, "the upload cancelled in Begin")
}

fn i7_cancelled(world: &mut Mixed<'_, '_, '_>, now: u64, unknown: bool) -> u64 {
    let id = world.history.peer.expect("the PUT");
    let outcome = world.collect_put(id);
    let witness = if unknown {
        "the cancel was answered unknown"
    } else {
        "the cancel ended the upload"
    };
    if unknown && outcome != Some(UploadOutcome::Unknown) {
        world.first.record(Failure::Unsuccessful(witness));
        return 0;
    }
    let _ = world.scene.clients[0].abandon(id);
    let _ = world.scene.clients[0].retire(id);
    i7_settle(world, now, witness)
}

fn i7_cancelled_unknown(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i7_cancelled(world, now, true)
}

fn i7_cancelled_ended(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i7_cancelled(world, now, false)
}

const I7_CANCEL_DELAYED: [Step; 6] = [
    step("delay-begin", always, i7_delay_begin),
    step("put-begin", active_put, i7_begin),
    step("cancel", i7_begin_sent, i7_cancel),
    step("settled", i7_put_decided, i7_cancelled_unknown),
    step("row", i7_quiet, i7_put_row),
    JUDGE,
];

const I7_CANCEL_PROMPT: [Step; 6] = replaced(
    replaced(
        I7_CANCEL_DELAYED,
        "delay-begin",
        step("prompt-begin", always, i7_prompt_begin),
    ),
    "settled",
    step("settled-ended", i7_put_decided, i7_cancelled_ended),
);

const I7_CANCEL_DELAYED_WITNESSES: &[&str] = &[
    "the BEGIN delayed behind its CANCEL",
    "upload begun",
    "the upload cancelled in Begin",
    "the cancel was answered unknown",
    "the settled upload left no admitted attempt",
];

const I7_CANCEL_PROMPT_WITNESSES: &[&str] = &[
    "the BEGIN delivered ahead of its CANCEL",
    "upload begun",
    "the upload cancelled in Begin",
    "the cancel ended the upload",
    "the settled upload left no admitted attempt",
];

fn i7_hold_reads(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.hold_reads = true;
    mark(world, "reads held")
}

fn i7_share_held(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    world.scene.owner.peer_census(PeerId(1)).active >= 2 && reads_held(world, now)
}

/// The history holds the reads to keep the peer's share full until the
/// owner records a peer-pressure refusal, or until the client decided the
/// GET past the share: an owner that admits that GET leaves it to its wait,
/// and the run then ends under the premise that names the refusal.
pub(super) fn share_refused(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    world.scene.owner.serve_report().refused_pressure.peer > 0 || i7_get_decided(world, now)
}

/// Client 1's GET past its saturated share; with `delayed`, its refusal
/// reaches the client after its GET retries and the START those retries
/// earn after the refusal.
fn i7_third_get(world: &mut Mixed<'_, '_, '_>, now: u64, delayed: bool) -> u64 {
    let Ok(id) = world.scene.clients[1].get(key(1), 0, 1 << 20, now, super::super::WAIT_US) else {
        return STAY;
    };
    let wire = world.scene.clients[1]
        .get_wire(id)
        .expect("a live GET names its wire");
    world.history.attempts.push((1, id, wire));
    world.history.peer = Some(id);
    world.history.since = now;
    if delayed {
        let start = Selector::All(vec![
            Selector::Kind(Kind::Start),
            Selector::Request(wire),
            Selector::Toward(CLIENT),
        ]);
        i7_rules_on(
            world,
            1,
            vec![
                Rule::new(toward_client(Kind::Error), Effect::Delay(300)),
                Rule::new(start, Effect::Delay(600)),
            ],
        );
        return mark(
            world,
            "a GET past the share issued, its refusal and START delayed",
        );
    }
    mark(world, "a GET past the share issued")
}

fn i7_third_get_delayed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i7_third_get(world, now, true)
}

fn i7_third_get_prompt(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i7_third_get(world, now, false)
}

fn i7_get_decided(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .peer
        .is_some_and(|id| world.scene.clients[1].outcome(id).is_some())
}

fn i7_third_refused(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let id = world.history.peer.expect("the third GET");
    let outcome = world.collect_get(1, id);
    let _ = world.scene.clients[1].retire(id);
    if outcome != Some(Outcome::Pressure(Status::RequestPressure)) {
        world.first.record(Failure::Unsuccessful(
            "the GET past the share was refused typed",
        ));
        return 0;
    }
    i7_settle(world, now, "the GET past the share was refused typed")
}

fn i7_get_row(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.peer.take().expect("the third GET");
    let wire = kept_attempt(world, 1, id);
    let held = world.scene.clients[1].get_wire(id).is_some();
    i7_row(
        world,
        PeerId(1),
        wire,
        held,
        rule!("a settled GET's row held an admitted request"),
        "the settled GET left no admitted request",
    )
}

const I7_GET_DELAYED: [Step; 7] = [
    step("hold-reads", always, i7_hold_reads),
    step("saturate", active_get, saturate),
    step("third-get", i7_share_held, i7_third_get_delayed),
    step("release-reads", share_refused, release_reads),
    step("third-refused", i7_get_decided, i7_third_refused),
    step("row", i7_quiet, i7_get_row),
    JUDGE,
];

const I7_GET_PROMPT: [Step; 7] = replaced(
    I7_GET_DELAYED,
    "third-get",
    step("third-get-prompt", i7_share_held, i7_third_get_prompt),
);

const I7_GET_DELAYED_WITNESSES: &[&str] = &[
    "reads held",
    "share saturated",
    "a GET past the share issued, its refusal and START delayed",
    "the GET past the share was refused typed",
    "the settled GET left no admitted request",
];

const I7_GET_PROMPT_WITNESSES: &[&str] = &[
    "reads held",
    "share saturated",
    "a GET past the share issued",
    "the GET past the share was refused typed",
    "the settled GET left no admitted request",
];

const I7: &[Obligation] = &[Obligation::Resources];

/// I8: the client's next request on the wire slot of an upload the owner
/// ended is admitted on the peer's share and table room, whether or not the
/// upload's device write has returned. The history cancels an upload whose
/// DATA the owner accepted, holds its write, waits for the owner's PUT ERROR
/// to end the upload at the client, and issues a GET that takes the ended
/// upload's slot at a higher generation; the GET reads the resident version
/// exactly. `i8-get-after-upload-drained` issues the same GET after the
/// write drained.
fn i8_hold_writes(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.history.hold_writes = true;
    mark(world, "holds armed")
}

/// The wire identity the ended upload's frames carried.
fn i8_upload_wire(world: &Mixed<'_, '_, '_>) -> RequestId {
    kept_attempt(world, 0, world.history.put.expect("a PUT"))
}

/// The device still holds every write the history held.
fn i8_write_held(world: &Mixed<'_, '_, '_>) -> bool {
    !world.history.writes.is_empty() && writes_pending(world)
}

/// Whether the ended upload still drains behind the write the history
/// holds: its wire slot's watermark is the upload's generation, its peer
/// holds that one draining request, none active and room in its share, and
/// the device still holds every write the history held. Whether the slot
/// still binds the upload is what the GET judges, so the premise leaves it
/// out.
fn i8_draining(world: &Mixed<'_, '_, '_>) -> bool {
    let wire = i8_upload_wire(world);
    let row = world
        .scene
        .owner
        .request_slot(PeerId(0), wire.slot())
        .unwrap_or_default();
    let census = world.scene.owner.peer_census(PeerId(0));
    let share = world
        .plan
        .share
        .unwrap_or(super::super::OWNER.peer_requests);
    row.watermark == Some(wire.generation())
        && (census.active, census.draining) == (0, 1)
        && census.active + census.draining < share
        && i8_write_held(world)
}

/// The client ended the upload on the owner's PUT ERROR, which it judges
/// once, the first time the step runs; the step stays until the client can
/// retire the upload.
fn i8_ended(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    if kept_wire(world, 0, id).is_none() {
        if world.collect_put(id) != Some(UploadOutcome::Failed(Status::Cancelled)) {
            world.first.record(Failure::Unsuccessful(
                "the owner's PUT ERROR ended the cancelled upload at its client",
            ));
            return 0;
        }
        put_attempt(world, id);
    }
    if !i8_draining(world) {
        world.first.record(Failure::Unsuccessful(
            "the ended upload was still draining behind its held write",
        ));
        return 0;
    }
    if !world.scene.clients[0].retire(id) {
        return STAY;
    }
    mark(
        world,
        "the owner's PUT ERROR ended the cancelled upload at its client",
    )
}

fn i8_get(world: &mut Mixed<'_, '_, '_>, now: u64, drained: bool) -> u64 {
    let (premise, formed) = if drained {
        (
            "the ended upload drained before the GET",
            upload_drained(world, now),
        )
    } else {
        (
            "the ended upload's write was held at the GET",
            i8_draining(world),
        )
    };
    if !formed {
        world.first.record(Failure::Unsuccessful(premise));
        return 0;
    }
    if fresh_get(world, now) == STAY {
        return STAY;
    }
    let id = *world.history.ids.last().expect("the GET");
    let old = i8_upload_wire(world);
    let wire = RequestId::from_wire(attempt(world, 0, id));
    if wire.slot() != old.slot() || wire.generation() <= old.generation() {
        world.first.record(Failure::Unsuccessful(
            "the GET took the ended upload's wire slot at a higher generation",
        ));
        return 0;
    }
    mark(world, premise);
    mark(
        world,
        "the GET took the ended upload's wire slot at a higher generation",
    )
}

fn i8_get_draining(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i8_get(world, now, false)
}

fn i8_get_drained(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i8_get(world, now, true)
}

/// Judges the GET on the ended upload's wire slot: the owner admits it and
/// it reads the resident version exactly. A `RequestPressure` refusal while
/// the slot's row still binds a request and records the GET's generation as
/// refused is the binding's refusal, the Progress violation; every other
/// decided ending is judged against the resident version.
fn i8_read(world: &mut Mixed<'_, '_, '_>, drained: bool) -> u64 {
    let id = *world.history.ids.last().expect("the GET");
    if !drained && !i8_write_held(world) {
        let _ = world.collect_get(0, id);
        world.first.record(Failure::Unsuccessful(
            "the ended upload's write stayed held until the GET decided",
        ));
        return 0;
    }
    let wire = kept_attempt(world, 0, id);
    match world.scene.clients[0].outcome(id) {
        Some(Outcome::Pressure(Status::RequestPressure)) => {
            let row = world
                .scene
                .owner
                .request_slot(PeerId(0), wire.slot())
                .unwrap_or_default();
            if row.active.is_some() && row.refused == Some(wire.generation()) {
                let _ = world.collect_get(0, id);
                let _ = world.scene.clients[0].retire(id);
                return fail(
                    world,
                    Obligation::Progress,
                    rule!(
                        "a request on an ended upload's wire slot was refused while its write drained"
                    ),
                );
            }
        }
        Some(Outcome::Complete) => {
            mark(
                world,
                "the GET on the ended upload's wire slot was admitted",
            );
        }
        _ => {}
    }
    fresh_exact_of(world, &version_a())
}

fn i8_read_draining(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i8_read(world, false)
}

fn i8_read_drained(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i8_read(world, true)
}

/// Both I8 histories end the same upload the same way before they differ.
const I8_ENDED: [Step; 7] = [
    step("hold-writes", always, i8_hold_writes),
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("write-held", write_held, mark_write_held),
    step("cancel-put", always, cancel_put),
    step("ended", put_decided, i8_ended),
];

const I8_DRAINING: [Step; 12] = joined(
    I8_ENDED,
    [
        step("get", active_put, i8_get_draining),
        step("read", fresh_decided, i8_read_draining),
        step("release", always, release_device),
        step("drained", upload_drained, mark_drained),
        JUDGE,
    ],
);

const I8_DRAINED: [Step; 12] = joined(
    I8_ENDED,
    [
        step("release", always, release_device),
        step("drained", upload_drained, mark_drained),
        step("get", active_put, i8_get_drained),
        step("read", fresh_decided, i8_read_drained),
        JUDGE,
    ],
);

const I8_DRAINING_WITNESSES: &[&str] = &[
    "upload DATA supplied",
    "owner write held",
    "upload cancelled with its DATA accepted",
    "the owner's PUT ERROR ended the cancelled upload at its client",
    "the ended upload's write was held at the GET",
    "the GET took the ended upload's wire slot at a higher generation",
    "the GET on the ended upload's wire slot was admitted",
    "qualified exact read",
    "the cancelled request drained after its terminal",
];

const I8_DRAINED_WITNESSES: &[&str] = &[
    "upload DATA supplied",
    "owner write held",
    "upload cancelled with its DATA accepted",
    "the owner's PUT ERROR ended the cancelled upload at its client",
    "the cancelled request drained after its terminal",
    "the ended upload drained before the GET",
    "the GET took the ended upload's wire slot at a higher generation",
    "the GET on the ended upload's wire slot was admitted",
    "qualified exact read",
];

const I8: &[Obligation] = &[Obligation::Progress, Obligation::History];

/// I9: a GET the owner refused on a wire slot that still bound a cancelled
/// GET is never admitted, also when the link lost the refusal's one ERROR
/// and the slot then freed: the owner drops the client's retransmissions,
/// the client ends at its own deadline, the owner admits no GET after the
/// successor was issued, and the slot's row keeps the refused generation
/// as its watermark with no bound request. The history holds the cancelled
/// GET's read, loses the successor's first ERROR toward the client and
/// releases the read. `i9-busy-refusal-delivered` runs the same steps over
/// a link that delivers the ERROR, where the client ends with the typed
/// refusal.
///
/// The step that arms I9 waits for this: the owner ended the GET the scene's
/// setup issued for each client, whose wire slot then holds that GET's
/// generation as its watermark and binds no request.
pub(super) fn i9_refresh_ended(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    (0..world.scene.clients.len()).all(|client| {
        let wire = RequestId::from_wire(world.scene.template(client).request);
        world
            .scene
            .owner
            .request_slot(PeerId(client as u16), wire.slot())
            .is_some_and(|row| row.watermark == Some(wire.generation()) && row.active.is_none())
    })
}

/// Frames of `kind` the tap on the GET client's link saw toward `toward`,
/// counted by whether the link dropped them.
fn i9_captured(world: &Mixed<'_, '_, '_>, kind: Kind, toward: usize, dropped: bool) -> usize {
    world.scene.nets[1]
        .borrow()
        .rules()
        .captures()
        .iter()
        .filter(|capture| {
            capture.kind == Some(kind)
                && capture.toward == toward
                && capture.decision.drop.is_some() == dropped
        })
        .count()
}

/// The wire identities of the cancelled GET and of its successor.
fn i9_wires(world: &Mixed<'_, '_, '_>) -> (RequestId, RequestId) {
    let old = world.gets[1].as_ref().expect("the cancelled GET").id;
    let new = *world.history.ids.last().expect("the successor");
    (kept_attempt(world, 1, old), kept_attempt(world, 1, new))
}

/// The successor's wait: one retry interval after its second
/// retransmission. An unanswered GET retransmits `retry_wait(retry_us, 0)`
/// after its issue and `retry_wait(retry_us, 1)` after that, so the
/// successor sends two retransmissions and ends `TimedOut` before a third.
fn i9_wait_us() -> u64 {
    let retry_us = client_config(1).fetch.retry_us;
    let second_retransmission = retry_wait(retry_us, 0) + retry_wait(retry_us, 1);
    second_retransmission + retry_us
}

const WITHHELD: u64 = 1 << 40;

const CANCEL_WITHHELD: &str = "the link withheld the cancelled GET's CANCEL";
const CANCEL_DELIVERED: &str = "the withheld CANCEL reached the owner behind the refusal";
const CANCEL_FREED: &str = "the CANCEL freed the slot with its read held";

fn in_flight(world: &Mixed<'_, '_, '_>, kind: Kind, wire: RequestId) -> usize {
    let crc = crate::storage::Crc32c::detect();
    let mut found = 0;
    world.scene.nets[1]
        .borrow_mut()
        .retain(OWNER_SIDE, |bytes| {
            if let Ok(frame) = crate::net::frame::parse(crc, bytes, false)
                && frame.header().kind == kind
                && frame.header().request == wire.wire()
            {
                found += 1;
            }
            true
        });
    found
}

fn redeliver(world: &Mixed<'_, '_, '_>, kind: Kind, wire: RequestId) -> bool {
    let crc = crate::storage::Crc32c::detect();
    let mut taken = None;
    let mut net = world.scene.nets[1].borrow_mut();
    net.retain(OWNER_SIDE, |bytes| {
        let Ok(frame) = crate::net::frame::parse(crc, bytes, false) else {
            return true;
        };
        if frame.header().request != wire.wire() {
            return true;
        }
        if frame.header().kind == kind && taken.is_none() {
            taken = Some(bytes.to_vec());
        }
        false
    });
    let Some(bytes) = taken else {
        return false;
    };
    net.inject(OWNER_SIDE, &bytes);
    true
}

fn i9_cancel(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let old = world.gets[1].as_ref().expect("the old GET").id;
    let cancel = Selector::All(vec![
        Selector::Kind(Kind::Cancel),
        Selector::Request(attempt(world, 1, old)),
        Selector::Toward(OWNER_SIDE),
    ]);
    i7_rules_on(world, 1, vec![Rule::new(cancel, Effect::Delay(WITHHELD))]);
    cancel_old(world, now)
}

fn i9_cancel_in_flight(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    let old = world.gets[1].as_ref().expect("the old GET").id;
    kept_wire(world, 1, old)
        .is_some_and(|wire| in_flight(world, Kind::Cancel, RequestId::from_wire(wire)) >= 1)
}

fn i9_cancel_withheld(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let serving = !cancel_ended(world);
    premised(world, serving, CANCEL_WITHHELD)
}

fn i9_deliver_cancel(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (old, _) = i9_wires(world);
    let delivered = redeliver(world, Kind::Cancel, old);
    premised(world, delivered, CANCEL_DELIVERED)
}

fn i9_cancel_landed(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    cancel_ended(world)
}

fn i9_cancel_freed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (_, new) = i9_wires(world);
    let row = world
        .scene
        .owner
        .request_slot(PeerId(1), new.slot())
        .unwrap_or_default();
    let freed = row.active.is_none()
        && row.watermark == Some(new.generation())
        && world.scene.control.outstanding() > 0;
    premised(world, freed, CANCEL_FREED)
}

/// The successor GET on the cancelled GET's wire slot, issued while the
/// slot's row still binds the cancelled GET at its generation, over a link
/// that drops the first `lost` of the successor's ERRORs; `None` drops none.
/// The step keeps the owner's count of admitted GETs, which the judgment
/// requires unchanged.
fn i9_successor(world: &mut Mixed<'_, '_, '_>, now: u64, lost: Option<u32>) -> u64 {
    let old = world.gets[1].as_ref().expect("the cancelled GET").id;
    let old_wire = RequestId::from_wire(attempt(world, 1, old));
    let row = world
        .scene
        .owner
        .request_slot(PeerId(1), old_wire.slot())
        .unwrap_or_default();
    if row.active.is_none() || row.watermark != Some(old_wire.generation()) {
        world.first.record(Failure::Unsuccessful(
            "the cancelled GET kept its wire slot bound",
        ));
        return 0;
    }
    let issued = successor_get_named(world, now, i9_wait_us(), |id, _| id);
    if issued == STAY || issued == 0 {
        return issued;
    }
    if !world
        .history
        .marks
        .contains(&"successor reused the slot at a higher generation")
    {
        world.first.record(Failure::Unsuccessful(
            "successor reused the slot at a higher generation",
        ));
        return 0;
    }
    let (_, new) = i9_wires(world);
    let rules = lost.map_or_else(Vec::new, |take| {
        let refusal = Selector::All(vec![
            toward_client(Kind::Error),
            Selector::Request(new.wire()),
        ]);
        vec![Rule::new(refusal, Effect::Drop).window(0, take)]
    });
    i7_rules_on(world, 1, rules);
    world.history.admitted = world.scene.owner.serve_report().requests;
    mark(world, "the cancelled GET kept its wire slot bound")
}

fn i9_successor_lost(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i9_successor(world, now, Some(1))
}

fn i9_successor_delivered(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i9_successor(world, now, None)
}

/// The owner recorded the successor's generation as refused on the slot
/// the cancelled GET still binds.
fn i9_refused_bound(world: &Mixed<'_, '_, '_>) -> bool {
    let (old, new) = i9_wires(world);
    let row = world
        .scene
        .owner
        .request_slot(PeerId(1), new.slot())
        .unwrap_or_default();
    row.active.is_some()
        && row.watermark == Some(old.generation())
        && row.refused == Some(new.generation())
}

fn i9_refusal_lost(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    i9_refused_bound(world) && i9_captured(world, Kind::Error, CLIENT, true) >= 1
}

fn i9_refusal_sent(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    i9_refused_bound(world) && i9_captured(world, Kind::Error, CLIENT, false) >= 1
}

fn i9_mark_lost(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, "the link lost the successor's first ERROR");
    mark(world, "the bound slot refused the successor's generation")
}

fn i9_mark_sent(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    mark(world, "the link delivered the successor's ERROR");
    mark(world, "the bound slot refused the successor's generation")
}

/// The owner holds nothing for the GET client and its slot is free at the
/// successor's generation: the device holds no command, the peer holds no
/// request, and the slot's row keeps the successor's generation as its
/// watermark with no bound request.
fn i9_idle(world: &Mixed<'_, '_, '_>) -> bool {
    let (_, new) = i9_wires(world);
    let row = world
        .scene
        .owner
        .request_slot(PeerId(1), new.slot())
        .unwrap_or_default();
    let census = world.scene.owner.peer_census(PeerId(1));
    world.scene.control.outstanding() == 0
        && census.active + census.draining == 0
        && row.active.is_none()
        && row.watermark == Some(new.generation())
}

/// The cancelled GET drained and its slot freed at the successor's
/// generation. The GET frames the link carried toward the owner so far are
/// the baseline the judge counts retransmissions from.
fn i9_healed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if !i9_idle(world) {
        world.first.record(Failure::Unsuccessful(
            "the cancelled GET drained and freed its wire slot",
        ));
        return 0;
    }
    world.history.carried = i9_captured(world, Kind::Get, OWNER_SIDE, false) as u64;
    mark(world, "the cancelled GET drained and freed its wire slot")
}

/// [`i9_healed`] for a link that loses the refusal: the successor is still
/// undecided and the link delivered it no ERROR when its slot freed, so
/// every later retransmission meets the freed slot.
fn i9_healed_unanswered(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let id = *world.history.ids.last().expect("the successor");
    if world.collect_get(1, id).is_some() || i9_captured(world, Kind::Error, CLIENT, false) != 0 {
        world.first.record(Failure::Unsuccessful(
            "the successor was unanswered when its slot freed",
        ));
        return 0;
    }
    mark(world, "the successor was unanswered when its slot freed");
    i9_healed(world, now)
}

/// Judges the decided successor: an owner that admitted a GET since the
/// successor was issued, binds a request on the successor's slot, or
/// completed the successor admitted the refused identity, a Resources
/// violation. Otherwise the successor ended with `expected`, the outcome
/// its link leaves it; any other outcome leaves the history unsuccessful.
fn i9_judge(world: &mut Mixed<'_, '_, '_>, expected: Outcome) -> u64 {
    let id = *world.history.ids.last().expect("the successor");
    let outcome = world.collect_get(1, id);
    let _ = world.scene.clients[1].retire(id);
    let (_, new) = i9_wires(world);
    let bound = world
        .scene
        .owner
        .request_slot(PeerId(1), new.slot())
        .is_some_and(|row| row.active.is_some());
    let admitted = world.scene.owner.serve_report().requests != world.history.admitted;
    if admitted || bound || outcome == Some(Outcome::Complete) {
        return fail(
            world,
            Obligation::Resources,
            rule!("a settled GET's row held an admitted request"),
        );
    }
    if outcome != Some(expected) {
        world.first.record(Failure::Unsuccessful(
            "the refused successor ended unadmitted",
        ));
        return 0;
    }
    mark(world, "the refused successor ended unadmitted")
}

/// The successor whose refusal the link lost ends at its own deadline: at
/// least two of its retransmissions reached the owner after its slot
/// freed, and the link delivered it no ERROR. A run short of either leaves
/// the history unsuccessful once the admission judgment passed.
fn i9_judge_lost(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let resent = i9_captured(world, Kind::Get, OWNER_SIDE, false) as u64;
    let answered = i9_captured(world, Kind::Error, CLIENT, false);
    let formed = answered == 0 && resent >= world.history.carried + 2;
    if formed {
        mark(world, "the successor's retransmissions reached the owner");
    }
    let judged = i9_judge(world, Outcome::Failed(Status::TimedOut));
    if judged != 0 && !formed {
        world.first.record(Failure::Unsuccessful(
            "the successor's retransmissions reached the owner",
        ));
        return 0;
    }
    judged
}

/// The successor whose refusal the link delivered ends with it.
fn i9_judge_delivered(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i9_judge(world, Outcome::Pressure(Status::RequestPressure))
}

/// The refused identity's row keeps its generation as the watermark and
/// binds no request once its client retired it: no retransmission was
/// admitted.
fn i9_row(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = *world.history.ids.last().expect("the successor");
    let (_, new) = i9_wires(world);
    let held = world.scene.clients[1].get_wire(id).is_some();
    i7_row(
        world,
        PeerId(1),
        new,
        held,
        rule!("a settled GET's row held an admitted request"),
        "the settled GET left no admitted request",
    )
}

const I9_LOST: [Step; 15] = [
    step("hold-reads", i9_refresh_ended, i7_hold_reads),
    step("old-get", active_get, old_get),
    step("old-read-held", read_held, mark_read_held),
    step("cancel", always, i9_cancel),
    step("cancel-withheld", i9_cancel_in_flight, i9_cancel_withheld),
    step("successor-get", active_get, i9_successor_lost),
    step("refused", i9_refusal_lost, i9_mark_lost),
    step("deliver-cancel", always, i9_deliver_cancel),
    step("cancel-freed", i9_cancel_landed, i9_cancel_freed),
    step("release-old-read", always, release_reads),
    step("drained", drained, mark_drained),
    step("healed", always, i9_healed_unanswered),
    step("successor-decided", successor_decided, i9_judge_lost),
    step("row", always, i9_row),
    JUDGE,
];

const I9_DELIVERED: [Step; 15] = replaced(
    replaced(
        replaced(
            replaced(
                I9_LOST,
                "successor-get",
                step("successor-get", active_get, i9_successor_delivered),
            ),
            "refused",
            step("refused", i9_refusal_sent, i9_mark_sent),
        ),
        "healed",
        step("healed", always, i9_healed),
    ),
    "successor-decided",
    step("successor-decided", successor_decided, i9_judge_delivered),
);

const I9_LOST_WITNESSES: &[&str] = &[
    "old read held",
    "held read cancelled",
    CANCEL_WITHHELD,
    "successor reused the slot at a higher generation",
    "the cancelled GET kept its wire slot bound",
    "the link lost the successor's first ERROR",
    "the bound slot refused the successor's generation",
    CANCEL_DELIVERED,
    CANCEL_FREED,
    "the cancelled request drained after its terminal",
    "the successor was unanswered when its slot freed",
    "the cancelled GET drained and freed its wire slot",
    "the successor's retransmissions reached the owner",
    "the refused successor ended unadmitted",
    "the settled GET left no admitted request",
];

const I9_DELIVERED_WITNESSES: &[&str] = &[
    "old read held",
    "held read cancelled",
    CANCEL_WITHHELD,
    "successor reused the slot at a higher generation",
    "the cancelled GET kept its wire slot bound",
    "the link delivered the successor's ERROR",
    "the bound slot refused the successor's generation",
    CANCEL_DELIVERED,
    CANCEL_FREED,
    "the cancelled request drained after its terminal",
    "the cancelled GET drained and freed its wire slot",
    "the refused successor ended unadmitted",
    "the settled GET left no admitted request",
];

const I9: &[Obligation] = &[Obligation::Resources];

/// The upload holds a grant above zero: the owner answered its PREPARE with
/// READY.
fn put_granted(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world
        .history
        .put
        .and_then(|id| world.scene.clients[0].put_receipt(id))
        .is_some_and(|(_, _, grant)| grant > 0)
}

/// I10: the owner's turn after a turn that unwound in the device submit of
/// an upload's write returns with every ready upload's held count equal to
/// its lane ring's entries, the upload ends `Unknown` with nothing published,
/// and the owner closes. The history drives the two owner turns
/// itself, in one step and each under `catch_unwind`, because the world's own
/// turn ends the run on an unwind. `i10-turn-after-submitted-upload-write`
/// runs the same turns with no unwind armed, and its upload publishes. The
/// history starts at [`i9_refresh_ended`], once the GETs the scene's setup
/// left live at both clients ended, so the upload is the only request the
/// owner holds when the two turns run.
///
/// The history judges three agreed properties. `PutCore::acknowledge`
/// asserts that a ready upload's held count equals its lane ring's entries.
/// A PUT record whose stage an unwind took ends `UnknownOutcome` at its next
/// BEGIN, PREPARE or CANCEL or at its deadline (`PutCore::live_frame`,
/// `Put::ending`). The obligation record
/// `remote-put-publishes-only-complete-current-bytes` requires every write
/// range written before a publication. Each of the history's six rule texts
/// has a control in `INCIDENTS` that replaces one step with a planted
/// defect.
///
/// One owner turn at `now` with the world's poll bookkeeping, and the
/// payload of its unwind, if any.
fn i10_turn(world: &mut Mixed<'_, '_, '_>, now: u64) -> std::thread::Result<()> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        world.owner_turn(now);
    }))
}

/// The simulated driver's scripted unwind, as its submit raises it.
fn i10_driver_unwound(payload: &(dyn std::any::Any + Send)) -> bool {
    payload.downcast_ref::<&str>() == Some(&"the driver unwound")
}

/// The upload is the uploading peer's one request at the owner, bound at
/// the wire identity `wire`.
fn i10_live(world: &Mixed<'_, '_, '_>, wire: u64) -> bool {
    let census = world.scene.owner.peer_census(PeerId(0));
    super::cohorts::live_at_owner(world, 0, wire) && census.active + census.draining == 1
}

/// The defect a control's take step plants.
#[derive(Clone, Copy, PartialEq, Eq)]
enum I10Plant {
    /// The script's own turns, with no planted defect.
    None,
    /// The device submit of a take turn the script declares unarmed unwinds.
    UndeclaredUnwind,
    /// The owner's next turn unwinds in the driver's pick.
    NextTurnUnwinds,
    /// The ready-lane lens reports a held fragment its ring lacks.
    LanesDiffer,
}

/// What the take turn left: the turn's result, the device's outstanding
/// commands before it and the upload's wire identity.
struct I10Taken {
    turn: std::thread::Result<()>,
    before: usize,
    wire: u64,
}

/// Supplies the upload's one fragment, sends it, and runs the owner turn
/// that takes it, with the turn's device submit unwinding when `armed`.
/// `None`, with no turn run, while the client takes no fragment.
fn i10_take_turn(world: &mut Mixed<'_, '_, '_>, now: u64, armed: bool) -> Option<I10Taken> {
    let id = world.history.put.expect("a PUT");
    if world.scene.clients[0].supply(id, 0, &version_b()).is_err() {
        return None;
    }
    let wire = world.scene.clients[0]
        .put_wire(id)
        .expect("a live upload names its wire");
    let before = world.scene.control.outstanding();
    world.polled[0] = true;
    let _ = world.scene.clients[0].poll(now);
    if armed {
        world.scene.control.unwind_next(Some(Unwind::Submit));
    }
    let turn = i10_turn(world, now);
    world.scene.control.unwind_next(None);
    Some(I10Taken { turn, before, wire })
}

/// The take turn's witness and whether it formed. The witness of a turn
/// that `unwinds` forms only when the turn unwound, the owner is poisoned,
/// the device holds no more commands than `before` and the volume counts
/// one payload write submit whose driver call unwound, so a turn that
/// unwound in another submit leaves it unformed. The other witness forms
/// when the turn `returned` with a command more at the device. In both,
/// the upload is still the peer's one request, bound at `wire`.
fn i10_take_witness(
    world: &Mixed<'_, '_, '_>,
    unwinds: bool,
    returned: bool,
    before: usize,
    wire: u64,
) -> (&'static str, bool) {
    let after = world.scene.control.outstanding();
    if unwinds {
        (
            "the owner's turn unwound in the upload's write submit",
            !returned
                && world.scene.owner.poisoned()
                && after == before
                && world.scene.owner.unwound_writes() == 1
                && i10_live(world, wire),
        )
    } else {
        (
            "the owner's turn submitted the upload's write",
            returned && !world.scene.owner.poisoned() && after > before && i10_live(world, wire),
        )
    }
}

/// Runs the take turn through [`i10_take_turn`], with its device submit
/// unwinding when `unwinds`, and then the owner's next turn through
/// [`i10_next_turn`]. On the take turn, an armed history resumes an unwind
/// other than the driver's own, so it ends the run as a panic, and the
/// submitted history records any unwind as a Contain violation. The take
/// turn's witness is [`i10_take_witness`]'s. A control's `plant` arms the
/// submit of an unarmed take turn or hands its defect to the next turn.
fn i10_take(world: &mut Mixed<'_, '_, '_>, now: u64, unwinds: bool, plant: I10Plant) -> u64 {
    world.history.published = world.scene.owner.put_report().published;
    let armed = unwinds || plant == I10Plant::UndeclaredUnwind;
    let Some(taken) = i10_take_turn(world, now, armed) else {
        return STAY;
    };
    let returned = match taken.turn {
        Ok(()) => true,
        Err(payload) if unwinds && i10_driver_unwound(&*payload) => false,
        Err(_) if !unwinds => {
            return fail(
                world,
                Obligation::Contain,
                rule!("the owner's turn unwound submitting the upload's write"),
            );
        }
        Err(payload) => std::panic::resume_unwind(payload),
    };
    let (witness, formed) = i10_take_witness(world, unwinds, returned, taken.before, taken.wire);
    if !formed {
        world.first.record(Failure::Unsuccessful(witness));
        return 0;
    }
    mark(world, witness);
    i10_next_turn(world, now, plant)
}

/// The owner's ready uploads now, and whether one of them counts other
/// than its lane ring holds. A control's `planted` read reports one upload
/// holding one fragment over an empty ring in place of the owner's lanes.
fn i10_lanes(world: &Mixed<'_, '_, '_>, planted: bool) -> (usize, bool) {
    let lanes = if planted {
        vec![(1, 0)]
    } else {
        world.scene.owner.put_ready_lanes()
    };
    let differs = lanes.iter().any(|&(held, ring)| held as usize != ring);
    (lanes.len(), differs)
}

/// The owner's turn after the take turn returns, with every ready upload's
/// held count equal to its lane ring's entries; an unwind of it is a
/// Contain violation in both histories. A control's `plant` makes the turn
/// unwind in the driver's pick, or replaces the lens reading with one held
/// fragment over an empty ring.
fn i10_next_turn(world: &mut Mixed<'_, '_, '_>, now: u64, plant: I10Plant) -> u64 {
    if plant == I10Plant::NextTurnUnwinds {
        world.scene.control.unwind_next(Some(Unwind::Pick));
    }
    let turn = i10_turn(world, now);
    world.scene.control.unwind_next(None);
    if turn.is_err() {
        return fail(
            world,
            Obligation::Contain,
            rule!("an owner turn unwound after the upload's write submit"),
        );
    }
    let (_, differs) = i10_lanes(world, plant == I10Plant::LanesDiffer);
    if differs {
        return fail(
            world,
            Obligation::Contain,
            rule!("an upload's held count left its lane ring's entries"),
        );
    }
    mark(world, "the owner's next turn returned")
}

fn i10_take_unwound(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i10_take(world, now, true, I10Plant::None)
}

fn i10_take_submitted(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i10_take(world, now, false, I10Plant::None)
}

/// A control: the submit of the take turn unwinds in the history that
/// declares the turn unarmed.
fn i10_take_undeclared(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i10_take(world, now, false, I10Plant::UndeclaredUnwind)
}

/// A control: the owner's turn after the unwound take turn unwinds.
fn i10_take_next_unwound(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i10_take(world, now, true, I10Plant::NextTurnUnwinds)
}

/// A control: after the next turn the lens reports an upload holding one
/// fragment its lane ring lacks.
fn i10_take_lanes_differ(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i10_take(world, now, true, I10Plant::LanesDiffer)
}

/// The upload whose write submit unwound ends `Unknown` with nothing
/// published. A `NotStarted` or `Failed` outcome claims no effect, and a
/// publication is one the client reports or one the owner's count shows
/// since the take step; each fails under History.
fn i10_unpublished(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    i10_judge(world, outcome)
}

/// A control: the client reports `NotStarted` for the upload the owner
/// admitted.
fn i10_no_effect(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i10_judge(world, Some(UploadOutcome::NotStarted))
}

/// A control: the client reports a publication for the upload whose write
/// submit unwound.
fn i10_published(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i10_judge(world, Some(UploadOutcome::Published))
}

/// Judges `outcome` as [`i10_unpublished`] states, for the collected
/// outcome and for a control's planted one.
fn i10_judge(world: &mut Mixed<'_, '_, '_>, outcome: Option<UploadOutcome>) -> u64 {
    let id = world.history.put.expect("a PUT");
    let published = world.scene.owner.put_report().published != world.history.published;
    match outcome {
        None => {
            world.first.record(Failure::Unsuccessful(
                "the upload whose write unwound ended unpublished",
            ));
            0
        }
        Some(UploadOutcome::NotStarted | UploadOutcome::Failed(_)) => fail(
            world,
            Obligation::History,
            rule!("an admitted upload whose write submit unwound claimed no effect"),
        ),
        Some(outcome) if published || outcome == UploadOutcome::Published => fail(
            world,
            Obligation::History,
            rule!("an upload whose write submit unwound published"),
        ),
        Some(_) => {
            let _ = world.scene.clients[0].abandon(id);
            let _ = world.scene.clients[0].retire(id);
            mark(world, "the upload whose write unwound ended unpublished")
        }
    }
}

/// The owner closes without unwinding.
fn i10_close(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let unwound = i10_closed(world, now).is_none();
    i10_judge_close(world, unwound)
}

/// A control: the owner's close is judged as one that unwound.
fn i10_close_unwound(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let _ = i10_closed(world, now);
    i10_judge_close(world, true)
}

/// Closes the owner under `catch_unwind`. Returns the close's progress, or
/// `None` when the close unwound.
fn i10_closed(world: &mut Mixed<'_, '_, '_>, now: u64) -> Option<crate::storage::QuiesceProgress> {
    let closed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        world.scene.owner.close(now)
    }));
    world.closed = true;
    closed.ok()
}

fn i10_judge_close(world: &mut Mixed<'_, '_, '_>, unwound: bool) -> u64 {
    if unwound {
        return fail(
            world,
            Obligation::Contain,
            rule!("the owner's close unwound after the upload's write submit"),
        );
    }
    mark(world, "the owner closed")
}

/// Sets the device to prove its stop, where it drops every command and
/// reports `Stopped`, then closes the owner through [`i10_closed`].
fn i10_closed_on_a_proven_stop(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
) -> Option<crate::storage::QuiesceProgress> {
    world.scene.control.set_quiesce(QuiesceMode::Reset);
    i10_closed(world, now)
}

/// The owner's close returns on a device that proves its stop after the
/// upload's write submit unwound. A close that returns forms its witnesses
/// only when its progress shows the proven stop, so the stopped drain ran
/// inside the close; any other progress leaves the history unsuccessful.
fn i10_close_proven(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    use crate::storage::{QuiesceProgress, Quiesced};
    match i10_closed_on_a_proven_stop(world, now) {
        None => i10_judge_close(world, true),
        Some(
            QuiesceProgress::Delivering { .. } | QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
        ) => {
            mark(world, "the device proved its stop to the owner's close");
            i10_judge_close(world, false)
        }
        Some(_) => {
            world.first.record(Failure::Unsuccessful(
                "the device proved its stop to the owner's close",
            ));
            0
        }
    }
}

/// The premise of the close after a write that submitted: the close's
/// progress shows every command returned.
const I10_ALL_RETURNED: &str = "the close found every command returned";

/// The same close on the same device mode after a write that submitted.
/// That write returned before the close, so the close finds every command
/// returned and does not ask the device for its stop. A close that returns
/// forms its witnesses only on that progress; any other progress leaves the
/// history unsuccessful.
fn i10_close_proven_submitted(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    use crate::storage::{QuiesceProgress, Quiesced};
    match i10_closed_on_a_proven_stop(world, now) {
        None => i10_judge_close(world, true),
        Some(QuiesceProgress::Quiesced(Quiesced::AllReturned)) => {
            mark(world, I10_ALL_RETURNED);
            i10_judge_close(world, false)
        }
        Some(_) => {
            world.first.record(Failure::Unsuccessful(I10_ALL_RETURNED));
            0
        }
    }
}

const I10_UNWOUND: [Step; 6] = [
    step("put-begin", i9_refresh_ended, put_begin),
    step("put-prepare", active_put, put_prepare),
    step("take-unwound", put_granted, i10_take_unwound),
    step("put-result", put_decided, i10_unpublished),
    step("close", always, i10_close),
    JUDGE,
];

const I10_SUBMITTED: [Step; 6] = replaced(
    replaced(
        I10_UNWOUND,
        "take-unwound",
        step("take-submitted", put_granted, i10_take_submitted),
    ),
    "put-result",
    step("put-result", put_decided, put_published),
);

const I10_UNDECLARED: [Step; 6] = replaced(
    I10_SUBMITTED,
    "take-submitted",
    step("take-undeclared-unwind", put_granted, i10_take_undeclared),
);

const I10_NEXT_UNWOUND: [Step; 6] = replaced(
    I10_UNWOUND,
    "take-unwound",
    step("take-next-unwound", put_granted, i10_take_next_unwound),
);

const I10_LANES_DIFFER: [Step; 6] = replaced(
    I10_UNWOUND,
    "take-unwound",
    step("take-lanes-differ", put_granted, i10_take_lanes_differ),
);

const I10_NO_EFFECT: [Step; 6] = replaced(
    I10_UNWOUND,
    "put-result",
    step("put-no-effect", put_decided, i10_no_effect),
);

const I10_PUBLISHED: [Step; 6] = replaced(
    I10_UNWOUND,
    "put-result",
    step("put-published", put_decided, i10_published),
);

const I10_CLOSE_UNWOUND: [Step; 6] = replaced(
    I10_UNWOUND,
    "close",
    step("close-unwound", always, i10_close_unwound),
);

/// I10 on a device that proves its stop: the close after the unwound write
/// submit meets `QuiesceMode::Reset`, so the stopped drain runs inside the
/// close. `I10_UNWOUND` closes under the device's default quiesce mode,
/// where the close's quiesce reports the stop pending and drains no
/// record. `i10-proven-stop-close-submitted` runs the same turns with no
/// unwind armed, and the same close: its write returned, so its close
/// finds every command returned and the device is not asked for its stop.
const I10_CLOSE_PROVEN: [Step; 6] = replaced(
    I10_UNWOUND,
    "close",
    step("close-proven-stop", always, i10_close_proven),
);

const I10_SUBMITTED_CLOSE_PROVEN: [Step; 6] = replaced(
    I10_SUBMITTED,
    "close",
    step("close-proven-stop", always, i10_close_proven_submitted),
);

const I10_CLOSE_PROVEN_WITNESSES: &[&str] = &[
    "upload prepared",
    "the owner's turn unwound in the upload's write submit",
    "the owner's next turn returned",
    "the upload whose write unwound ended unpublished",
    "the device proved its stop to the owner's close",
    "the owner closed",
];

const I10_SUBMITTED_CLOSE_PROVEN_WITNESSES: &[&str] = &[
    "upload prepared",
    "the owner's turn submitted the upload's write",
    "the owner's next turn returned",
    "upload published",
    I10_ALL_RETURNED,
    "the owner closed",
];

const I10_UNWOUND_WITNESSES: &[&str] = &[
    "upload prepared",
    "the owner's turn unwound in the upload's write submit",
    "the owner's next turn returned",
    "the upload whose write unwound ended unpublished",
    "the owner closed",
];

const I10_SUBMITTED_WITNESSES: &[&str] = &[
    "upload prepared",
    "the owner's turn submitted the upload's write",
    "the owner's next turn returned",
    "upload published",
    "the owner closed",
];

const I10: &[Obligation] = &[Obligation::Contain, Obligation::History];

const I10_PREPARED_PREMISE: &[&str] = &["upload prepared"];

const I10_TAKEN_PREMISE: &[&str] = &[
    "upload prepared",
    "the owner's turn unwound in the upload's write submit",
];

const I10_RETURNED_PREMISE: &[&str] = &[
    "upload prepared",
    "the owner's turn unwound in the upload's write submit",
    "the owner's next turn returned",
];

const I10_ENDED_PREMISE: &[&str] = &[
    "upload prepared",
    "the owner's turn unwound in the upload's write submit",
    "the owner's next turn returned",
    "the upload whose write unwound ended unpublished",
];

/// The oracle's rule for an owner that begins a fill for a wire identity whose
/// upload already ended.
const FILLED_AFTER_AUTHORITY: &str = "the owner filled after the attempt's authority";

/// Link turns the first BEGIN waits: 10,000 us, past the client's first
/// retransmission at 3,000 us and the whole upload that retransmission starts.
const LATE_TURNS: u64 = 100;

/// Link turns between the upload's decision and the late turn that the premise
/// requires, and the turns past the late turn before the owner is judged: the
/// late BEGIN's delivery, the owner's turn and its answer's way back.
const MARGIN_TURNS: u64 = 4;
const SETTLE_TURNS: u64 = 20;

const LINK_ARMED: &str = "the link took its rules";
const BEGIN_DELAYED: &str = "the first BEGIN was delayed";
const BEGIN_PROMPT: &str = "the first BEGIN was delivered promptly";
const ENDED_EARLY: &str = "the upload ended before the link's late turn";
const LATE_ANSWERED: &str = "the owner answered the late BEGIN";
const OWNER_SILENT: &str = "the owner sent nothing after the RESULT";
const ONE_FILL: &str = "the wire identity began one fill";

/// Gives the uploading client's link `rules`, tapped after the last so each
/// capture holds the decision the link committed, and keeps the uploads the
/// owner has begun so far.
fn arm_link(world: &mut Mixed<'_, '_, '_>, rules: Vec<Rule>) -> u64 {
    set_rules(world, rules);
    world.history.begun = world.scene.owner.put_report().begun;
    mark(world, LINK_ARMED)
}

/// The first PUT BEGIN toward the owner waits LATE_TURNS turns; every later one
/// is delivered as sent.
fn delay_first_begin(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let begin = Selector::All(vec![
        Selector::Kind(Kind::PutBegin),
        Selector::Toward(OWNER_SIDE),
    ]);
    arm_link(
        world,
        vec![Rule::new(begin, Effect::Delay(LATE_TURNS)).window(0, 1)],
    )
}

/// The sibling history's link carries every frame as sent.
fn i12_delay_nothing(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    arm_link(world, Vec::new())
}

/// Starts the upload and keeps the wire identity its frames carry, read while
/// the upload is live.
fn i12_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let begun = put_begin(world, now);
    if begun == STAY {
        return STAY;
    }
    let id = world.history.put.expect("the upload");
    let wire = world.scene.clients[0]
        .put_wire(id)
        .expect("a live upload names its wire");
    world.history.attempts.push((0, id, wire));
    begun
}

/// The client took the owner's AUTHORITY: its upload names a fill serial. Until
/// then the client refuses a PREPARE, so the step that prepares waits behind
/// this guard and lets the clock reach the retransmission.
fn i12_authorized(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.history.put.is_some_and(|id| {
        world.scene.clients[0]
            .put_receipt(id)
            .is_some_and(|(serial, _, _)| serial != 0)
    })
}

/// The delay each PUT BEGIN the link carried toward the owner took, in the
/// order sent.
fn begin_delays(world: &Mixed<'_, '_, '_>) -> Vec<Option<u64>> {
    world.scene.nets[0]
        .borrow()
        .rules()
        .captures()
        .iter()
        .filter(|capture| capture.kind == Some(Kind::PutBegin) && capture.toward == OWNER_SIDE)
        .map(|capture| capture.decision.delay)
        .collect()
}

fn begin_sent(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    !begin_delays(world).is_empty()
}

/// Keeps the link's late turn, LATE_TURNS turns after the first BEGIN was sent,
/// in both histories. The step runs in the turn's own time: its guard holds
/// from the send on, and the clock stands while a step is runnable.
fn note_begin(world: &mut Mixed<'_, '_, '_>, now: u64, delayed: bool) -> u64 {
    world.history.arrival = now + LATE_TURNS * super::super::LINK_TURN_US;
    let first = begin_delays(world).first().copied().flatten();
    let late = first == Some(LATE_TURNS);
    premised(
        world,
        late == delayed,
        if delayed { BEGIN_DELAYED } else { BEGIN_PROMPT },
    )
}

fn note_delayed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    note_begin(world, now, true)
}

fn note_prompt(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    note_begin(world, now, false)
}

/// Frames the owner sent the client that end or answer an upload's BEGIN:
/// AUTHORITY, RESULT and ERROR.
fn owner_answers(world: &Mixed<'_, '_, '_>) -> usize {
    world.scene.nets[0]
        .borrow()
        .rules()
        .captures()
        .iter()
        .filter(|capture| {
            capture.toward == CLIENT
                && matches!(
                    capture.kind,
                    Some(Kind::PutAuthority | Kind::PutResult | Kind::PutError)
                )
        })
        .count()
}

/// The client decided the upload published and retires it. The premise forms
/// when that decision came MARGIN_TURNS turns or more before the late turn: the
/// owner freed the upload's record before it sent the RESULT the client decided
/// on. The answers so far are kept, and the history wakes past the late turn.
fn published_first(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if put_published(world, now) == 0 {
        return 0;
    }
    let early = now + MARGIN_TURNS * super::super::LINK_TURN_US <= world.history.arrival;
    world.history.results = owner_answers(world);
    world.history.deadline = world.history.arrival + SETTLE_TURNS * super::super::LINK_TURN_US;
    world.history.wake = Some(world.history.deadline + 1);
    premised(world, early, ENDED_EARLY)
}

fn late_turn_passed(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    now > world.history.deadline
}

/// The owner sent the client a frame after the upload's RESULT, its answer to
/// the BEGIN that arrived late. The owner sends a RESULT once at the
/// publication and otherwise only in answer to a frame.
fn late_answered(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let answered = owner_answers(world) > world.history.results;
    premised(world, answered, LATE_ANSWERED)
}

/// The sibling history: no BEGIN arrived late, so the owner sent the client
/// nothing more.
fn nothing_late(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let silent = owner_answers(world) == world.history.results;
    premised(world, silent, OWNER_SILENT)
}

/// The judgment: since the link was armed the owner began one fill, and the
/// upload's wire slot binds no request at the upload's generation. A second
/// fill or a bound request is an attempt the owner filled after its authority.
fn one_fill(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let begun = world.scene.owner.put_report().begun - world.history.begun;
    let wire = world
        .history
        .attempts
        .first()
        .map(|&(_, _, wire)| RequestId::from_wire(wire))
        .expect("the upload's wire was kept");
    let row = world
        .scene
        .owner
        .request_slot(PeerId(0), wire.slot())
        .unwrap_or_default();
    let bound = row.watermark == Some(wire.generation()) && row.active.is_some();
    if begun > 1 || bound {
        return fail(world, Obligation::History, rule!(FILLED_AFTER_AUTHORITY));
    }
    premised(world, begun == 1, ONE_FILL)
}

/// I12: a PUT BEGIN that arrives after its upload ended starts no second
/// fill for that wire identity. A link rule delays the client's first PUT
/// BEGIN toward the owner; the client's retransmission, which carries the
/// same wire identity, wins the owner's authority, and the upload publishes
/// and is retired before the delayed BEGIN arrives. That BEGIN then meets a
/// free binding: the owner must answer it and must have begun exactly one
/// fill for the identity, with no request bound to the wire slot. The
/// premises are the first BEGIN's delay, the publication before the link's
/// late turn, and the owner's answer to the late BEGIN. No RESULT is
/// delayed, and the judgment reads the owner's counter and row only.
const I12_LATE_BEGIN: [Step; 9] = [
    step("arm-link", always, delay_first_begin),
    step("put-begin", active_put, i12_begin),
    step("begin-sent", begin_sent, note_delayed),
    step("put-prepare", i12_authorized, put_prepare),
    step("put-supply", always, put_supply),
    step("put-result", put_decided, published_first),
    step("late-turn", late_turn_passed, late_answered),
    step("fills", always, one_fill),
    JUDGE,
];

/// The sibling: the same steps with no rule on the link. The one BEGIN is
/// delivered promptly, the owner sends the client nothing after the
/// upload's RESULT, and it began one fill.
const I12_PROMPT_BEGIN: [Step; 9] = replaced(
    replaced(
        replaced(
            I12_LATE_BEGIN,
            "arm-link",
            step("arm-link", always, i12_delay_nothing),
        ),
        "begin-sent",
        step("begin-sent", begin_sent, note_prompt),
    ),
    "late-turn",
    step("late-turn", late_turn_passed, nothing_late),
);

/// A control: the judgment runs while the upload is live. The client holds
/// the owner's AUTHORITY and the owner has begun the upload's one fill, so
/// the wire slot binds the upload's request at its generation and the
/// judgment fails that binding through its rule.
const I12_JUDGED_LIVE: [Step; 6] = [
    step("arm-link", always, i12_delay_nothing),
    step("put-begin", active_put, i12_begin),
    step("begin-sent", begin_sent, note_prompt),
    step("put-prepare", i12_authorized, put_prepare),
    step("fills", always, one_fill),
    JUDGE,
];

const I12_LATE_WITNESSES: &[&str] = &[
    LINK_ARMED,
    BEGIN_DELAYED,
    "upload DATA supplied",
    "upload published",
    ENDED_EARLY,
    LATE_ANSWERED,
    ONE_FILL,
];

const I12_PROMPT_WITNESSES: &[&str] = &[
    LINK_ARMED,
    BEGIN_PROMPT,
    "upload DATA supplied",
    "upload published",
    ENDED_EARLY,
    OWNER_SILENT,
    ONE_FILL,
];

const I12: &[Obligation] = &[Obligation::History];

const I12_LIVE_PREMISE: &[&str] = &[BEGIN_PROMPT, "upload prepared"];

/// The oracle's rule for an owner whose fill or READY names lengths other
/// than its BEGIN's.
const ANOTHER_MANIFEST: &str = "the owner prepared another manifest";

const OWNER_PUBLISHED: &str = "the owner published the upload";
const RECORD_BOUND: &str = "the index bound the upload's key to a record";
const RECORD_KEPT: &str = "the published record keeps the prepared lengths";
const RECORD_DAMAGED: &str = "the published record was damaged on the device";

/// I13's metadata length, inside the storage's metadata bound of 64 bytes.
const METADATA: u32 = 32;

/// Begins the upload of `version_b` under key 1 and registers its first
/// `METADATA` bytes as metadata.
fn begin_with_metadata(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let Ok(id) = world.scene.clients[0].put(
        key(1),
        crate::storage::CacheVersion(0),
        now,
        super::super::WAIT_US,
    ) else {
        return STAY;
    };
    world.plan.puts -= 1;
    world
        .registry
        .borrow_mut()
        .register(key(1), LABEL_B, METADATA, version_b());
    world.history.put = Some(id);
    world.history.since = now;
    mark(world, "upload begun")
}

/// Prepares `METADATA` bytes of metadata and the rest of `version_b` as the
/// body.
fn prepare_with_metadata(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let body = version_b().len() as u32 - METADATA;
    match world.scene.clients[0].prepare(id, METADATA, body, super::super::TTL_MS) {
        Ok(()) => mark(world, "upload prepared"),
        Err(_) => STAY,
    }
}

/// The owner counted a publication, or the client learned the upload's end
/// without one.
fn published_or_decided(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    world.scene.owner.put_report().published > 0 || put_decided(world, now)
}

/// `bound_lengths` reads the metadata and payload lengths from device media
/// for the record bound to key 1. An unbound key yields `None`.
///
/// # Errors
///
/// `bound_lengths` maps errors reading bindings or slot facts to
/// `Failure::Unsuccessful` and propagates `Media::bound_record` errors
/// unchanged.
fn bound_lengths(world: &Mixed<'_, '_, '_>) -> Result<Option<(u32, usize)>, Failure> {
    let media = world.scene.media();
    let storage = media.storage();
    let (mut bindings, mut facts, mut record) = (Vec::new(), Vec::new(), Vec::new());
    let unreadable = |_| Failure::Unsuccessful("the storage was no longer live");
    storage.bindings_into(&mut bindings).map_err(unreadable)?;
    storage.slot_facts_into(&mut facts).map_err(unreadable)?;
    let wanted = key(1);
    for &binding in &bindings {
        let (bound, metadata, payload) = media.bound_record(binding, &facts, &mut record)?;
        if bound == wanted {
            return Ok(Some((metadata, payload.len())));
        }
    }
    Ok(None)
}

/// Judges the published record's lengths against `metadata` and the length
/// of `version_b`. The run requires both owner publication and a binding
/// for key 1. If either premise fails, the step records
/// `Failure::Unsuccessful` under that premise's name. A record that fails
/// the media read's checks ends the step in that read's violation.
fn judge_record(world: &mut Mixed<'_, '_, '_>, metadata: u32) -> u64 {
    if world.scene.owner.put_report().published == 0 {
        world.first.record(Failure::Unsuccessful(OWNER_PUBLISHED));
        return 0;
    }
    let recorded = match bound_lengths(world) {
        Ok(Some(recorded)) => recorded,
        Ok(None) => {
            world.first.record(Failure::Unsuccessful(RECORD_BOUND));
            return 0;
        }
        Err(Failure::Violation(obligation, rule)) => return fail(world, obligation, rule),
        Err(failure) => {
            world.first.record(failure);
            return 0;
        }
    };
    if recorded != (metadata, version_b().len()) {
        return fail(world, Obligation::History, rule!(ANOTHER_MANIFEST));
    }
    mark(world, RECORD_KEPT)
}

fn record_keeps_metadata(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_record(world, METADATA)
}

fn record_keeps_no_metadata(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_record(world, 0)
}

fn damaged_record_judged(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let published = world.scene.owner.put_report().published > 0;
    if published
        && super::super::bundle::change_published(&world.scene.media(), &world.scene.control, 1)
    {
        mark(world, RECORD_DAMAGED);
    }
    record_keeps_metadata(world, now)
}

/// I13: the owner reserves and publishes an upload with the metadata and
/// body lengths its PREPARE named. The client registers its content with a
/// metadata length of 32 of its bytes, prepares those lengths and supplies
/// the bytes. In the owner turn that raises the owner's published count, a
/// step reads the record the index binds key 1 to from the device media
/// and fails unless the record's metadata length and payload length are
/// the prepared ones. The oracle raises the same rule from the owner's
/// Fill and Ready rows; this history reads the media, because those rows
/// repeat the lengths the PREPARE named whatever the owner reserved.
const I13_WITH_METADATA: [Step; 6] = [
    step("put-begin", active_put, begin_with_metadata),
    step("put-prepare", always, prepare_with_metadata),
    step("put-supply", always, put_supply),
    step(
        "published-record",
        published_or_decided,
        record_keeps_metadata,
    ),
    step("put-result", put_decided, put_published),
    JUDGE,
];

/// The sibling: the same steps with a prepared metadata length of 0.
const I13_WITHOUT_METADATA: [Step; 6] = [
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step(
        "published-record",
        published_or_decided,
        record_keeps_no_metadata,
    ),
    step("put-result", put_decided, put_published),
    JUDGE,
];

/// The damage step targets the record the owner published before the
/// judge reads it.
const I13_RECORD_DAMAGED: [Step; 6] = replaced(
    I13_WITH_METADATA,
    "published-record",
    step(
        "published-record-damaged",
        published_or_decided,
        damaged_record_judged,
    ),
);

/// The record retains its published metadata, but the replacement step
/// expects zero metadata.
const I13_JUDGED_WITHOUT_METADATA: [Step; 6] = replaced(
    I13_WITH_METADATA,
    "published-record",
    step(
        "published-record-as-no-metadata",
        published_or_decided,
        record_keeps_no_metadata,
    ),
);

const I13_WITNESSES: &[&str] = &[
    "upload prepared",
    "upload DATA supplied",
    RECORD_KEPT,
    "upload published",
];

/// A kill under the media read's rule requires `RECORD_DAMAGED` as evidence
/// that the damage step reached the owner's published record.
const I13_DAMAGED_PREMISE: &[&str] = &[RECORD_DAMAGED];

/// A manifest-rule kill requires evidence of both upload preparation and
/// DATA supply.
const I13_JUDGED_PREMISE: &[&str] = &["upload prepared", "upload DATA supplied"];

const I13: &[Obligation] = &[Obligation::History];

/// I33: a changed retry never replays the attempt. The oracle's attempt
/// checker raises "a changed retry replayed the attempt" for an
/// acknowledged retry whose key, serial, lengths or deadline differ from
/// its attempt's BEGIN (`oracle/attempts.rs`, `retries`), and the obligation
/// record `terminal-put-row-conflict-keeps-evidence` of
/// `verification/obligations.json` states the owner's side of it: a changed
/// PREPARE to a retained row draws `ConflictingRequest`, and the original
/// PREPARE then draws the row's RESULT. The histories judge the frames the
/// owner sends on the link through the same text.
///
/// At an ended upload's
/// retained record, a PUT PREPARE under the upload's request identity, key
/// and serial that names another manifest is answered `ConflictingRequest`,
/// and only a PREPARE that names the accepted manifest replays the
/// attempt's RESULT. Both histories upload one object under key 1 with no
/// GET beside it. A link rule holds the first PUT PREPARE toward the owner
/// for [`I33_SLOW_TURNS`] link turns, so a step reads the PREPARE's header
/// from the link. The delayed PREPARE is answered only after the link's
/// turns pass, so the supply waits on `put_granted`. The upload is then
/// supplied, and a step reads its outcome
/// without retiring it. Once no frame is in flight in either direction, a
/// step injects one authenticated PUT PREPARE toward the owner, with the
/// session, request id, key and serial of the upload's own PREPARE and a
/// sequence above every sequence the client sent. The next frame toward the
/// client is the owner's answer; a second link rule holds it, so a step
/// reads its header from the link: the newest frame in flight toward the
/// client under the PREPARE's request id and key.
/// `i33-put-changed-prepare-refused`
/// injects a PREPARE that names a body one byte longer: a PUT RESULT, READY
/// or ACK in answer is the rule, and a PUT ERROR `ConflictingRequest`
/// passes. Once that answer reached the client and no frame is in flight,
/// the history's last step reads the kind of every frame the link carried
/// toward the client since the injection: a RESULT, READY or ACK among
/// them is the rule as well, so a replay the owner sends behind its
/// refusal fails as one sent in the refusal's place does.
/// `i33-put-unchanged-prepare-replayed` injects the upload's own
/// PREPARE, unchanged but for its sequence, and the owner answers it with
/// the RESULT again: a PUT RESULT under the PREPARE's request id, key and
/// serial that names the PREPARE's manifest. A PUT RESULT that differs from
/// the PREPARE in one of them is another answer. Once that answer reached
/// the client and no frame is in flight, the history's last step is
/// `put_published`: the upload still reads `Published` and is retired.
/// A premise that does not
/// form ends the run unsuccessful
/// under its name: the step read a PUT PREPARE of key 1 from the link, the
/// upload's outcome read `Published`, and the answer's header was read from
/// the link. Each reading from the link waits at most [`CANCEL_BOUND_US`],
/// the PREPARE's since the upload began and the answer's since the
/// injection, so a PREPARE the client never sends and an injection the
/// owner never answers end the run unsuccessful under the reading's name.
/// Any other answer ends the run unsuccessful too.
/// `i33-put-unchanged-judged-changed` is a control: it runs the steps of
/// `i33-put-unchanged-prepare-replayed` and judges the owner's answer with
/// `i33_refused`, as `i33-put-changed-prepare-refused` does. The answer is
/// the RESULT again, which fails the check.
/// `i33-put-unchanged-retired-as-changed` is a control of the last step's
/// check: it runs the steps of `i33-put-unchanged-prepare-replayed` and
/// ends with `i33_retire_unreplayed`, the last step of
/// `i33-put-changed-prepare-refused`. The link carried the RESULT toward
/// the client since the injection, which fails the check.
///
/// Link turns a held frame waits in the link: 400 us, below the client's
/// first retransmission.
const I33_SLOW_TURNS: u64 = 4;

/// How far above the upload's PREPARE the injected frame's sequence lies:
/// more than the frames one upload sends, so the owner has seen no frame of
/// that sequence.
const I33_SEQUENCE_JUMP: u64 = 1 << 20;

const I33_ARMED: &str = "the link held the first PREPARE";
const I33_LEARNED: &str = "the PREPARE's header was read from the link";
const I33_PUBLISHED: &str = "the upload's outcome read Published";
const I33_CHANGED: &str = "a PREPARE naming another body length was injected";
const I33_UNCHANGED: &str = "the upload's own PREPARE was injected again";
const I33_ANSWER_READ: &str = "the owner's answer was read from the link";
const I33_REFUSED: &str = "the owner refused the changed PREPARE as a conflicting request";
const I33_AGAIN: &str = "the owner answered the unchanged PREPARE with the RESULT again";

/// The first PUT PREPARE toward the owner waits [`I33_SLOW_TURNS`] turns;
/// every other frame is carried as sent. The chain is tapped after its
/// rule, so the link captures each frame it carries.
fn i33_slow_prepare(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let prepare = Selector::All(vec![
        Selector::Kind(Kind::PutPrepare),
        Selector::Toward(OWNER_SIDE),
    ]);
    set_rules(
        world,
        vec![Rule::new(prepare, Effect::Delay(I33_SLOW_TURNS)).window(0, 1)],
    );
    mark(world, I33_ARMED)
}

/// The header of the newest frame in flight toward end `side` of the
/// uploading client's link.
fn i33_in_flight(
    world: &Mixed<'_, '_, '_>,
    side: usize,
) -> Option<super::super::super::frame::Header> {
    let crc = crate::storage::Crc32c::detect();
    world.scene.nets[CLIENT]
        .borrow()
        .peek(side)
        .and_then(|bytes| {
            super::super::super::frame::parse(crc, &bytes, false)
                .ok()
                .map(|frame| frame.header())
        })
}

/// The newest frame in flight toward the owner, when that frame is the
/// upload's PUT PREPARE.
fn i33_prepare_in_flight(world: &Mixed<'_, '_, '_>) -> Option<super::super::super::frame::Header> {
    i33_in_flight(world, OWNER_SIDE)
        .filter(|header| header.kind == Kind::PutPrepare && header.key == key(1))
}

/// The link holds the upload's PREPARE, or the wait for it passed
/// [`CANCEL_BOUND_US`] since the upload began.
fn i33_prepare_sent(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    i33_prepare_in_flight(world).is_some() || now > world.history.since + CANCEL_BOUND_US
}

/// Keeps the PREPARE's header while the link holds the frame. The premise
/// forms when the newest frame toward the owner is the upload's PREPARE: a
/// wait that passed its bound with no such frame in flight forms none.
fn i33_learn(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some(prepare) = i33_prepare_in_flight(world) else {
        world.first.record(Failure::Unsuccessful(I33_LEARNED));
        return 0;
    };
    world.history.learned = Some(prepare);
    mark(world, I33_LEARNED)
}

/// Reads the decided upload's outcome and leaves the upload unretired. The
/// rule is about a retry of an accepted attempt, so an outcome other than
/// `Published` forms no premise.
fn i33_read_published(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    if world.collect_put(id) != Some(UploadOutcome::Published) {
        world.first.record(Failure::Unsuccessful(I33_PUBLISHED));
        return 0;
    }
    mark(world, I33_PUBLISHED)
}

/// No frame is in flight between the uploading client and the owner, in
/// either direction.
fn i33_quiet(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    let net = world.scene.nets[CLIENT].borrow();
    net.pending(OWNER_SIDE) == 0 && net.pending(CLIENT) == 0
}

/// The kinds of the frames the link has carried toward the uploading client
/// since its rules were last set, in the order it carried them.
fn i33_carried(world: &Mixed<'_, '_, '_>) -> Vec<Option<Kind>> {
    world.scene.nets[CLIENT]
        .borrow()
        .rules()
        .captures()
        .iter()
        .filter(|capture| capture.toward == CLIENT)
        .map(|capture| capture.kind)
        .collect()
}

/// Injects `edit` of the learned PREPARE toward the owner, tagged under the
/// uploading client's key, with a sequence above every sequence the client
/// sent. The client's send sequence moves past the injected frame's, so a
/// later frame of the client reuses no sequence. The link's rules are set
/// anew first: the next frame toward the client, which is the owner's
/// answer since the link is quiet and the client sends nothing after its
/// outcome, waits [`I33_SLOW_TURNS`] turns in the link, where a step reads
/// its header. The bounded wait for that answer begins at `now`.
fn i33_resend(
    world: &mut Mixed<'_, '_, '_>,
    edit: fn(super::super::super::frame::Header) -> super::super::super::frame::Header,
    now: u64,
) {
    let learned = world.history.learned.expect("the PREPARE's header");
    let prepare = edit(super::super::super::frame::Header {
        sequence: learned.sequence + I33_SEQUENCE_JUMP,
        ..learned
    });
    set_rules(
        world,
        vec![Rule::new(Selector::Toward(CLIENT), Effect::Delay(I33_SLOW_TURNS)).window(0, 1)],
    );
    world.scene.inject(CLIENT, &prepare);
    // The owner is peer 0 of the client's sessions.
    world.scene.clients[CLIENT]
        .sessions_mut()
        .set_send(PeerId(0), prepare.sequence + 1);
    world.history.since = now;
}

/// `prepare` naming a body one byte longer, with the total and the fragment
/// count of that manifest.
fn i33_longer(prepare: super::super::super::frame::Header) -> super::super::super::frame::Header {
    let total = prepare.total + 1;
    super::super::super::frame::Header {
        body_len: prepare.body_len + 1,
        total,
        count: super::super::super::geometry::FragmentGeometry::fragments(total) as u32,
        ..prepare
    }
}

/// The changed retry: the upload's PREPARE again, naming another body
/// length.
fn i33_inject_changed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i33_resend(world, i33_longer, now);
    mark(world, I33_CHANGED)
}

/// The unchanged retry: the upload's PREPARE again, as the client sent it.
fn i33_inject_unchanged(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i33_resend(world, std::convert::identity, now);
    mark(world, I33_UNCHANGED)
}

/// The newest frame in flight toward the client, when it carries the
/// learned PREPARE's request id and key, which the owner's answer to the
/// injected frame echoes.
fn i33_answer_in_flight(world: &Mixed<'_, '_, '_>) -> Option<super::super::super::frame::Header> {
    let prepare = world.history.learned?;
    i33_in_flight(world, CLIENT)
        .filter(|header| header.request == prepare.request && header.key == prepare.key)
}

/// The link holds the owner's answer to the injected PREPARE, or the wait
/// for one passed [`CANCEL_BOUND_US`] since the injection.
fn i33_answered(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    i33_answer_in_flight(world).is_some() || now > world.history.since + CANCEL_BOUND_US
}

/// The owner's answer: the newest frame in flight toward the client under
/// the PREPARE's request id and key, read while the link holds it. The
/// premise forms when that header is read: a wait that passed its bound
/// with no such frame in flight forms none. When the owner queued two
/// frames in one poll the newest is the later one, so the premise forms on
/// either and the step judges the one it read.
fn i33_answer(world: &mut Mixed<'_, '_, '_>) -> Option<super::super::super::frame::Header> {
    let header = i33_answer_in_flight(world);
    if header.is_none() {
        world.first.record(Failure::Unsuccessful(I33_ANSWER_READ));
        return None;
    }
    mark(world, I33_ANSWER_READ);
    header
}

/// The changed retry's check: an answer that replays the accepted attempt
/// (its RESULT, a READY or an ACK) to the PREPARE that names another
/// manifest is the rule; a PUT ERROR `ConflictingRequest` passes.
fn i33_refused(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some(answer) = i33_answer(world) else {
        return 0;
    };
    match answer.kind {
        Kind::PutError if answer.status == Status::ConflictingRequest as u16 => {
            mark(world, I33_REFUSED)
        }
        Kind::PutResult | Kind::PutReady | Kind::PutAck => fail(
            world,
            Obligation::History,
            rule!("a changed retry replayed the attempt"),
        ),
        _ => {
            world.first.record(Failure::Unsuccessful(I33_REFUSED));
            0
        }
    }
}

/// The unchanged retry's reading: the unchanged PREPARE is answered with
/// the RESULT again, a PUT RESULT under the learned PREPARE's serial that
/// names its manifest: the metadata and body lengths, the total and the
/// fragment count. The answer carries the PREPARE's request id and key by
/// its premise.
fn i33_replayed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some(answer) = i33_answer(world) else {
        return 0;
    };
    let prepare = world.history.learned.expect("the PREPARE's header");
    let again = answer.kind == Kind::PutResult
        && answer.allocation == prepare.allocation
        && answer.metadata_len == prepare.metadata_len
        && answer.body_len == prepare.body_len
        && answer.total == prepare.total
        && answer.count == prepare.count;
    if !again {
        world.first.record(Failure::Unsuccessful(I33_AGAIN));
        return 0;
    }
    mark(world, I33_AGAIN)
}

/// The changed retry's check over every frame the link carried toward the
/// client since the injection, the answer and any frame behind it: a
/// RESULT, READY or ACK among them replays the accepted attempt and is the
/// rule. With none, the step ends as [`put_published`]: the upload still
/// reads `Published` and is retired.
fn i33_retire_unreplayed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let replayed = i33_carried(world)
        .iter()
        .any(|kind| matches!(kind, Some(Kind::PutResult | Kind::PutReady | Kind::PutAck)));
    if replayed {
        return fail(
            world,
            Obligation::History,
            rule!("a changed retry replayed the attempt"),
        );
    }
    put_published(world, now)
}

const I33_CHANGED_RETRY: [Step; 10] = [
    step("slow-prepare", always, i33_slow_prepare),
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("learn", i33_prepare_sent, i33_learn),
    step("put-supply", put_granted, put_supply),
    step("first-reading", put_decided, i33_read_published),
    step("changed-prepare", i33_quiet, i33_inject_changed),
    step("answered", i33_answered, i33_refused),
    step("put-result", i33_quiet, i33_retire_unreplayed),
    JUDGE,
];

const I33_UNCHANGED_RETRY: [Step; 10] = [
    step("slow-prepare", always, i33_slow_prepare),
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("learn", i33_prepare_sent, i33_learn),
    step("put-supply", put_granted, put_supply),
    step("first-reading", put_decided, i33_read_published),
    step("unchanged-prepare", i33_quiet, i33_inject_unchanged),
    step("answered", i33_answered, i33_replayed),
    step("put-result", i33_quiet, put_published),
    JUDGE,
];

/// The owner's answer to the unchanged PREPARE, judged as the answer to a
/// changed one.
const I33_JUDGED_CHANGED: [Step; 10] = replaced(
    I33_UNCHANGED_RETRY,
    "answered",
    step("answered-as-changed", i33_answered, i33_refused),
);

/// The frames the link carried after the unchanged PREPARE, judged at the
/// last step as the frames after a changed one.
const I33_RETIRED_AS_CHANGED: [Step; 10] = replaced(
    I33_UNCHANGED_RETRY,
    "put-result",
    step("put-result-as-changed", i33_quiet, i33_retire_unreplayed),
);

const I33_CHANGED_WITNESSES: &[&str] = &[
    I33_ARMED,
    "upload prepared",
    I33_LEARNED,
    "upload DATA supplied",
    I33_PUBLISHED,
    I33_CHANGED,
    I33_ANSWER_READ,
    I33_REFUSED,
    "upload published",
];

const I33_UNCHANGED_WITNESSES: &[&str] = &[
    I33_ARMED,
    "upload prepared",
    I33_LEARNED,
    "upload DATA supplied",
    I33_PUBLISHED,
    I33_UNCHANGED,
    I33_ANSWER_READ,
    I33_AGAIN,
    "upload published",
];

const I33_OBLIGATIONS: &[Obligation] = &[Obligation::History];

/// The I33 histories and their controls, which `every` chains behind
/// [`INCIDENTS`].
pub(crate) const RETRIED_PREPARES: [History; 4] = [
    control(
        getting(
            uploading(
                history(
                    "i33-put-changed-prepare-refused",
                    &I33_CHANGED_RETRY,
                    I33_CHANGED_WITNESSES,
                    I33_OBLIGATIONS,
                    Expect::Pass,
                ),
                1,
            ),
            [0, 0],
        ),
        &[I33_PUBLISHED, I33_CHANGED, I33_ANSWER_READ],
    ),
    control(
        getting(
            uploading(
                history(
                    "i33-put-unchanged-prepare-replayed",
                    &I33_UNCHANGED_RETRY,
                    I33_UNCHANGED_WITNESSES,
                    I33_OBLIGATIONS,
                    Expect::Pass,
                ),
                1,
            ),
            [0, 0],
        ),
        &[I33_PUBLISHED, I33_UNCHANGED, I33_ANSWER_READ],
    ),
    control(
        getting(
            uploading(
                history(
                    "i33-put-unchanged-judged-changed",
                    &I33_JUDGED_CHANGED,
                    I33_UNCHANGED_WITNESSES,
                    I33_OBLIGATIONS,
                    Expect::Violation(Obligation::History, "a changed retry replayed the attempt"),
                ),
                1,
            ),
            [0, 0],
        ),
        &[I33_PUBLISHED, I33_UNCHANGED, I33_ANSWER_READ],
    ),
    control(
        getting(
            uploading(
                history(
                    "i33-put-unchanged-retired-as-changed",
                    &I33_RETIRED_AS_CHANGED,
                    I33_UNCHANGED_WITNESSES,
                    I33_OBLIGATIONS,
                    Expect::Violation(Obligation::History, "a changed retry replayed the attempt"),
                ),
                1,
            ),
            [0, 0],
        ),
        &[I33_PUBLISHED, I33_UNCHANGED, I33_ANSWER_READ, I33_AGAIN],
    ),
];

/// I32: the owner's PUT ACKs name no grant and no receipt base beyond the
/// fragment count of the upload's manifest. Both histories upload one
/// object under key 1 with no metadata over a link whose chain only taps
/// it, so the link records every frame it carries. Once the client holds
/// the owner's cumulative receipt of every fragment, and before any step
/// waits for the upload's result, a step compares the receipt the client
/// holds and the base and grant of every PUT ACK the tap recorded with the
/// object's fragment count; a base or a grant above the count is the rule.
/// The count is computed here from the object's length and a fragment
/// length written out, not through `FragmentGeometry::fragments`, which the
/// owner, the client and the frame grammar share. The upload then
/// publishes, and a GET of key 1 reads the object back exactly.
/// `i32-put-whole-fragments-within-their-count` uploads 32,768 bytes,
/// exactly four fragments: a length that is a whole number of fragments is
/// the case in which `length / 8192 + 1` and the ceiling differ, and four
/// fragments are as many as the owner's PUT window, so READY's grant stays
/// within the count either way.
/// `i32-put-short-last-fragment-within-its-count` uploads one byte less,
/// whose count is four under either way of counting. A premise that fails
/// to form ends the history unsuccessful under its witness: the receipt of
/// every fragment, which an upload decided without it leaves unformed, a
/// PUT ACK on the tap, and the publication.
/// The comparison has four clauses: the base and the grant of the
/// client's receipt, and the base and the grant of each ACK on the tap.
/// Each has a control that runs the first history's steps and fails
/// through it alone: the control compares its one field with one fragment
/// fewer than the object holds and the other three with the object's
/// count. The receipt of every fragment and the ACK that carried it hold
/// the count in both fields, so the lowered field lies beyond its bound.
///
/// Property: the `net::frame` module documentation, "PUT READY carries the
/// manifest and the initial cumulative grant, at most the count" and "PUT
/// ACK carries the manifest, the cumulative receipt base, a receipt mask
/// naming only fragments below the grant, and the cumulative grant, from
/// the base to the count", and the check of an attempt's owner rows in
/// `oracle::attempts`, which raises the rule text over every history's
/// recorded rows; the oracle's test
/// `an_ack_and_a_fragment_stay_within_the_attempt_manifest` of
/// `oracle::history_tests::remote_put` holds the oracle to it. The text is
/// in `narrate/rules.rs`, and the obligation record
/// `incident-histories-hold-their-witnesses-and-replay` of
/// `verification/obligations.json` lists it for the four controls.
const I32_TAPPED: &str = "the link tapped with no rule";
const I32_RECEIPT: &str = "the client held the receipt of every fragment";
const I32_CARRIED: &str = "the tap recorded a PUT ACK";
const I32_WITHIN: &str = "every receipt and ACK stayed within the count";

/// Bytes of one fragment, written out so the count below does not go
/// through the cache's geometry code.
const I32_FRAGMENT_BYTES: usize = 8192;
const _: () = assert!(I32_FRAGMENT_BYTES == FRAGMENT_LEN as usize);

/// The first history's object: exactly four fragments.
const I32_WHOLE_LEN: usize = 32_768;
/// The second history's object: one byte shorter, four fragments with a
/// short last one.
const I32_SHORT_LEN: usize = I32_WHOLE_LEN - 1;

/// Fragments of an object of `len` bytes: the ceiling of `len / 8192`.
const fn i32_count(len: usize) -> u32 {
    let whole = len / I32_FRAGMENT_BYTES;
    let rest = len % I32_FRAGMENT_BYTES;
    (whole + if rest == 0 { 0 } else { 1 }) as u32
}

const _: () = assert!(I32_WHOLE_LEN.is_multiple_of(I32_FRAGMENT_BYTES));
const _: () = assert!(i32_count(I32_WHOLE_LEN) == 4 && i32_count(I32_SHORT_LEN) == 4);

/// Sets a chain with no rule and one tap, so the link records what it
/// carries and changes nothing.
fn i32_tap_only(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let chain = Chain::new(Vec::new(), &[0], &MANIFEST).expect("a bounded chain");
    world.scene.nets[0].borrow_mut().set_rules(chain);
    mark(world, I32_TAPPED)
}

/// Starts the upload of `object` under key 1 and records it as the one
/// object a later read may return.
fn i32_begin_with(world: &mut Mixed<'_, '_, '_>, object: Vec<u8>, now: u64) -> u64 {
    world.history.fragment = 0;
    world.history.allowed = vec![object.clone()];
    put_begin_with(world, CacheVersion(0), object, LABEL_B, now)
}

fn i32_begin_whole(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i32_begin_with(world, payload(I32_WHOLE_LEN, 5), now)
}

fn i32_begin_short(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i32_begin_with(world, payload(I32_SHORT_LEN, 5), now)
}

/// The object the begin step recorded.
fn i32_uploaded<'w>(world: &'w Mixed<'_, '_, '_>) -> &'w [u8] {
    world.history.allowed.first().expect("an upload begun")
}

fn i32_prepare(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let body = i32_uploaded(world).len();
    prepare_len(world, body)
}

/// Supplies every fragment, resuming at the first the client refused.
fn i32_supply(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let object = i32_uploaded(world).to_vec();
    supply_below(world, &object, i32_count(object.len()))
}

/// The client holds the owner's cumulative receipt of every fragment of the
/// object.
fn i32_every_fragment_acked(world: &Mixed<'_, '_, '_>) -> bool {
    let fragments = i32_count(i32_uploaded(world).len());
    world
        .history
        .put
        .and_then(|id| world.scene.clients[0].put_receipt(id))
        .is_some_and(|(_, base, _)| base >= fragments)
}

/// The receipt of every fragment arrived, or the upload is decided, after
/// which no receipt follows: the wait for the receipt ends either way.
fn i32_acked_or_decided(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    i32_every_fragment_acked(world) || put_decided(world, now)
}

/// The receipt base and the grant of each PUT ACK the tap recorded.
fn i32_acks(world: &Mixed<'_, '_, '_>) -> Vec<(Option<u32>, Option<u32>)> {
    world.scene.nets[0]
        .borrow()
        .rules()
        .captures()
        .iter()
        .filter(|capture| capture.kind == Some(Kind::PutAck))
        .map(|capture| (capture.index, capture.grant))
        .collect()
}

/// The bound each field of the comparison is judged against. The passing
/// histories hold all four at the object's fragment count, and each
/// control lowers one.
#[derive(Clone, Copy)]
struct I32Bounds {
    receipt_base: u32,
    receipt_grant: u32,
    ack_base: u32,
    ack_grant: u32,
}

/// The object's fragment count as the bound of every field.
fn i32_bounds(world: &Mixed<'_, '_, '_>) -> I32Bounds {
    let count = i32_count(i32_uploaded(world).len());
    I32Bounds {
        receipt_base: count,
        receipt_grant: count,
        ack_base: count,
        ack_grant: count,
    }
}

/// Forms the premise that the client holds the receipt of every fragment,
/// then checks the base and the grant of that receipt and of every PUT ACK
/// the tap recorded, each against its bound in `bounds`. An upload decided
/// without that receipt ends the run unsuccessful under the premise. The
/// premise comes first because the rule's kill counts only with the
/// receipt witnessed.
fn i32_judge_within(world: &mut Mixed<'_, '_, '_>, bounds: I32Bounds) -> u64 {
    let id = world.history.put.expect("a PUT");
    let acked = i32_every_fragment_acked(world);
    if premised(world, acked, I32_RECEIPT) == 0 {
        return 0;
    }
    let held = world.scene.clients[0].put_receipt(id);
    let carried = i32_acks(world);
    let receipt_beyond = held
        .is_some_and(|(_, base, grant)| base > bounds.receipt_base || grant > bounds.receipt_grant);
    let ack_beyond = carried.iter().any(|&(base, grant)| {
        base.is_some_and(|base| base > bounds.ack_base)
            || grant.is_some_and(|grant| grant > bounds.ack_grant)
    });
    if receipt_beyond || ack_beyond {
        return fail(
            world,
            Obligation::History,
            rule!("an owner row beyond the attempt's manifest"),
        );
    }
    if !carried.is_empty() {
        mark(world, I32_CARRIED);
    }
    mark(world, I32_WITHIN)
}

/// The judgment against the object's fragment count.
fn i32_receipt_within(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let bounds = i32_bounds(world);
    i32_judge_within(world, bounds)
}

/// A control: the base of the client's receipt is judged against one
/// fragment fewer than the object holds.
fn i32_receipt_base_one_fewer(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let bounds = i32_bounds(world);
    i32_judge_within(
        world,
        I32Bounds {
            receipt_base: bounds.receipt_base - 1,
            ..bounds
        },
    )
}

/// A control: the grant of the client's receipt is judged against one
/// fragment fewer than the object holds.
fn i32_receipt_grant_one_fewer(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let bounds = i32_bounds(world);
    i32_judge_within(
        world,
        I32Bounds {
            receipt_grant: bounds.receipt_grant - 1,
            ..bounds
        },
    )
}

/// A control: the base of each PUT ACK on the tap is judged against one
/// fragment fewer than the object holds.
fn i32_ack_base_one_fewer(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let bounds = i32_bounds(world);
    i32_judge_within(
        world,
        I32Bounds {
            ack_base: bounds.ack_base - 1,
            ..bounds
        },
    )
}

/// A control: the grant of each PUT ACK on the tap is judged against one
/// fragment fewer than the object holds.
fn i32_ack_grant_one_fewer(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let bounds = i32_bounds(world);
    i32_judge_within(
        world,
        I32Bounds {
            ack_grant: bounds.ack_grant - 1,
            ..bounds
        },
    )
}

/// The GET of key 1 reads the uploaded object exactly.
fn i32_read_back(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let object = i32_uploaded(world).to_vec();
    fresh_exact_of(world, &object)
}

const I32_WHOLE: [Step; 9] = [
    step("set-chain", always, i32_tap_only),
    step("put-begin", active_put, i32_begin_whole),
    step("put-prepare", always, i32_prepare),
    step("put-supply", always, i32_supply),
    step("receipt", i32_acked_or_decided, i32_receipt_within),
    step("put-result", put_decided, ended_published),
    step("key-get", uploader_idle, fresh_get),
    step("key-read", fresh_decided, i32_read_back),
    JUDGE,
];

const I32_SHORT: [Step; 9] = replaced(
    I32_WHOLE,
    "put-begin",
    step("put-begin", active_put, i32_begin_short),
);

/// The script of a control of the comparison: the first history's steps,
/// with the receipt step under `name` running `run`.
const fn i32_judged(name: &'static str, run: fn(&mut Mixed<'_, '_, '_>, u64) -> u64) -> [Step; 9] {
    replaced(I32_WHOLE, "receipt", step(name, i32_acked_or_decided, run))
}

const I32_SMALLER_RECEIPT_BASE: [Step; 9] = i32_judged(
    "receipt-base-judged-by-a-smaller-count",
    i32_receipt_base_one_fewer,
);
const I32_SMALLER_RECEIPT_GRANT: [Step; 9] = i32_judged(
    "receipt-grant-judged-by-a-smaller-count",
    i32_receipt_grant_one_fewer,
);
const I32_SMALLER_ACK_BASE: [Step; 9] =
    i32_judged("ack-base-judged-by-a-smaller-count", i32_ack_base_one_fewer);
const I32_SMALLER_ACK_GRANT: [Step; 9] = i32_judged(
    "ack-grant-judged-by-a-smaller-count",
    i32_ack_grant_one_fewer,
);

const I32_WITNESSES: &[&str] = &[
    I32_TAPPED,
    "upload begun",
    "upload prepared",
    "upload DATA supplied",
    I32_RECEIPT,
    I32_CARRIED,
    I32_WITHIN,
    ENDED_PUBLISHED,
    "qualified exact read",
];

/// The marks a kill of the rule needs: the tap set and the receipt of every
/// fragment.
const I32_PREMISE: &[&str] = &[I32_TAPPED, I32_RECEIPT];

const I32_OBLIGATIONS: &[Obligation] = &[Obligation::History];

/// A control of the comparison: `script` over the whole-fragment object,
/// declared to fail through the rule under the family's premise.
const fn i32_control(name: &'static str, script: &'static [Step]) -> History {
    control(
        sourcing(
            uploading(
                history(
                    name,
                    script,
                    I32_WITNESSES,
                    I32_OBLIGATIONS,
                    Expect::Violation(
                        Obligation::History,
                        "an owner row beyond the attempt's manifest",
                    ),
                ),
                1,
            ),
            I32_WHOLE_LEN as u32,
        ),
        I32_PREMISE,
    )
}

/// The read of the ready uploads' lanes that a control replaces.
#[derive(Clone, Copy, PartialEq, Eq)]
enum I10Read {
    /// The read between the take turn and the owner's next turn.
    Between,
    /// The read after the owner's next turn.
    After,
}

/// I10 with the lanes read between the two turns. Runs the take turn
/// through [`i10_take_turn`], with its device submit unwinding when
/// `unwinds`. The step then reads the ready uploads' lanes, runs the
/// owner's next turn and reads them again; a held count that differs from
/// its lane ring's entries at either read is the rule. The first read
/// comes before any other owner turn, so a record that an unwound receive
/// left ready with a fragment counted and no longer in the ring fails here
/// and not through the next turn's unwind.
///
/// The held count is the one check this step judges, where [`i10_take`]
/// also judges the two turns' unwinds. Here an unwind other than the
/// driver's scripted one, or any unwind of an unarmed take turn, is
/// resumed and ends the run as a panic, and the next turn's return is a
/// premise. After the unarmed take turn's witness, the first read must
/// find a ready upload, since the write the turn submitted has no terminal
/// yet. A control's `plant` names the read that reports a held fragment
/// its lane ring lacks.
fn i10_take_reading(
    world: &mut Mixed<'_, '_, '_>,
    now: u64,
    unwinds: bool,
    plant: Option<I10Read>,
) -> u64 {
    let Some(taken) = i10_take_turn(world, now, unwinds) else {
        return STAY;
    };
    let returned = match taken.turn {
        Ok(()) => true,
        Err(payload) if unwinds && i10_driver_unwound(&*payload) => false,
        Err(payload) => std::panic::resume_unwind(payload),
    };
    let (witness, formed) = i10_take_witness(world, unwinds, returned, taken.before, taken.wire);
    if !formed {
        world.first.record(Failure::Unsuccessful(witness));
        return 0;
    }
    mark(world, witness);
    let (ready, differs) = i10_lanes(world, plant == Some(I10Read::Between));
    if differs {
        return fail(
            world,
            Obligation::Contain,
            rule!("an upload's held count left its lane ring's entries"),
        );
    }
    if !unwinds {
        if ready == 0 {
            world.first.record(Failure::Unsuccessful(
                "the read after the take turn found the upload ready",
            ));
            return 0;
        }
        mark(world, "the read after the take turn found the upload ready");
    }
    if i10_turn(world, now).is_err() {
        world
            .first
            .record(Failure::Unsuccessful(I10_READING_RETURNED));
        return 0;
    }
    mark(world, I10_READING_RETURNED);
    let (_, differs) = i10_lanes(world, plant == Some(I10Read::After));
    if differs {
        return fail(
            world,
            Obligation::Contain,
            rule!("an upload's held count left its lane ring's entries"),
        );
    }
    mark(world, I10_HELD_COUNT_READ)
}

fn i10_take_reading_unwound(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i10_take_reading(world, now, true, None)
}

/// The same turns and reads with no unwind armed.
fn i10_take_reading_submitted(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i10_take_reading(world, now, false, None)
}

/// A control: the read between the unwound take turn and the owner's next
/// turn reports an upload holding one fragment its lane ring lacks.
fn i10_take_reading_differs_between(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i10_take_reading(world, now, true, Some(I10Read::Between))
}

/// A control: the read after the owner's next turn reports an upload
/// holding one fragment its lane ring lacks.
fn i10_take_reading_differs_after(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i10_take_reading(world, now, true, Some(I10Read::After))
}

/// Collects the upload once the client decided it. Its outcome is a
/// premise here: the upload whose write submit unwound must not be
/// `Published`, and the one whose write was submitted must be.
fn i10_collect(world: &mut Mixed<'_, '_, '_>, publishes: bool) -> u64 {
    let id = world.history.put.expect("a PUT");
    let Some(outcome) = world.collect_put(id) else {
        world
            .first
            .record(Failure::Unsuccessful("the client decided the upload"));
        return 0;
    };
    if !publishes {
        let _ = world.scene.clients[0].abandon(id);
    }
    let _ = world.scene.clients[0].retire(id);
    mark(world, "the client decided the upload");
    let (witness, formed) = if publishes {
        ("upload published", outcome == UploadOutcome::Published)
    } else {
        (
            "the upload whose write submit unwound ended unpublished",
            outcome != UploadOutcome::Published,
        )
    };
    if !formed {
        world.first.record(Failure::Unsuccessful(witness));
        return 0;
    }
    mark(world, witness)
}

fn i10_collect_unpublished(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i10_collect(world, false)
}

fn i10_collect_published(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i10_collect(world, true)
}

/// Closes the owner under `catch_unwind`; a close that unwinds leaves its
/// witness unformed.
fn i10_close_as_premise(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if i10_closed(world, now).is_none() {
        world
            .first
            .record(Failure::Unsuccessful("the owner closed"));
        return 0;
    }
    mark(world, "the owner closed")
}

const I10_READING_UNWOUND: [Step; 6] = [
    step("put-begin", i9_refresh_ended, put_begin),
    step("put-prepare", active_put, put_prepare),
    step("take-unwound", put_granted, i10_take_reading_unwound),
    step("put-result", put_decided, i10_collect_unpublished),
    step("close", always, i10_close_as_premise),
    JUDGE,
];

const I10_READING_SUBMITTED: [Step; 6] = replaced(
    replaced(
        I10_READING_UNWOUND,
        "take-unwound",
        step("take-submitted", put_granted, i10_take_reading_submitted),
    ),
    "put-result",
    step("put-result", put_decided, i10_collect_published),
);

const I10_READING_DIFFERS_BETWEEN: [Step; 6] = replaced(
    I10_READING_UNWOUND,
    "take-unwound",
    step(
        "take-read-between-differs",
        put_granted,
        i10_take_reading_differs_between,
    ),
);

const I10_READING_DIFFERS_AFTER: [Step; 6] = replaced(
    I10_READING_UNWOUND,
    "take-unwound",
    step(
        "take-read-after-differs",
        put_granted,
        i10_take_reading_differs_after,
    ),
);

const I10_READING_UNWOUND_WITNESSES: &[&str] = &[
    "upload prepared",
    "the owner's turn unwound in the upload's write submit",
    I10_READING_RETURNED,
    I10_HELD_COUNT_READ,
    "the client decided the upload",
    "the upload whose write submit unwound ended unpublished",
    "the owner closed",
];

const I10_READING_SUBMITTED_WITNESSES: &[&str] = &[
    "upload prepared",
    "the owner's turn submitted the upload's write",
    "the read after the take turn found the upload ready",
    I10_READING_RETURNED,
    I10_HELD_COUNT_READ,
    "the client decided the upload",
    "upload published",
    "the owner closed",
];

/// The held count against the lane ring is the one check these two
/// histories judge; an unwinding next turn or close, an undecided upload
/// and a publication after an unwound submit leave a witness unformed.
const I10_READING: &[Obligation] = &[Obligation::Contain];

/// The premise of the reading step's second read: the owner's turn after
/// the first read returned. [`i10_next_turn`] marks its own text for that
/// turn after it judged it, and that text credits Contain.
const I10_READING_RETURNED: &str = "the turn after the first read returned";

const I10_READING_RETURNED_PREMISE: &[&str] = &[
    "upload prepared",
    "the owner's turn unwound in the upload's write submit",
    I10_READING_RETURNED,
];

/// I31: no attempt validates one fragment twice. The owner validates and
/// retains each fragment of an upload once; a resend of a fragment it
/// already consumed is compared with what it holds of the first copy and is
/// not retained again. Both histories run one upload of the three-fragment
/// long object while the owner records every fragment it validates. The
/// client supplies the first two fragments and keeps the last back, so the
/// owner consumes both while the upload cannot publish. Each history waits
/// for the link to carry the DATA its premise names toward the owner, waits
/// [`I31_SETTLE_TURNS`] link turns more so the owner has polled what the
/// link carried, and reads the owner's record while the upload is open: a
/// fill of the key whose record names one fragment index twice is the rule.
/// The history then lets the client's receipts through, supplies the last
/// fragment, requires the upload published and reads the key back as the
/// uploaded object. `i31-put-consumed-fragments-resent` drops every PUT ACK
/// toward the client, so the client's retry resends both fragments under
/// new sequences; its premise is that the link carried each of the two
/// indexes toward the owner at least twice and dropped at least one ACK.
/// `i31-put-fragments-carried-once` drops nothing; its premise is that the
/// link carried each of the two indexes toward the owner. A premise that
/// does not form, an incomplete validation record included, ends the run
/// unsuccessful under its name.
const I31_DROP_ARMED: &str = "an ACK drop armed";
const I31_TAP_ARMED: &str = "the link records its frames";
const I31_PREPARED: &str = "upload prepared";
const I31_SUPPLIED: &str = "two of three fragments supplied";
const I31_RESENT: &str =
    "the link carried each supplied fragment twice toward the owner with its ACKs dropped";
const I31_CARRIED: &str = "the link carried each supplied fragment toward the owner";
const I31_ONCE: &str = "the owner validated each supplied fragment once";
const I31_HEALED: &str = "the link carries ACKs again and the last fragment is supplied";
const I31_PUBLISHED: &str = "upload published";
const I31_EXACT: &str = "qualified exact read";

/// Link turns the history waits after the link carried the DATA its premise
/// names, so the owner has polled it.
const I31_SETTLE_TURNS: u64 = 100;

/// Fragments the client supplies before the record is read; the long object
/// has one more.
const I31_SUPPLIED_FRAGMENTS: u32 = 2;

/// The link drops every PUT ACK toward the client, and the owner records
/// the fragments it validates.
fn i31_drop_acks(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.scene.owner.track_put_validation();
    let acks = Selector::All(vec![Selector::Kind(Kind::PutAck), Selector::Toward(CLIENT)]);
    set_rules(world, vec![Rule::new(acks, Effect::Drop)]);
    mark(world, I31_DROP_ARMED)
}

/// The link changes no frame and records each one it carries.
fn i31_tap_only(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.scene.owner.track_put_validation();
    set_rules(world, Vec::new());
    mark(world, I31_TAP_ARMED)
}

/// Begins the upload of the long object. The history's deadline is the
/// client's own for the request.
fn i31_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.history.fragment = 0;
    world.history.deadline = now + super::super::WAIT_US;
    world.history.wake = Some(world.history.deadline + 1);
    put_begin_with(world, CacheVersion(0), long_b(), LABEL_B, now)
}

/// Supplies the first two fragments and keeps the last back.
fn i31_supply(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let object = long_b();
    while world.history.fragment < I31_SUPPLIED_FRAGMENTS {
        let at = (world.history.fragment * FRAGMENT_LEN) as usize;
        let end = at + FRAGMENT_LEN as usize;
        if world.scene.clients[0]
            .supply(id, world.history.fragment, &object[at..end])
            .is_err()
        {
            return STAY;
        }
        world.history.fragment += 1;
    }
    let short = object.len().div_ceil(FRAGMENT_LEN as usize) as u32 == I31_SUPPLIED_FRAGMENTS + 1;
    premised(world, short, I31_SUPPLIED)
}

/// What the link has taken so far: the least number of PUT DATA frames it
/// carried toward the owner over the supplied fragment indexes, and the PUT
/// ACKs toward the client it dropped.
fn i31_taken(world: &Mixed<'_, '_, '_>) -> (usize, usize) {
    let net = world.scene.nets[0].borrow();
    let captures = net.rules().captures();
    let carried = |index: u32| {
        captures
            .iter()
            .filter(|capture| {
                capture.kind == Some(Kind::PutData)
                    && capture.toward == OWNER_SIDE
                    && capture.index == Some(index)
                    && capture.decision.drop.is_none()
            })
            .count()
    };
    let least = (0..I31_SUPPLIED_FRAGMENTS).map(carried).min().unwrap_or(0);
    let dropped = captures
        .iter()
        .filter(|capture| {
            capture.kind == Some(Kind::PutAck)
                && capture.toward == CLIENT
                && capture.decision.drop.is_some()
        })
        .count();
    (least, dropped)
}

fn i31_each_resent(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    i31_taken(world).0 >= 2 || now > world.history.deadline
}

fn i31_each_carried(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    i31_taken(world).0 >= 1 || now > world.history.deadline
}

/// Sets the wait that lets the owner poll what the link carried.
fn i31_settle_from(world: &mut Mixed<'_, '_, '_>, now: u64) {
    world.history.arrival = now + I31_SETTLE_TURNS * super::super::LINK_TURN_US;
    world.history.wake = Some(world.history.arrival + 1);
}

/// The premise of the resending history: the client resent both fragments
/// toward the owner while its ACKs were dropped, and the upload is still
/// undecided.
fn i31_note_resent(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let (least, dropped) = i31_taken(world);
    let undecided = world.scene.clients[0].put_outcome(id).is_none();
    i31_settle_from(world, now);
    premised(world, least >= 2 && dropped >= 1 && undecided, I31_RESENT)
}

/// The premise of the prompt history: the link carried both fragments
/// toward the owner and the upload is still undecided.
fn i31_note_carried(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let (least, _) = i31_taken(world);
    let undecided = world.scene.clients[0].put_outcome(id).is_none();
    i31_settle_from(world, now);
    premised(world, least >= 1 && undecided, I31_CARRIED)
}

fn i31_settled(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    now > world.history.arrival
}

/// Reads the owner's validation record: no fill of the key names one
/// fragment index twice. The premise is a complete record that names each
/// supplied index of one fill. A control passes `repeated`: its judgment
/// then reads the record with its first validation named a second time;
/// the premise is read from the owner's own record.
fn i31_judge_record(world: &mut Mixed<'_, '_, '_>, repeated: bool) -> u64 {
    let (validations, overflow) = world.scene.owner.put_validated();
    let mut ours: Vec<(u64, u32)> = validations
        .iter()
        .filter(|validation| validation.key == key(1))
        .map(|validation| (validation.serial, validation.index))
        .collect();
    let each = ours.first().is_some_and(|&(serial, _)| {
        (0..I31_SUPPLIED_FRAGMENTS).all(|index| ours.contains(&(serial, index)))
    });
    if overflow || !each {
        return premised(world, false, I31_ONCE);
    }
    if repeated {
        ours.extend(ours.first().copied());
    }
    let twice = ours
        .iter()
        .enumerate()
        .any(|(at, named)| ours[..at].contains(named));
    if twice {
        return fail(
            world,
            Obligation::History,
            rule!("an attempt validated one fragment twice"),
        );
    }
    mark(world, I31_ONCE)
}

fn i31_read_once(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i31_judge_record(world, false)
}

/// A control: the owner's record is read with one validation named twice,
/// as an owner that validated a resent fragment again would record.
fn i31_read_twice(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i31_judge_record(world, true)
}

/// Lets every frame through again and supplies the last fragment.
fn i31_heal_and_finish(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let object = long_b();
    let at = (I31_SUPPLIED_FRAGMENTS * FRAGMENT_LEN) as usize;
    if world.history.fragment == I31_SUPPLIED_FRAGMENTS {
        set_rules(world, Vec::new());
        world.history.wake = Some(world.history.deadline + 1);
        world.history.fragment += 1;
    }
    match world.scene.clients[0].supply(id, I31_SUPPLIED_FRAGMENTS, &object[at..]) {
        Ok(_) => mark(world, I31_HEALED),
        Err(_) => STAY,
    }
}

fn i31_read_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fresh_exact_of(world, &long_b())
}

const I31_RESENDING: [Step; 11] = [
    step("arm", always, i31_drop_acks),
    step("put-begin", active_put, i31_begin),
    step("put-prepare", always, long_prepare),
    step("put-supply", always, i31_supply),
    step("carried", i31_each_resent, i31_note_resent),
    step("validated-once", i31_settled, i31_read_once),
    step("heal", always, i31_heal_and_finish),
    step("put-result", put_decided, put_published),
    step("qualified-get", active_put, fresh_get),
    step("qualified-read", fresh_decided, i31_read_exact),
    JUDGE,
];

const I31_PROMPT: [Step; 11] = replaced(
    replaced(I31_RESENDING, "arm", step("arm", always, i31_tap_only)),
    "carried",
    step("carried", i31_each_carried, i31_note_carried),
);

/// The control of the owner's record: the steps of
/// `i31-put-consumed-fragments-resent`, with the record judged as naming
/// one validation twice.
const I31_RESENDING_TWICE: [Step; 11] = replaced(
    I31_RESENDING,
    "validated-once",
    step("validated-judged-twice", i31_settled, i31_read_twice),
);

/// The mark the resending history holds before it reads the owner's record.
const I31_RESENDING_PREMISE: &[&str] = &[I31_RESENT];

const I31_RESENDING_WITNESSES: &[&str] = &[
    I31_DROP_ARMED,
    I31_PREPARED,
    I31_SUPPLIED,
    I31_RESENT,
    I31_ONCE,
    I31_HEALED,
    I31_PUBLISHED,
    I31_EXACT,
];

const I31_PROMPT_WITNESSES: &[&str] = &[
    I31_TAP_ARMED,
    I31_PREPARED,
    I31_SUPPLIED,
    I31_CARRIED,
    I31_ONCE,
    I31_HEALED,
    I31_PUBLISHED,
    I31_EXACT,
];

const I31_OBLIGATIONS: &[Obligation] = &[Obligation::History];

const BYTES_HISTORY: &[Obligation] = &[Obligation::Bytes, Obligation::History];
const I2: &[Obligation] = &[
    Obligation::Contain,
    Obligation::Bytes,
    Obligation::Custody,
    Obligation::Progress,
];
const I4: &[Obligation] = &[
    Obligation::Resources,
    Obligation::History,
    Obligation::Progress,
];
const I5_OBLIGATIONS: &[Obligation] = &[Obligation::Resources, Obligation::Progress];
const I3_GET: &[Obligation] = &[Obligation::Bytes, Obligation::Progress];
const I3_HOLE: &[Obligation] = &[
    Obligation::Bytes,
    Obligation::History,
    Obligation::Custody,
    Obligation::Progress,
];
const I3_STALLED: &[Obligation] = &[Obligation::Custody, Obligation::History];
const I3_UNSTALLED: &[Obligation] = &[Obligation::History];
const I3_DUPLICATE: &[Obligation] = &[
    Obligation::Contain,
    Obligation::Bytes,
    Obligation::History,
    Obligation::Resources,
    Obligation::Progress,
];
pub(super) const I3_CREDIT: &[Obligation] = &[Obligation::Resources];
const I3_RESULT: &[Obligation] = &[Obligation::Bytes, Obligation::History, Obligation::Progress];
const I3_ACK_LATE: &[Obligation] = &[Obligation::Resources];
const I3_UNTIL_RESULT: &[Obligation] = &[Obligation::History];
const I4_SHARE: &[Obligation] = &[Obligation::Resources, Obligation::Progress];
const I4_GET_SPACE_OBLIGATIONS: &[Obligation] = &[Obligation::History, Obligation::Progress];
const I4_SOURCE_LOST_OBLIGATIONS: &[Obligation] = &[Obligation::Resources, Obligation::History];
const I2_PUT_OBLIGATIONS: &[Obligation] = &[
    Obligation::Contain,
    Obligation::Custody,
    Obligation::Progress,
];
const I1: &[Obligation] = &[Obligation::Bytes, Obligation::History, Obligation::Custody];

/// I11: a resident published earlier in an index chain is still read after
/// an insert into that chain. The `index::summary` module documentation
/// states that a chain's summary word never excludes a present tag, because
/// an insert stores the exact union over the chain's occupied pairs; a word
/// that excluded the resident's tag would make its lookup miss. The scene
/// publishes key 1, the resident, before the run, and each root draws the
/// hasher's key pair, so each run takes as its other key the lowest key
/// from 2 up that [`i11_joins_chain`] accepts under that pair.
/// `i11-resident-read-after-insert` uploads an object under the other key,
/// requires the owner's index to bind it, and then reads the resident with
/// a GET of client 1, which must complete with the resident's exact bytes.
/// `i11-resident-read-alone` runs the same GET with nothing bound under
/// the other key. `i11-resident-read-judged-missed` is the control: the
/// first history's steps with the resident's GET judged as a miss.
const I11_SHARED: &str =
    "the other key's insert joins the resident's chain with other summary bits";
const I11_INSERTED: &str = "the owner's index bound the uploaded key before the resident's GET";
const I11_ALONE: &str = "the owner's index bound nothing under the other key";
const I11_ISSUED: &str = "the resident's GET was issued";
const I11_READ: &str = "the resident's GET completed with the resident's exact bytes";

/// Whether an insert of key `name` joins the resident's chain and leaves
/// the summary the resident needs: both keys route to one base bucket of
/// one shard, and the resident's tag selects a summary bit that `name`'s
/// tag does not, so a word holding `name`'s bits alone excludes the
/// resident.
fn i11_joins_chain(world: &Mixed<'_, '_, '_>, name: u8) -> bool {
    let storage = world.storage();
    let (Some(resident), Some(other)) = (storage.route(&key(1)), storage.route(&key(name))) else {
        return false;
    };
    let needed = crate::index::summary_bits(resident.tag());
    resident.shard() == other.shard()
        && resident.bucket() == other.bucket()
        && needed & !crate::index::summary_bits(other.tag()) != 0
}

/// The run's other key, marked as chosen; a run whose hasher routes no
/// key into the resident's chain ends unsuccessful.
fn i11_other(world: &mut Mixed<'_, '_, '_>) -> Option<u8> {
    let other = (2..=u8::MAX).find(|&name| i11_joins_chain(world, name));
    if other.is_none() {
        world.first.record(Failure::Unsuccessful(I11_SHARED));
    } else if !world.history.marks.contains(&I11_SHARED) {
        mark(world, I11_SHARED);
    }
    other
}

/// Starts client 0's PUT of `version_b` under the other key, registered
/// under `LABEL_B`.
fn i11_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let Some(other) = i11_other(world) else {
        return 0;
    };
    let Ok(id) = world.scene.clients[0].put(
        key(other),
        crate::storage::CacheVersion(0),
        now,
        super::super::WAIT_US,
    ) else {
        return STAY;
    };
    world.plan.puts -= 1;
    world
        .registry
        .borrow_mut()
        .register(key(other), LABEL_B, 0, version_b());
    world.history.put = Some(id);
    world.history.since = now;
    mark(world, "upload begun")
}

/// The premise after the upload's result and before the resident's GET:
/// the index binds the other key to its record, read from the index's
/// bindings and the record's key. A run without the binding ends
/// unsuccessful.
fn i11_inserted(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some(other) = i11_other(world) else {
        return 0;
    };
    if world.binding(other).is_none() {
        world.first.record(Failure::Unsuccessful(I11_INSERTED));
        return 0;
    }
    mark(world, I11_INSERTED)
}

/// The premise without the upload: the index binds nothing under the
/// other key.
fn i11_absent(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some(other) = i11_other(world) else {
        return 0;
    };
    if world.binding(other).is_some() {
        world.first.record(Failure::Unsuccessful(I11_ALONE));
        return 0;
    }
    mark(world, I11_ALONE)
}

/// Client 1's GET of the resident.
fn i11_get(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if old_get(world, now) == STAY {
        return STAY;
    }
    mark(world, I11_ISSUED)
}

/// Judges the resident's decided GET: anything but a complete read of its
/// exact bytes fails.
fn i11_judge(world: &mut Mixed<'_, '_, '_>, outcome: Option<Outcome>, bytes: &[u8]) -> u64 {
    if !super::cohorts::read_exact(outcome, bytes, &version_a()) {
        return fail(
            world,
            Obligation::Progress,
            rule!("unrelated work stalled or read bytes outside the visible versions"),
        );
    }
    mark(world, I11_READ)
}

fn i11_read(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.read(1);
    let get = world.gets[1].as_ref().expect("the resident's GET");
    let (outcome, bytes) = (get.outcome, get.bytes.clone());
    i11_judge(world, outcome, &bytes)
}

/// A control: the resident's GET is judged as the miss a summary word
/// without the resident's bits gives.
fn i11_read_as_missed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.read(1);
    i11_judge(world, Some(Outcome::Missing), &[])
}

const I11_AFTER_INSERT: [Step; 8] = [
    step("put-begin", active_put, i11_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("put-result", put_decided, put_published),
    step("other-bound", always, i11_inserted),
    step("resident-get", active_get, i11_get),
    step("resident-read", old_decided, i11_read),
    JUDGE,
];

const I11_JUDGED_MISSED: [Step; 8] = replaced(
    I11_AFTER_INSERT,
    "resident-read",
    step("resident-read-as-missed", old_decided, i11_read_as_missed),
);

const I11_NO_INSERT: [Step; 4] = [
    step("other-absent", always, i11_absent),
    step("resident-get", active_get, i11_get),
    step("resident-read", old_decided, i11_read),
    JUDGE,
];

const I11_AFTER_INSERT_WITNESSES: &[&str] = &[
    "upload published",
    I11_SHARED,
    I11_INSERTED,
    I11_ISSUED,
    I11_READ,
];

const I11_NO_INSERT_WITNESSES: &[&str] = &[I11_SHARED, I11_ALONE, I11_ISSUED, I11_READ];

const I11_PREMISE: &[&str] = &[I11_SHARED, I11_INSERTED, I11_ISSUED];

const I11: &[Obligation] = &[Obligation::Progress];

/// I14: an upload's outcome, once `Published`, stays `Published` when the
/// session that carried the upload is replaced. The oracle raises "a known
/// attempt result changed" from two result rows of one attempt
/// (`oracle/attempts.rs`, `judge_results`); the histories judge the client
/// through the same text. `i14-known-result-across-fresh-session` uploads
/// under key 1 and reads the outcome without retiring the upload, which
/// must read `Published`. The client then opens a fresh session beside its
/// active one. Once its active session epoch changed, which is when the
/// client ends the replaced session's requests, the same upload is read
/// again and must still read `Published`; it is retired only after that
/// second reading. `i14-known-result-in-one-session` takes the same two
/// readings with the session left as it is. A premise that does not form
/// ends the run unsuccessful under its name. `i14-known-result-changed` is a
/// control: the first history's steps, with the second reading judged as
/// `Failed(TimedOut)`. `i14-known-result-dropped` is a second control: the
/// same steps, with the second reading judged as absent.
const I14_FIRST_PUBLISHED: &str = "the first reading was Published";
const I14_OPENED: &str = "a fresh session opened";
const I14_REPLACED: &str = "the session was replaced";
const I14_KEPT: &str = "the session stayed";
const I14_STAYED: &str = "the known result stayed";

/// The first reading of the decided upload, collected and left unretired,
/// with the epoch of the session that carried it. A reading other than
/// `Published` forms no premise.
fn i14_first_reading(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    world.history.old_epoch = world.scene.clients[0].session_epoch();
    let carried = world.history.old_epoch.is_some();
    premised(
        world,
        carried && outcome == Some(UploadOutcome::Published),
        I14_FIRST_PUBLISHED,
    )
}

/// Opens a fresh session beside the active one; the wait for its
/// activation starts here.
fn i14_open_fresh(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.scene.clients[0].session(now);
    world.history.since = now;
    mark(world, I14_OPENED)
}

/// The client's active session is another than the one that carried the
/// upload.
fn i14_session_replaced(world: &Mixed<'_, '_, '_>) -> bool {
    let epoch = world.scene.clients[0].session_epoch();
    world.active(0) && epoch.is_some() && epoch != world.history.old_epoch
}

/// The fresh session replaced the old one, or the wait a request is given
/// passed without it.
fn i14_replaced_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    i14_session_replaced(world) || now >= world.history.since + super::super::WAIT_US
}

/// The second reading of the same upload, which fails unless it still
/// reads `Published`.
fn i14_second_reading(world: &mut Mixed<'_, '_, '_>) -> u64 {
    let id = world.history.put.expect("a PUT");
    let again = world.scene.clients[0].put_outcome(id);
    i14_judge_second(world, again)
}

/// The first reading established `Published`; the second, `again`, must
/// match.
fn i14_judge_second(world: &mut Mixed<'_, '_, '_>, again: Option<UploadOutcome>) -> u64 {
    let id = world.history.put.expect("a PUT");
    if again != Some(UploadOutcome::Published) {
        if let Some(again) = again {
            world
                .collected
                .add(super::super::bundle::Collected::Put(0, 0, again));
        }
        return fail(
            world,
            Obligation::History,
            rule!("a known attempt result changed"),
        );
    }
    let _ = world.scene.clients[0].retire(id);
    mark(world, I14_STAYED)
}

/// Reads the upload again once the client's session epoch changed.
fn i14_reread_replaced(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let formed = i14_session_replaced(world);
    if premised(world, formed, I14_REPLACED) == 0 {
        return 0;
    }
    i14_second_reading(world)
}

/// A control: once the session was replaced, the second reading is judged
/// as `Failed(TimedOut)`, as a client that ended the replaced session's
/// published upload with its other requests would report it.
fn i14_reread_changed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let formed = i14_session_replaced(world);
    if premised(world, formed, I14_REPLACED) == 0 {
        return 0;
    }
    i14_judge_second(world, Some(UploadOutcome::Failed(Status::TimedOut)))
}

/// A control: once the session was replaced, the second reading is judged
/// as absent, as a client that released the replaced session's published
/// upload with its other requests would report it.
fn i14_reread_dropped(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let formed = i14_session_replaced(world);
    if premised(world, formed, I14_REPLACED) == 0 {
        return 0;
    }
    i14_judge_second(world, None)
}

/// Reads the upload again while the session that carried it is still the
/// active one.
fn i14_reread_kept(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let epoch = world.scene.clients[0].session_epoch();
    let formed = world.active(0) && epoch == world.history.old_epoch;
    if premised(world, formed, I14_KEPT) == 0 {
        return 0;
    }
    i14_second_reading(world)
}

const I14_FRESH_SESSION: [Step; 7] = [
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("first-reading", put_decided, i14_first_reading),
    step("fresh-session", always, i14_open_fresh),
    step("second-reading", i14_replaced_or_late, i14_reread_replaced),
    JUDGE,
];

const I14_ONE_SESSION: [Step; 6] = [
    step("put-begin", active_put, put_begin),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("first-reading", put_decided, i14_first_reading),
    step("second-reading", always, i14_reread_kept),
    JUDGE,
];

const I14_RESULT_CHANGED: [Step; 7] = replaced(
    I14_FRESH_SESSION,
    "second-reading",
    step(
        "second-reading-changed",
        i14_replaced_or_late,
        i14_reread_changed,
    ),
);

const I14_RESULT_DROPPED: [Step; 7] = replaced(
    I14_FRESH_SESSION,
    "second-reading",
    step(
        "second-reading-dropped",
        i14_replaced_or_late,
        i14_reread_dropped,
    ),
);

const I14_FRESH_WITNESSES: &[&str] = &[
    "upload prepared",
    "upload DATA supplied",
    I14_FIRST_PUBLISHED,
    I14_OPENED,
    I14_REPLACED,
    I14_STAYED,
];

const I14_ONE_WITNESSES: &[&str] = &[
    "upload prepared",
    "upload DATA supplied",
    I14_FIRST_PUBLISHED,
    I14_KEPT,
    I14_STAYED,
];

const I14: &[Obligation] = &[Obligation::History];

/// I15: a PUT frame that carries a live upload's wire identity and another
/// key does not act on that upload. The oracle's attempt checker holds the
/// rule "the rows of one attempt name two keys"; the owner keeps it for a
/// live upload by answering such a frame `ConflictingRequest`. Both
/// histories upload one object under key 1 with no GET beside it. A link
/// rule holds the first PUT BEGIN toward the owner for
/// [`I15_SLOW_TURNS`] link turns, so a step reads the BEGIN's header from
/// the link, and a later step, once the client holds the upload's fill
/// serial, counts the uploading peer's active requests at the owner.
/// `i15-put-cancel-naming-another-key` then injects an authenticated PUT
/// CANCEL toward the owner that carries the BEGIN's session and request
/// id, the upload's serial, the client's next send sequence and key 2.
/// Once the owner has sent the client a PUT ERROR, fewer active requests
/// of the peer than at the injection fail: the frame that named key 2
/// ended the attempt that began under key 1. The upload then prepares,
/// supplies and must publish. `i15-put-nothing-injected` runs the same
/// steps with nothing injected. A premise that does not form ends the run
/// unsuccessful under its name: the step read a PUT BEGIN of key 1 from
/// the link, the owner held an active request of the peer when the
/// client held the serial, and the owner sent the PUT ERROR within
/// `CANCEL_BOUND_US` of the injection. The injection follows the BEGIN by
/// the link's delay and the owner's AUTHORITY, so that bound ends before
/// the upload's deadline, where the owner sends a PUT ERROR too.
/// `i15-put-cancel-ended-the-upload` is a control: it runs the steps of
/// `i15-put-cancel-naming-another-key` with the injected CANCEL naming
/// key 1, the upload's own key. The owner ends the
/// upload on that frame, which lowers the peer's active requests below
/// their number at the injection and fails the check. An owner that
/// accepted the CANCEL naming key 2 would fail it the same way.
const I15_SLOW_TURNS: u64 = 4;

/// The uploading client's peer at the owner.
const I15_UPLOADER: PeerId = PeerId(0);

const I15_ARMED: &str = "the link held the first BEGIN";
const I15_LEARNED: &str = "the BEGIN's header was read from the link";
const I15_LIVE: &str = "the owner held the upload when the client held its serial";
const I15_INJECTED: &str = "a CANCEL naming another key was injected";
const I15_INJECTED_OWN: &str = "a CANCEL naming the upload's key was injected";
const I15_ANSWERED: &str = "the owner answered the injected CANCEL";
const I15_KEPT: &str = "the owner kept the peer's active requests";

/// The first PUT BEGIN toward the owner waits [`I15_SLOW_TURNS`] turns,
/// 400 us, below the client's first retransmission; every other frame is
/// carried as sent. The chain is tapped after its rule, so the link
/// captures each frame it carries.
fn i15_slow_begin(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let begin = Selector::All(vec![
        Selector::Kind(Kind::PutBegin),
        Selector::Toward(OWNER_SIDE),
    ]);
    set_rules(
        world,
        vec![Rule::new(begin, Effect::Delay(I15_SLOW_TURNS)).window(0, 1)],
    );
    mark(world, I15_ARMED)
}

/// The header of the newest frame in flight toward the owner, when that
/// frame is the upload's PUT BEGIN.
fn i15_begin_in_flight(world: &Mixed<'_, '_, '_>) -> Option<super::super::super::frame::Header> {
    let crc = crate::storage::Crc32c::detect();
    world.scene.nets[0]
        .borrow()
        .peek(OWNER_SIDE)
        .and_then(|bytes| {
            super::super::super::frame::parse(crc, &bytes, false)
                .ok()
                .map(|frame| frame.header())
        })
        .filter(|header| header.kind == Kind::PutBegin && header.key == key(1))
}

fn i15_begin_sent(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.scene.nets[0].borrow().pending(OWNER_SIDE) > 0
}

/// Keeps the BEGIN's header while the link holds the frame.
fn i15_learn(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some(begin) = i15_begin_in_flight(world) else {
        world.first.record(Failure::Unsuccessful(I15_LEARNED));
        return 0;
    };
    world.history.learned = Some(begin);
    mark(world, I15_LEARNED)
}

/// The upload's fill serial, once the client took the owner's AUTHORITY.
fn i15_serial(world: &Mixed<'_, '_, '_>) -> Option<u64> {
    let id = world.history.put?;
    world.scene.clients[0]
        .put_receipt(id)
        .map(|(serial, _, _)| serial)
        .filter(|&serial| serial != 0)
}

fn i15_authorized(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    i15_serial(world).is_some()
}

/// PUT ERRORs the owner has sent the uploading client since the link's
/// rule chain was set.
fn put_errors_sent(world: &Mixed<'_, '_, '_>) -> usize {
    world.scene.nets[0]
        .borrow()
        .rules()
        .captures()
        .iter()
        .filter(|capture| capture.toward == CLIENT && capture.kind == Some(Kind::PutError))
        .count()
}

/// Keeps the uploading peer's active requests at the owner, the PUT
/// ERRORs sent so far and the time the wait for the owner's answer
/// begins. The premise forms when the owner holds an active request of
/// the peer: the upload it authorized.
fn i15_count_live(world: &mut Mixed<'_, '_, '_>, now: u64) -> bool {
    let active = world.scene.owner.peer_census(I15_UPLOADER).active;
    world.history.cancelled = Some((I15_UPLOADER, active));
    world.history.results = put_errors_sent(world);
    world.history.since = now;
    if active == 0 {
        world.first.record(Failure::Unsuccessful(I15_LIVE));
        return false;
    }
    mark(world, I15_LIVE);
    true
}

/// The count alone, with nothing injected.
fn i15_hold(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if !i15_count_live(world, now) {
        return 0;
    }
    world.history.marks.len() as u64
}

/// The injected CANCEL keeps the learned BEGIN's session and request id
/// and uses the live upload's serial for either key. The history and its
/// control inject CANCEL frames that differ only in `key`.
fn i15_inject(
    world: &mut Mixed<'_, '_, '_>,
    named: [u8; 32],
    witness: &'static str,
    now: u64,
) -> u64 {
    if !i15_count_live(world, now) {
        return 0;
    }
    let begin = world.history.learned.expect("the BEGIN's header");
    let serial = i15_serial(world).expect("the guard saw the serial");
    let named = super::super::super::frame::Header {
        sequence: begin.sequence + 1,
        key: named,
        ..begin
    };
    let (cancel, _) = super::super::super::frame_tests::put_frame(Kind::PutCancel, &named);
    let cancel = super::super::super::frame::Header {
        allocation: serial,
        ..cancel
    };
    world.scene.inject(0, &cancel);
    // The owner rejects a second frame at `cancel.sequence` as a
    // duplicate, so the client sends PREPARE at `cancel.sequence + 1`.
    // The owner is peer 0 of the client's sessions.
    world.scene.clients[0]
        .sessions_mut()
        .set_send(PeerId(0), cancel.sequence + 1);
    mark(world, witness)
}

fn i15_inject_other_key(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i15_inject(world, key(2), I15_INJECTED, now)
}

/// In the control, the CANCEL names the upload's own key, so the owner
/// ends the upload.
fn i15_inject_own_key(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i15_inject(world, key(1), I15_INJECTED_OWN, now)
}

/// The owner sent the client a PUT ERROR after the injection, or the
/// wait for one passed [`CANCEL_BOUND_US`].
fn i15_answered(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    put_errors_sent(world) > world.history.results || now > world.history.since + CANCEL_BOUND_US
}

/// Judges the peer's active requests once the owner answered. The premise
/// forms when the owner sent the client a PUT ERROR within
/// [`CANCEL_BOUND_US`] of the injection: its answer to the injected frame,
/// since the upload's own frames since then are none and the PUT ERROR
/// the owner sends at the upload's deadline falls after the bound.
fn i15_answer_kept(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let answered = put_errors_sent(world) > world.history.results
        && now <= world.history.since + CANCEL_BOUND_US;
    if premised(world, answered, I15_ANSWERED) == 0 {
        return 0;
    }
    i15_kept(world, now)
}

/// The uploading peer has as many active requests at the owner as when
/// they were counted. Fewer means the owner ended the attempt on a frame
/// that names another key than its BEGIN.
fn i15_kept(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let (peer, before) = world.history.cancelled.expect("the count");
    if world.scene.owner.peer_census(peer).active < before {
        return fail(
            world,
            Obligation::History,
            rule!("the rows of one attempt name two keys"),
        );
    }
    mark(world, I15_KEPT)
}

const I15_OTHER_KEY: [Step; 9] = [
    step("slow-begin", always, i15_slow_begin),
    step("put-begin", active_put, put_begin),
    step("learn", i15_begin_sent, i15_learn),
    step("inject", i15_authorized, i15_inject_other_key),
    step("answered", i15_answered, i15_answer_kept),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("put-result", put_decided, put_published),
    JUDGE,
];

const I15_NOTHING_INJECTED: [Step; 9] = [
    step("slow-begin", always, i15_slow_begin),
    step("put-begin", active_put, put_begin),
    step("learn", i15_begin_sent, i15_learn),
    step("hold", i15_authorized, i15_hold),
    step("kept", always, i15_kept),
    step("put-prepare", always, put_prepare),
    step("put-supply", always, put_supply),
    step("put-result", put_decided, put_published),
    JUDGE,
];

const I15_OWN_KEY: [Step; 9] = replaced(
    I15_OTHER_KEY,
    "inject",
    step("inject-own-key", i15_authorized, i15_inject_own_key),
);

const I15_OTHER_KEY_WITNESSES: &[&str] = &[
    I15_ARMED,
    I15_LEARNED,
    I15_LIVE,
    I15_INJECTED,
    I15_ANSWERED,
    I15_KEPT,
    "upload DATA supplied",
    "upload published",
];

const I15_OWN_KEY_PREMISE: &[&str] = &[I15_LIVE, I15_INJECTED_OWN];

const I15_NOTHING_WITNESSES: &[&str] = &[
    I15_ARMED,
    I15_LEARNED,
    I15_LIVE,
    I15_KEPT,
    "upload DATA supplied",
    "upload published",
];

const I15: &[Obligation] = &[Obligation::History];

const I16_WRITTEN: &str = "the fill was written";
const I16_REFUSED: &str = "the publication was refused ClockUnavailable";
const I16_PUBLISHED: &str = "the replacement was published";
const I16_ONLY_THE_CLOCK: &str = "the publication met the absent clock sample alone";

/// I16: a publication is acknowledged only with a clock sample. A written
/// fill published while the storage's clock gives no sample is refused
/// `ClockUnavailable` and publishes nothing: a later GET of the key reads
/// the incumbent, the first version, exactly. The rule is the oracle's "a
/// publication acknowledged without a clock sample", which
/// `oracle/candidates.rs` raises for an acknowledged publication whose row
/// carries no clock sample; the publishing step fails `Obligation::History`
/// with the same rule when the publication returns a lease. Any other
/// refusal means the absent sample was not what the publication met, and
/// the run ends unsuccessful under that name.
///
/// The scene publishes the first version under key 1 before the run and
/// leaves it visible. The owner reserves a local fill of the replacement,
/// streams its whole payload and waits until no write of it is outstanding.
/// That the fill was written is the premise of both histories: a
/// publication of an unwritten fill is refused for another reason. In the
/// publishing step the storage's clock is armed with one absent sample,
/// which lasts for that step because the world arms the clock again at
/// every turn. `i16-publish-with-clock-sample` runs the same steps under
/// the turn's clock sample: the publication succeeds, which is its premise,
/// and the later GET reads the replacement exactly.
/// `i16-publish-judged-unsampled` is a control: it runs the steps of
/// `i16-publish-with-clock-sample` and judges its publication with
/// `i16_judge_unsampled`, as `i16-publish-without-clock-sample` does,
/// using the clock sample the turn armed. The control rejects the lease
/// returned by the publishing step.
///
/// `i16_written_fill` takes the fill the history holds and marks
/// [`I16_WRITTEN`]. Every step that calls it waits on `fill_written`, and
/// the turn that runs the step reads that condition with no event between
/// the reading and the step, so the fill has no write outstanding. While a
/// write stays outstanding the step stays unready, and a run that never
/// readies it ends inconclusive at one of the turn loop's limits.
fn i16_written_fill<'s, 'm>(world: &mut Mixed<'_, 's, 'm>) -> WritableFill<'s, 'm, TestPlatform> {
    let fill = world.history.fill.take().expect("a written fill");
    mark(world, I16_WRITTEN);
    fill
}

fn i16_judge_unsampled<'s, 'm>(
    world: &mut Mixed<'_, 's, 'm>,
    fill: WritableFill<'s, 'm, TestPlatform>,
    now: u64,
) -> u64 {
    let published = world.scene.owner.publish_fill(
        fill,
        ticks(now + 60 * super::super::SECOND_US),
        2,
        &mut budget(),
    );
    world.owner_due = now;
    match published {
        Ok(lease) => {
            world.history.lease = Some(lease);
            fail(
                world,
                Obligation::History,
                rule!("a publication acknowledged without a clock sample"),
            )
        }
        Err(FillPublishError::ClockUnavailable) => mark(world, I16_REFUSED),
        Err(_) => {
            world
                .first
                .record(Failure::Unsuccessful(I16_ONLY_THE_CLOCK));
            0
        }
    }
}

/// Publishes the written fill with an expiry a minute ahead while the
/// storage's clock gives no sample.
fn i16_publish_unsampled(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let fill = i16_written_fill(world);
    set_clock(world.storage(), &[None]);
    i16_judge_unsampled(world, fill, now)
}

fn i16_publish_judged_unsampled(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let fill = i16_written_fill(world);
    i16_judge_unsampled(world, fill, now)
}

/// The same publication under the clock sample the turn armed; it is a
/// premise of the later read.
fn i16_publish_sampled(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let fill = i16_written_fill(world);
    let published = world.scene.owner.publish_fill(
        fill,
        ticks(now + 60 * super::super::SECOND_US),
        2,
        &mut budget(),
    );
    world.owner_due = now;
    match published {
        Ok(lease) => {
            world.history.lease = Some(lease);
            mark(world, I16_PUBLISHED)
        }
        Err(_) => {
            world.first.record(Failure::Unsuccessful(I16_PUBLISHED));
            0
        }
    }
}

/// The later GET reads the incumbent, the first version, exactly: the
/// refused publication published nothing.
fn i16_incumbent_exact(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    fresh_exact_of(world, &version_a())
}

const I16_UNSAMPLED: [Step; 6] = [
    step("fill-replacement", always, fill_b),
    step(
        "publish-without-sample",
        fill_written,
        i16_publish_unsampled,
    ),
    step("release-lease", always, release_reads),
    step("later-get", active_put, fresh_get),
    step("later-read", fresh_decided, i16_incumbent_exact),
    JUDGE,
];

const I16_SAMPLED: [Step; 6] = [
    step("fill-replacement", always, fill_b),
    step("publish-with-sample", fill_written, i16_publish_sampled),
    step("release-lease", always, release_reads),
    step("later-get", active_put, fresh_get),
    step("later-read", fresh_decided, fresh_exact_b),
    JUDGE,
];

const I16_JUDGED_UNSAMPLED: [Step; 6] = replaced(
    I16_SAMPLED,
    "publish-with-sample",
    step(
        "publish-judged-unsampled",
        fill_written,
        i16_publish_judged_unsampled,
    ),
);

const I16_UNSAMPLED_WITNESSES: &[&str] = &[I16_WRITTEN, I16_REFUSED, "qualified exact read"];

const I16_SAMPLED_WITNESSES: &[&str] = &[I16_WRITTEN, I16_PUBLISHED, "qualified exact read"];

const I16: &[Obligation] = &[Obligation::History];

const I1_SWEEP_EARLY_END: &str = "a visibility end by expiry before the deadline";

const I1_SWEEP_PUBLISHED: &str = "replacement published with a deadline at a whole second";
const I1_SWEEP_HELD_BELOW: &str =
    "owner clock held one tick below the deadline, world time a second below it";
const I1_SWEEP_SWEPT_BELOW: &str = "the sweep one tick below the deadline ran to its end";
const I1_SWEEP_KEPT_BELOW: &str = "the sweep one tick below the deadline kept the version";
const I1_SWEEP_HELD_AT: &str = "owner clock held at the deadline";
const I1_SWEEP_EARLY: &str = "world time was more than a second below the deadline at the hold";
const I1_SWEEP_REMOVED_AT: &str = "the sweep at the deadline removed the version";

/// Whole seconds between the publication's second and the deadline.
const I1_SWEEP_EXPIRY_S: u64 = 3;
/// The expiry steps one step of a history makes at most.
const I1_SWEEPS: usize = 64;

/// Publishes the written fill with a deadline at a whole second, `ahead_s`
/// whole seconds past the second of world time, and drops the publication's
/// lease, so nothing but the deadline keeps the sweep from the version.
/// Returns whether it was published with that deadline ahead of world time.
fn i1_sweep_published(world: &mut Mixed<'_, '_, '_>, now: u64, ahead_s: u64) -> bool {
    let fill = world.history.fill.take().expect("a written fill");
    let deadline = (ticks(now) / NANOS + ahead_s) * NANOS;
    world.history.deadline = deadline;
    let published = world
        .scene
        .owner
        .publish_fill(fill, deadline, 2, &mut budget())
        .is_ok();
    world.owner_due = now;
    published && deadline.is_multiple_of(NANOS) && ticks(now) < deadline
}

/// Publishes the written fill with a deadline at a whole second, more than
/// two seconds ahead.
fn i1_sweep_publish(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let formed = i1_sweep_published(world, now, I1_SWEEP_EXPIRY_S);
    premised(world, formed, I1_SWEEP_PUBLISHED)
}

/// Whether world time is more than a second below the deadline, so that no
/// turn so far sampled the deadline's last second.
fn i1_sweep_early(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    ticks(now) + NANOS < world.history.deadline
}

/// Holds the clock at the deadline while world time is more than a second
/// below it.
fn i1_sweep_hold_early(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let formed = i1_sweep_early(world, now) && i1_sweep_bound(world);
    if premised(world, formed, I1_SWEEP_EARLY) == 0 {
        return 0;
    }
    hold_clock_deadline(world, now)
}

/// What the expiry sweep did under the sample its step set.
#[derive(PartialEq, Eq)]
enum I1Swept {
    /// A call removed a resident.
    Removed,
    /// A call found nothing to visit: no resident's deadline second is at
    /// or below the sample's.
    Passed,
    /// A call was refused, found no clock, or `I1_SWEEPS` calls each
    /// visited slots and removed none.
    Unsettled,
}

/// Runs the owner's expiry step until a call reports a removal or finds
/// nothing to visit.
fn i1_sweep(world: &Mixed<'_, '_, '_>) -> I1Swept {
    for _ in 0..I1_SWEEPS {
        let Some((gone, no_clock, visited)) = world.expire_once() else {
            return I1Swept::Unsettled;
        };
        if gone {
            return I1Swept::Removed;
        }
        if no_clock {
            return I1Swept::Unsettled;
        }
        if visited == 0 {
            return I1Swept::Passed;
        }
    }
    I1Swept::Unsettled
}

fn i1_sweep_bound(world: &Mixed<'_, '_, '_>) -> bool {
    crate::net::adapters::bound(&world.scene, 1)
}

/// Holds the clock one tick below the deadline for every later owner-side
/// turn, sets the storage's sample to that tick for this step, and checks
/// the sweep under it: no call removes a resident and key 1 stays bound.
/// A control passes `planted`, what its judgment reads the sweep as having
/// done; the sweep and the premises are the storage's own.
fn i1_sweep_judge_below(world: &mut Mixed<'_, '_, '_>, now: u64, planted: Option<I1Swept>) -> u64 {
    let held = world.history.deadline - 1;
    let formed = i1_sweep_early(world, now) && i1_sweep_bound(world);
    if premised(world, formed, I1_SWEEP_HELD_BELOW) == 0 {
        return 0;
    }
    world.history.clock = Some(held);
    crate::storage::owner_fixture::set_clock(world.storage(), &[Some(held)]);
    let swept = i1_sweep(world);
    let swept = planted.unwrap_or(swept);
    if swept == I1Swept::Removed || !i1_sweep_bound(world) {
        return fail(world, Obligation::History, rule!(I1_SWEEP_EARLY_END));
    }
    if premised(world, swept == I1Swept::Passed, I1_SWEEP_SWEPT_BELOW) == 0 {
        return 0;
    }
    mark(world, I1_SWEEP_KEPT_BELOW)
}

fn i1_sweep_kept_below(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i1_sweep_judge_below(world, now, None)
}

/// A control: the sweep one tick below the deadline is read as having
/// removed a resident, as a sweep that expires a version a tick early
/// would report.
fn i1_sweep_removed_below(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i1_sweep_judge_below(world, now, Some(I1Swept::Removed))
}

/// Under the clock held at the deadline the version goes, by this step's
/// sweep or by the owner's own maintenance before it. The step stays until
/// then.
fn i1_sweep_removed_at(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if world.history.clock != Some(world.history.deadline) {
        world.first.record(Failure::Unsuccessful(I1_SWEEP_HELD_AT));
        return 0;
    }
    if i1_sweep(world) == I1Swept::Removed || !i1_sweep_bound(world) {
        return mark(world, I1_SWEEP_REMOVED_AT);
    }
    STAY
}

/// I1 for the expiry sweep: the sweep ends no version's visibility at a
/// clock sample below the version's deadline second. No world records a
/// visibility end row, so the history checks `Storage::expire_step` itself
/// and fails through the oracle's rule for an end by expiry before the
/// deadline. The replacement is published through a local fill with a
/// deadline at a whole second, more than two seconds ahead of world time.
/// While world time is still more than a second below the deadline, one
/// step holds the clock one tick below the deadline, sets the storage's
/// sample to that tick itself and sweeps until a call reports a removal or
/// finds nothing to visit. No other turn runs between the hold and the
/// sweep, so this sweep is the first that samples the deadline's last
/// second. The step fails when a call removed a resident or key 1 is no
/// longer bound. A GET under the held clock then reads the version exactly,
/// and under the clock held at the deadline the sweep removes it.
const I1_SWEEP_BELOW: [Step; 8] = [
    step("fill-replacement", always, fill_b),
    step("publish-expiring", fill_written, i1_sweep_publish),
    step("sweep-below-deadline", always, i1_sweep_kept_below),
    step("held-get", active_put, fresh_get),
    step("held-read", fresh_decided, fresh_exact_b),
    step("hold-at-deadline", always, hold_clock_deadline),
    step("sweep-at-deadline", always, i1_sweep_removed_at),
    JUDGE,
];

/// The control of the sweep below the deadline: the steps of
/// `i1-sweep-below-deadline`, with the sweep judged as a removal.
const I1_SWEEP_BELOW_REMOVED: [Step; 8] = replaced(
    I1_SWEEP_BELOW,
    "sweep-below-deadline",
    step("sweep-below-judged-removed", always, i1_sweep_removed_below),
);

/// The marks the sweep's step holds before it judges the sweep.
const I1_SWEEP_BELOW_PREMISE: &[&str] = &[I1_SWEEP_PUBLISHED, I1_SWEEP_HELD_BELOW];

/// The same publication with no sample in the deadline's last second: the
/// clock goes from world time straight to the deadline, the sweep removes
/// the version there, and a GET then misses.
const I1_SWEEP_AT: [Step; 7] = [
    step("fill-replacement", always, fill_b),
    step("publish-expiring", fill_written, i1_sweep_publish),
    step("hold-at-deadline", always, i1_sweep_hold_early),
    step("sweep-at-deadline", always, i1_sweep_removed_at),
    step("deadline-get", active_put, fresh_get),
    step("deadline-read", fresh_decided, fresh_missed),
    JUDGE,
];

/// "qualified exact read" is a check of `Obligation::History`.
const I1_SWEEP_BELOW_WITNESSES: &[&str] = &[
    I1_SWEEP_PUBLISHED,
    I1_SWEEP_HELD_BELOW,
    I1_SWEEP_SWEPT_BELOW,
    I1_SWEEP_KEPT_BELOW,
    "qualified exact read",
    I1_SWEEP_HELD_AT,
    I1_SWEEP_REMOVED_AT,
];

/// "fresh GET missed" is a check of `Obligation::History`.
const I1_SWEEP_AT_WITNESSES: &[&str] = &[
    I1_SWEEP_PUBLISHED,
    I1_SWEEP_EARLY,
    I1_SWEEP_HELD_AT,
    I1_SWEEP_REMOVED_AT,
    "fresh GET missed",
];

const I1_SWEEP: &[Obligation] = &[Obligation::History];

/// Whole seconds from the publication's second to the deadline of the
/// sweep held two whole seconds below it, so that the held tick is still
/// ahead of the publication.
const SWEPT_EXPIRY_S: u64 = 4;

const SWEPT_BELOW: &str = "the sweep ran under the sample held below the deadline";
const KEPT_BELOW: &str = "a sweep below the deadline kept the version";
const SWEPT_AT: &str = "the sweep ran under the sample held at the deadline";
const HELD_SECONDS_BELOW: &str = "owner clock held two seconds below the deadline";
const HELD_TICK_BELOW: &str = "owner clock held one tick below the deadline";

/// A binding's slot and incarnation as one word, for the history's state.
fn packed((slot, incarnation): (u32, u32)) -> u64 {
    u64::from(slot) << 32 | u64::from(incarnation)
}

/// Whether key 1 is bound to the version [`publish_swept`] recorded.
fn still_bound(world: &mut Mixed<'_, '_, '_>) -> bool {
    world.binding(1).map(packed) == Some(world.history.kept)
}

/// Publishes as [`i1_sweep_publish`] does, [`SWEPT_EXPIRY_S`] seconds
/// ahead, and records the binding the publication made.
fn publish_swept(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let published = i1_sweep_published(world, now, SWEPT_EXPIRY_S);
    let binding = world.binding(1);
    world.history.kept = binding.map_or(0, packed);
    premised(
        world,
        published && binding.is_some(),
        "replacement published with a finite expiry",
    )
}

/// Holds the owner's clock at `held` when that tick is below the deadline in
/// whole seconds and not behind world time.
fn hold_below(world: &mut Mixed<'_, '_, '_>, now: u64, held: u64, witness: &'static str) -> u64 {
    let formed = ticks(now) <= held && held / NANOS < world.history.deadline / NANOS;
    if formed {
        world.history.clock = Some(held);
    }
    premised(world, formed, witness)
}

/// Every later owner turn samples a tick two whole seconds below the
/// deadline.
fn hold_seconds_below(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let held = world.history.deadline - 2 * NANOS;
    hold_below(world, now, held, HELD_SECONDS_BELOW)
}

/// Every later owner turn samples the last tick below the deadline, the last
/// sample at which the version is live.
fn hold_tick_below(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let held = world.history.deadline - 1;
    hold_below(world, now, held, HELD_TICK_BELOW)
}

/// One sweep of the owner's storage by [`i1_sweep`], in a turn the world
/// armed with the held sample: whether it removed a resident. `None` when
/// the sweep did not settle or the storage's last sample is not the held
/// tick.
fn sweep(world: &Mixed<'_, '_, '_>) -> Option<bool> {
    let held = world.history.clock?;
    let swept = match i1_sweep(world) {
        I1Swept::Removed => Some(true),
        I1Swept::Passed => Some(false),
        I1Swept::Unsettled => None,
    };
    swept.filter(|_| crate::storage::owner_fixture::last_sample(world.storage()) == Some(held))
}

/// Judges a sweep under the sample held below the deadline, where `swept`
/// is what [`sweep`] returned: it removed nothing, and key 1 stays bound to
/// the published version.
fn kept_below(world: &mut Mixed<'_, '_, '_>, swept: Option<bool>) -> u64 {
    let below = world
        .history
        .clock
        .is_some_and(|held| held / NANOS < world.history.deadline / NANOS);
    if premised(world, below && swept.is_some(), SWEPT_BELOW) == 0 {
        return 0;
    }
    if swept == Some(true) || !still_bound(world) {
        return fail(
            world,
            Obligation::History,
            rule!("expiry removed a label before its deadline"),
        );
    }
    mark(world, KEPT_BELOW)
}

fn sweep_below(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let swept = sweep(world);
    kept_below(world, swept)
}

/// A control: the judged step reads the sweep that ran below the deadline
/// as one that removed a resident.
fn sweep_below_removed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let swept = sweep(world).map(|_| true);
    kept_below(world, swept)
}

/// A control: the judged step compares key 1's binding with a word other
/// than the one the publication recorded, as it would read a key the sweep
/// left unbound or bound to another version.
fn sweep_below_unbound(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let swept = sweep(world);
    world.history.kept = !world.history.kept;
    kept_below(world, swept)
}

/// The witness that the sample alone kept the version: with the clock held
/// at the deadline, a sweep leaves key 1 no longer bound to it.
fn sweep_at_deadline(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let at = world.history.clock == Some(world.history.deadline);
    let swept = sweep(world);
    if premised(world, at && swept.is_some(), SWEPT_AT) == 0 {
        return 0;
    }
    let gone = !still_bound(world);
    premised(world, gone, "the version was removed at the deadline")
}

/// I1 for the expiry sweep, two whole seconds below the deadline: the sweep
/// removes no version while the owner's clock sample is below the second
/// the version's deadline rounds down to. It stands beside
/// `I1_SWEEP_BELOW`, whose sweep is one tick below the deadline, and shares
/// its publication and its sweep loop. It differs in three ways. Its rule
/// is the oracle's "expiry removed a label before its deadline"
/// (`narrate/rules.rs`), which `oracle/key_model.rs` raises for an expiry
/// whose clock has not reached the label's deadline. The hold and the sweep
/// are two steps, so the sweep runs in a later turn that the world arms
/// with the held sample, and that sample must be the storage's last. And
/// key 1 is compared with the slot and incarnation the publication bound,
/// so a key left bound to another version fails as an unbound one does.
///
/// The owner publishes the replacement of key 1 through a local fill with a
/// deadline at a whole second. A step holds the owner's clock two whole
/// seconds below the deadline, and the next step runs the storage's expiry
/// step until a call removes a resident or finds nothing to visit: nothing
/// may be removed and key 1 must stay bound to the published version. The
/// last pair of steps holds the clock at the deadline and sweeps again, and
/// requires that key 1 is no longer bound to the version, so the sample
/// alone kept it.
///
/// The publication and its binding, a held sample not behind world time,
/// and a sweep that settled with the held tick as the storage's last sample
/// are premises: a run in which one does not form ends unsuccessful under
/// its name.
const I1_HELD_SWEEP_SECONDS: [Step; 7] = [
    step("fill-replacement", always, fill_b),
    step("publish-expiring", fill_written, publish_swept),
    step("hold-below-deadline", always, hold_seconds_below),
    step("sweep-below-deadline", always, sweep_below),
    step("hold-at-deadline", always, hold_clock_deadline),
    step("sweep-at-deadline", always, sweep_at_deadline),
    JUDGE,
];

/// The sibling one tick below the deadline: the same steps with the clock
/// held at the last tick of the deadline's last second. `I1_SWEEP_BELOW`
/// sweeps at that tick in the step that sets the sample; here the sweep
/// runs in a later turn, so the sample the world arms for that turn is the
/// one compared with the deadline.
const I1_HELD_SWEEP_TICK: [Step; 7] = replaced(
    I1_HELD_SWEEP_SECONDS,
    "hold-below-deadline",
    step("hold-below-deadline", always, hold_tick_below),
);

const I1_HELD_SWEEP_REMOVED: [Step; 7] = replaced(
    I1_HELD_SWEEP_SECONDS,
    "sweep-below-deadline",
    step("sweep-below-deadline", always, sweep_below_removed),
);

const I1_HELD_SWEEP_UNBOUND: [Step; 7] = replaced(
    I1_HELD_SWEEP_SECONDS,
    "sweep-below-deadline",
    step("sweep-below-deadline", always, sweep_below_unbound),
);

const I1_HELD_SWEEP_SECONDS_WITNESSES: &[&str] = &[
    "replacement published with a finite expiry",
    HELD_SECONDS_BELOW,
    SWEPT_BELOW,
    KEPT_BELOW,
    "owner clock held at the deadline",
    SWEPT_AT,
    "the version was removed at the deadline",
];

const I1_HELD_SWEEP_TICK_WITNESSES: &[&str] = &[
    "replacement published with a finite expiry",
    HELD_TICK_BELOW,
    SWEPT_BELOW,
    KEPT_BELOW,
    "owner clock held at the deadline",
    SWEPT_AT,
    "the version was removed at the deadline",
];

/// The marks the sweep's step holds before it judges the sweep.
const I1_HELD_SWEEP_PREMISE: &[&str] = &[HELD_SECONDS_BELOW, SWEPT_BELOW];

const I17_DELAY_ARMED: &str = "a DATA delay armed";
const I17_TAP_ARMED: &str = "the link records its frames";
const I17_SUPPLIED: &str = "two of three fragments supplied";
const I17_DELAYED_TAKEN: &str = "the link delayed a DATA frame of each supplied fragment";
const I17_PROMPT_TAKEN: &str =
    "the link carried a DATA frame of each supplied fragment without delay";
const I17_CANCELLED: &str = "the upload was cancelled while undecided";
const I17_RESULT_KNOWN: &str = "the client's result became known";
const I17_NONE_BEFORE: &str = "the owner validated no fragment before the known result";
const I17_QUIET: &str = "the owner validated no fragment after the known result";
const I17_RETIRED: &str = "the cancelled upload retired";
const I17_NOTED_LIVE: &str = "the count was noted with the upload live";

/// Link turns I17's link holds each PUT DATA frame: longer than a cancel and
/// its answer take, and a fraction of the request's wait.
const I17_DELAY_TURNS: u64 = 300;

/// Link turns I17 waits past the delay before it reads the owner's
/// validations again.
const I17_SLACK_TURNS: u64 = 100;

/// Fragments I17's client supplies; the long object has one more.
const I17_SUPPLIED_FRAGMENTS: u32 = 2;

/// The link holds every PUT DATA frame toward the owner for
/// `I17_DELAY_TURNS` link turns, and the owner records the fragments it
/// validates.
fn i17_delay_data(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.scene.owner.track_put_validation();
    let data = Selector::All(vec![
        Selector::Kind(Kind::PutData),
        Selector::Toward(OWNER_SIDE),
    ]);
    set_rules(world, vec![Rule::new(data, Effect::Delay(I17_DELAY_TURNS))]);
    mark(world, I17_DELAY_ARMED)
}

/// The link changes no frame and records each one it carries.
fn i17_tap_only(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.scene.owner.track_put_validation();
    set_rules(world, Vec::new());
    mark(world, I17_TAP_ARMED)
}

/// Begins the upload of the long object and admits the predecessor alone to
/// a read: the history never supplies the last fragment, so the owner
/// cannot publish the object. The retirement replaces the set for an upload
/// that retires `Published`. The history's deadline is the instant the
/// owner's retention of the request ends.
fn i17_begin(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let begun = long_begin(world, now);
    world.history.allowed = vec![version_a()];
    begun
}

/// Supplies the first two fragments and keeps the last back, so the owner
/// can never publish the object.
fn i17_supply(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let object = long_b();
    while world.history.fragment < I17_SUPPLIED_FRAGMENTS {
        let at = (world.history.fragment * FRAGMENT_LEN) as usize;
        let end = at + FRAGMENT_LEN as usize;
        if world.scene.clients[0]
            .supply(id, world.history.fragment, &object[at..end])
            .is_err()
        {
            return STAY;
        }
        world.history.fragment += 1;
    }
    let short = object.len().div_ceil(FRAGMENT_LEN as usize) as u32 == I17_SUPPLIED_FRAGMENTS + 1;
    premised(world, short, I17_SUPPLIED)
}

/// Whether the link took a PUT DATA frame toward the owner of each supplied
/// fragment, and whether it delayed every one of those frames, or none of
/// them.
fn i17_data_taken(world: &Mixed<'_, '_, '_>) -> (bool, bool, bool) {
    let net = world.scene.nets[0].borrow();
    let taken: Vec<_> = net
        .rules()
        .captures()
        .iter()
        .filter(|capture| capture.kind == Some(Kind::PutData) && capture.toward == OWNER_SIDE)
        .map(|capture| (capture.index, capture.decision.delay.is_some()))
        .collect();
    let each =
        (0..I17_SUPPLIED_FRAGMENTS).all(|index| taken.iter().any(|(at, _)| *at == Some(index)));
    let all_delayed = taken.iter().all(|(_, delayed)| *delayed);
    let none_delayed = taken.iter().all(|(_, delayed)| !*delayed);
    (each, all_delayed, none_delayed)
}

fn i17_both_taken(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    i17_data_taken(world).0 || now > world.history.deadline
}

/// Cancels the upload once the link took both fragments; `delayed` says
/// whether the link holds them. The cancel's premise is an upload whose
/// outcome is undecided.
fn i17_cancel(world: &mut Mixed<'_, '_, '_>, delayed: bool) -> u64 {
    let id = world.history.put.expect("a PUT");
    let (each, all_delayed, none_delayed) = i17_data_taken(world);
    let (formed, witness) = if delayed {
        (each && all_delayed, I17_DELAYED_TAKEN)
    } else {
        (each && none_delayed, I17_PROMPT_TAKEN)
    };
    if !formed {
        return premised(world, false, witness);
    }
    mark(world, witness);
    let undecided = world.scene.clients[0].put_outcome(id).is_none();
    world.scene.clients[0].cancel(id);
    premised(world, undecided, I17_CANCELLED)
}

fn i17_cancel_delayed(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i17_cancel(world, true)
}

fn i17_cancel_prompt(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    i17_cancel(world, false)
}

/// Whether the client's outcome is a known result: `Failed` or `Published`.
fn i17_known(outcome: Option<UploadOutcome>) -> bool {
    matches!(
        outcome,
        Some(UploadOutcome::Failed(_) | UploadOutcome::Published)
    )
}

fn i17_result_known_or_late(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    let outcome = world
        .history
        .put
        .and_then(|id| world.scene.clients[0].put_outcome(id));
    i17_known(outcome) || now > world.history.deadline
}

/// Fragments of the key's fills the owner has validated, or `None` when its
/// record missed one.
fn i17_validated(world: &Mixed<'_, '_, '_>) -> Option<u64> {
    let (validations, overflow) = world.scene.owner.put_validated();
    let ours = validations.iter().filter(|v| v.key == key(1)).count();
    (!overflow).then_some(ours as u64)
}

/// Collects the client's outcome, if it has one, and judges it as the
/// upload's result.
fn i17_note_result(world: &mut Mixed<'_, '_, '_>, now: u64, delayed: bool) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.collect_put(id);
    i17_judge_result(world, outcome, now, delayed)
}

/// Notes `outcome` as the upload's known result, with the owner's
/// validation count at this moment, and sets the wait for the delayed DATA:
/// every frame the link took before now has arrived once the delay and the
/// slack have passed. An outcome of `Unknown` is no known result and leaves
/// the premise unformed. With `delayed`, the noted count must be zero: the
/// link still holds every DATA frame, so each reaches the owner after the
/// result.
fn i17_judge_result(
    world: &mut Mixed<'_, '_, '_>,
    outcome: Option<UploadOutcome>,
    now: u64,
    delayed: bool,
) -> u64 {
    let Some(count) = i17_validated(world).filter(|_| i17_known(outcome)) else {
        return premised(world, false, I17_RESULT_KNOWN);
    };
    if delayed && premised(world, count == 0, I17_NONE_BEFORE) == 0 {
        return 0;
    }
    world.history.noted = outcome;
    i17_await_data(world, count, now);
    mark(world, I17_RESULT_KNOWN)
}

fn i17_note_delayed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i17_note_result(world, now, true)
}

fn i17_note_prompt(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    i17_note_result(world, now, false)
}

/// Keeps `count` as the validations the judgment compares with and sets the
/// wait for the DATA the link holds at `now`: the delay and the slack.
fn i17_await_data(world: &mut Mixed<'_, '_, '_>, count: u64, now: u64) {
    world.history.kept = count;
    world.history.arrival = now + (I17_DELAY_TURNS + I17_SLACK_TURNS) * super::super::LINK_TURN_US;
    world.history.wake = Some(world.history.arrival + 1);
}

/// Notes the owner's validation count while the upload is undecided and the
/// link holds a delayed DATA frame of each supplied fragment, and sets the
/// wait `i17_judge_result` sets.
fn i17_note_live(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let (each, all_delayed, _) = i17_data_taken(world);
    if premised(world, each && all_delayed, I17_DELAYED_TAKEN) == 0 {
        return 0;
    }
    let undecided = world.scene.clients[0].put_outcome(id).is_none();
    let Some(count) = i17_validated(world).filter(|_| undecided) else {
        return premised(world, false, I17_NOTED_LIVE);
    };
    i17_await_data(world, count, now);
    mark(world, I17_NOTED_LIVE)
}

fn i17_data_arrived(world: &Mixed<'_, '_, '_>, now: u64) -> bool {
    now > world.history.arrival
}

/// With the delayed DATA arrived, the owner has validated no fragment of
/// the fill beyond those it had validated when the client's result became
/// known.
fn i17_judge_activity(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some(count) = i17_validated(world) else {
        return premised(world, false, I17_QUIET);
    };
    if count > world.history.kept {
        return fail(
            world,
            Obligation::History,
            rule!("attempt activity after a known result"),
        );
    }
    mark(world, I17_QUIET)
}

/// Retires the request and judges the outcome it held.
fn i17_retire(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let id = world.history.put.expect("a PUT");
    let outcome = world.scene.clients[0].put_outcome(id);
    let retired = world.scene.clients[0].retire(id);
    i17_judge_retired(world, outcome, retired)
}

/// Judges `outcome`, the upload's outcome at its retirement. It is still
/// the known result the history noted: any other outcome, or none, fails
/// History. The result step notes only a known result, so an outcome that
/// is no longer known differs from it. An upload that retires `Published`
/// admits the uploaded object alone to the read that follows. The unrelated
/// GET's read comes before the retirement in each I17 script, so it is
/// judged against the predecessor. A request that stays live, since the
/// device still holds a slot of it, leaves the retirement's premise
/// unformed.
fn i17_judge_retired(
    world: &mut Mixed<'_, '_, '_>,
    outcome: Option<UploadOutcome>,
    retired: bool,
) -> u64 {
    if outcome != world.history.noted {
        return fail(
            world,
            Obligation::History,
            rule!("a known upload outcome regressed"),
        );
    }
    if outcome == Some(UploadOutcome::Published) {
        world.history.allowed = vec![long_b()];
    }
    premised(world, retired, I17_RETIRED)
}

/// I17: a cancelled upload's `Failed` is the owner's answer to PUT CANCEL,
/// so once the client knows it the owner has ended the attempt and
/// validates no further fragment of it. The client uploads the
/// three-fragment object, supplies its first two fragments and keeps the
/// last back. Once the link took a PUT DATA frame of each supplied fragment
/// toward the owner, the client cancels the upload. When the client's
/// outcome becomes `Failed` or `Published`, the history notes that outcome
/// and how many fragments of the key's fills the owner had validated, waits
/// longer than the link's delay, and reads the count again: a count that
/// rose fails History with the oracle's rule for attempt activity after a
/// known result. The history then retires the request, whose outcome must
/// still be the noted one, and reads the key back: the predecessor after a
/// noted `Failed`, the uploaded object after a noted `Published`.
///
/// `i17-put-cancelled-data-late` delays every PUT DATA frame toward the
/// owner, so both fragments are still in the link when the client cancels
/// and reach the owner after the client's result is known: its premise is
/// an owner that had validated no fragment when the result became known.
/// `i17-put-cancelled-data-prompt` runs the same steps with no delay; the
/// link only records the frames it carries.
///
/// `i17-put-judged-live` is a control: under the same delay it supplies the
/// same fragments and never cancels. It notes the owner's count while the
/// upload is undecided and both fragments are in the link, waits the same
/// delay and slack and runs the same judgment, which the two fragments the
/// owner validated meanwhile fail through the rule.
const I17_PUT_DELAYED: [Step; 13] = [
    step("arm", always, i17_delay_data),
    step("put-begin", active_put, i17_begin),
    step("put-prepare", always, long_prepare),
    step("put-supply", always, i17_supply),
    step("cancel", i17_both_taken, i17_cancel_delayed),
    step("unrelated-get", active_get, unrelated_get),
    step("result", i17_result_known_or_late, i17_note_delayed),
    step("unrelated-read", old_decided, unrelated_read),
    step("arrived", i17_data_arrived, i17_judge_activity),
    step("retire", always, i17_retire),
    step("qualified-get", uploader_idle, fresh_get),
    step("qualified-read", fresh_decided, actual_exact),
    JUDGE,
];

const I17_PUT_PROMPT: [Step; 13] = replaced(
    replaced(
        replaced(I17_PUT_DELAYED, "arm", step("arm", always, i17_tap_only)),
        "cancel",
        step("cancel", i17_both_taken, i17_cancel_prompt),
    ),
    "result",
    step("result", i17_result_known_or_late, i17_note_prompt),
);

const I17_JUDGED_LIVE: [Step; 7] = [
    step("arm", always, i17_delay_data),
    step("put-begin", active_put, i17_begin),
    step("put-prepare", always, long_prepare),
    step("put-supply", always, i17_supply),
    step("note", i17_both_taken, i17_note_live),
    step("arrived", i17_data_arrived, i17_judge_activity),
    JUDGE,
];

const I17_LIVE_WITNESSES: &[&str] = &[
    I17_DELAY_ARMED,
    I17_SUPPLIED,
    I17_DELAYED_TAKEN,
    I17_NOTED_LIVE,
];

const I17_LIVE_PREMISE: &[&str] = &[I17_DELAYED_TAKEN, I17_NOTED_LIVE];

const I17_DELAYED_WITNESSES: &[&str] = &[
    I17_DELAY_ARMED,
    I17_SUPPLIED,
    I17_DELAYED_TAKEN,
    I17_CANCELLED,
    I17_NONE_BEFORE,
    I17_RESULT_KNOWN,
    I17_QUIET,
    I17_RETIRED,
    "unrelated work progressed",
    "the GET agreed with the upload's outcome",
];

const I17_PROMPT_WITNESSES: &[&str] = &[
    I17_TAP_ARMED,
    I17_SUPPLIED,
    I17_PROMPT_TAKEN,
    I17_CANCELLED,
    I17_RESULT_KNOWN,
    I17_QUIET,
    I17_RETIRED,
    "unrelated work progressed",
    "the GET agreed with the upload's outcome",
];

/// The incident histories and their controls. The receipt script reads
/// each history's name from a `const NAME: [History; N]` declaration, so the
/// array stays a `const` past the size at which clippy asks for a `static`.
#[expect(
    clippy::large_const_arrays,
    reason = "the receipt script resolves history names from a const array's declaration"
)]
pub(crate) const INCIDENTS: [History; 117] = [
    history("i1-get", &I1_GET, I1_WITNESSES, BYTES_HISTORY, Expect::Pass),
    control(
        history(
            "i1-get-equality",
            &I1_GET_EQUALITY,
            I1_WITNESSES,
            BYTES_HISTORY,
            Expect::Violation(
                Obligation::History,
                "a GET at its expiry sample served the version",
            ),
        ),
        &[
            "a held sample served before its expiry",
            "owner clock held one tick below the deadline",
        ],
    ),
    uploading(
        history("i1-put", &I1_PUT, I1_PUT_WITNESSES, I1, Expect::Pass),
        1,
    ),
    control(
        uploading(
            history(
                "i1-put-recycled",
                &I1_PUT_RECYCLED,
                I1_PUT_WITNESSES,
                I1,
                Expect::Violation(
                    Obligation::Custody,
                    "a deadline recycled sources the device still held",
                ),
            ),
            1,
        ),
        I1_PUT_PREMISE,
    ),
    control(
        uploading(
            history(
                "i1-put-no-effect",
                &I1_PUT_NO_EFFECT,
                I1_PUT_WITNESSES,
                I1,
                Expect::Violation(
                    Obligation::History,
                    "a timed-out upload claimed no effect after its DATA reached the owner",
                ),
            ),
            1,
        ),
        I1_PUT_PREMISE,
    ),
    control(
        uploading(
            history(
                "i1-put-published",
                &I1_PUT_PUBLISHED,
                I1_PUT_WITNESSES,
                I1,
                Expect::Violation(
                    Obligation::History,
                    "a timed-out upload claimed publication before its RESULT",
                ),
            ),
            1,
        ),
        I1_PUT_PREMISE,
    ),
    history(
        "i3-get-data",
        &I3_GET_DATA,
        I3_DATA_WITNESSES,
        I3_GET,
        Expect::Pass,
    ),
    history(
        "i3-get-complete",
        &I3_GET_COMPLETE,
        I3_COMPLETE_WITNESSES,
        I3_GET,
        Expect::Pass,
    ),
    control(
        history(
            "i3-get-data-never-resent",
            &I3_GET_DATA_NEVER_RESENT,
            I3_DATA_WITNESSES,
            I3_GET,
            Expect::Violation(
                Obligation::Bytes,
                "a GET after a lost final frame ended without the object",
            ),
        ),
        &["the final DATA drop armed"],
    ),
    // `lost-held` credits the custody witness from a turn that sees the lost
    // fragment's source held, and the pass declared here is the ending of a
    // run with such a turn. Under a root that gives the step its first turn
    // after the receipt covered the fragment and the client freed the
    // source, as 193, 274, 344 and 464 do, the run ends unsuccessful under
    // the premise `LOST_SOURCE_SEEN`, which `lost-seen` records behind the
    // history's other judgments.
    uploading(
        history(
            "i3-put-hole",
            &I3_PUT_HOLE,
            I3_HOLE_WITNESSES,
            I3_HOLE,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "i3-put-duplicate",
            &I3_PUT_DUPLICATE,
            I3_DUPLICATE_WITNESSES,
            I3_DUPLICATE,
            Expect::Pass,
        ),
        1,
    ),
    control(
        uploading(
            history(
                "i3-put-duplicate-credit",
                &I3_PUT_DUPLICATE_CREDIT,
                I3_DUPLICATE_WITNESSES,
                I3_DUPLICATE,
                Expect::Violation(Obligation::Resources, "a duplicate fragment created credit"),
            ),
            1,
        ),
        &["every fragment duplicated", "upload receipt acknowledged"],
    ),
    uploading(
        history(
            "i3-put-retry",
            &I3_PUT_RETRY,
            I3_RETRY_WITNESSES,
            I3_RESULT,
            Expect::Pass,
        ),
        1,
    ),
    control(
        uploading(
            history(
                "i3-put-retry-early",
                &I3_PUT_RETRY_EARLY,
                I3_RETRY_WITNESSES,
                I3_RESULT,
                Expect::Violation(
                    Obligation::History,
                    "an upload claimed publication without a delivered RESULT",
                ),
            ),
            1,
        ),
        &["a RESULT drop armed"],
    ),
    control(
        uploading(
            history(
                "i3-put-lost-as-failure",
                &I3_PUT_RETRY_FAILED,
                I3_RETRY_WITNESSES,
                I3_RESULT,
                Expect::Violation(
                    Obligation::History,
                    "a lost RESULT ended the upload as a failure",
                ),
            ),
            1,
        ),
        &["a RESULT drop armed", "upload receipt acknowledged"],
    ),
    uploading(
        history(
            "i3-put-beyond",
            &I3_PUT_BEYOND,
            I3_BEYOND_WITNESSES,
            I3_RESULT,
            Expect::Pass,
        ),
        1,
    ),
    control(
        uploading(
            history(
                "i3-put-receipt-as-success",
                &I3_PUT_RECEIPT,
                I3_BEYOND_WITNESSES,
                I3_RESULT,
                Expect::Violation(
                    Obligation::History,
                    "an upload claimed publication without a delivered RESULT",
                ),
            ),
            1,
        ),
        &["a RESULT drop armed", "upload receipt acknowledged"],
    ),
    history("i2-get", &I2_GET, I2_WITNESSES, I2, Expect::Pass),
    control(
        history(
            "i2-get-accept-old",
            &I2_GET_ACCEPTED,
            I2_WITNESSES,
            I2,
            Expect::Violation(
                Obligation::Contain,
                "the owner accepted the displaced session's frames",
            ),
        ),
        &[
            "old read held",
            "a replacement boot displaced the old session",
        ],
    ),
    control(
        history(
            "i2-get-freed",
            &I2_GET_FREED,
            I2_WITNESSES,
            I2,
            Expect::Violation(
                Obligation::Custody,
                "a displaced session freed its draining slot while its read was held",
            ),
        ),
        &[
            "old read held",
            "a replacement boot displaced the old session",
        ],
    ),
    control(
        history(
            "i2-get-same-identity",
            &I2_GET_SAME,
            I2_WITNESSES,
            I2,
            Expect::Violation(
                Obligation::Contain,
                "a retry reused its identity across the replacement",
            ),
        ),
        &[
            "old read held",
            "a replacement boot displaced the old session",
            "old work drained",
        ],
    ),
    history(
        "i2-get-settled",
        &I2_GET_SETTLED,
        I2_SETTLED_WITNESSES,
        CUSTODY,
        Expect::Pass,
    ),
    history(
        "i2-get-drained-first",
        &I2_GET_DRAINED_FIRST,
        I2_DRAINED_FIRST_WITNESSES,
        &[],
        Expect::Pass,
    ),
    history(
        "i2-get-frame-due",
        &I2_GET_DUE,
        I2_DUE_WITNESSES,
        I2_DUE,
        Expect::Pass,
    ),
    history(
        "i2-get-silent",
        &I2_GET_SILENT,
        I2_SILENT_WITNESSES,
        I2_DUE,
        Expect::Pass,
    ),
    control(
        history(
            "i2-get-due-accept-old",
            &I2_GET_DUE_ACCEPTED,
            I2_DUE_WITNESSES,
            I2_DUE,
            Expect::Violation(
                Obligation::Contain,
                "the owner accepted the displaced session's frames",
            ),
        ),
        &[
            "a replacement boot displaced the old session",
            DISPLACED_SENT,
        ],
    ),
    uploading(
        history(
            "i2-put",
            &I2_PUT,
            I2_PUT_WITNESSES,
            I2_PUT_OBLIGATIONS,
            Expect::Pass,
        ),
        2,
    ),
    control(
        uploading(
            history(
                "i2-put-freed",
                &I2_PUT_FREED,
                I2_PUT_WITNESSES,
                I2_PUT_OBLIGATIONS,
                Expect::Violation(
                    Obligation::Custody,
                    "a displaced upload released sources the device still held",
                ),
            ),
            2,
        ),
        &[
            "owner write held",
            "a replacement boot displaced the old session",
        ],
    ),
    control(
        uploading(
            history(
                "i2-put-same-identity",
                &I2_PUT_SAME,
                I2_PUT_WITNESSES,
                I2_PUT_OBLIGATIONS,
                Expect::Violation(
                    Obligation::Contain,
                    "a retry reused its identity across the replacement",
                ),
            ),
            2,
        ),
        &[
            "owner write held",
            "a replacement boot displaced the old session",
            "old work drained",
        ],
    ),
    four_slots(history(
        "i4-get-share",
        &I4_GET_SHARE,
        I4_SHARE_WITNESSES,
        I4_SHARE,
        Expect::Pass,
    )),
    control(
        four_slots(history(
            "i4-get-share-extended",
            &I4_GET_SHARE_EXTENDED,
            I4_SHARE_WITNESSES,
            I4_SHARE,
            Expect::Violation(
                Obligation::Resources,
                "a pressured request outlived its one deadline",
            ),
        )),
        &["saturating reads held", "a GET past the share was issued"],
    ),
    control(
        four_slots(history(
            "i4-get-share-peer-late",
            &I4_GET_SHARE_PEER_LATE,
            I4_SHARE_WITNESSES,
            I4_SHARE,
            Expect::Violation(
                Obligation::Progress,
                "an eligible peer's GET starved behind a saturated share",
            ),
        )),
        &["saturating reads held"],
    ),
    uploading(
        history("i4-space", &I4_SPACE, I4_SPACE_WITNESSES, I4, Expect::Pass),
        2,
    ),
    control(
        uploading(
            history(
                "i4-space-always-refuse",
                &I4_SPACE_REFUSING,
                I4_SPACE_WITNESSES,
                I4,
                Expect::Violation(
                    Obligation::Progress,
                    "a healed funded upload never published",
                ),
            ),
            2,
        ),
        &[
            "fill space exhausted",
            "the pressured upload was refused typed",
        ],
    ),
    control(
        uploading(
            history(
                "i4-space-refused-late",
                &I4_SPACE_REFUSED_LATE,
                I4_SPACE_WITNESSES,
                I4,
                Expect::Violation(
                    Obligation::Resources,
                    "a pressured upload outlived its one deadline",
                ),
            ),
            2,
        ),
        &["fill space exhausted"],
    ),
    control(
        uploading(
            history(
                "i4-space-erased",
                &I4_SPACE_ERASED,
                I4_SPACE_WITNESSES,
                I4,
                Expect::Violation(
                    Obligation::History,
                    "a rejected upload erased the incumbent",
                ),
            ),
            2,
        ),
        &[
            "fill space exhausted",
            "the pressured upload was refused typed",
        ],
    ),
    uploading(
        history(
            "i4-put-deferred",
            &I4_PUT_DEFERRED,
            I4_DEFERRED_WITNESSES,
            I4,
            Expect::Pass,
        ),
        2,
    ),
    control(
        uploading(
            history(
                "i4-put-deferred-extended",
                &I4_PUT_DEFERRED_EXTENDED,
                I4_DEFERRED_WITNESSES,
                I4,
                Expect::Violation(
                    Obligation::Resources,
                    "a deferred upload outlived its one deadline",
                ),
            ),
            2,
        ),
        &["upload stalled before its DATA"],
    ),
    control(
        uploading(
            history(
                "i4-put-deferred-no-effect",
                &I4_PUT_DEFERRED_NO_EFFECT,
                I4_DEFERRED_WITNESSES,
                I4,
                Expect::Violation(
                    Obligation::History,
                    "a deferred upload ended with an outcome its deadline cannot give",
                ),
            ),
            2,
        ),
        &["upload stalled before its DATA"],
    ),
    uploading(
        four_slots(history(
            "i5",
            &I5,
            I5_WITNESSES,
            I5_OBLIGATIONS,
            Expect::Pass,
        )),
        1,
    ),
    control(
        uploading(
            four_slots(history(
                "i5-a-capped-late",
                &I5_A_CAPPED_LATE,
                I5_WITNESSES,
                I5_OBLIGATIONS,
                Expect::Violation(
                    Obligation::Resources,
                    "a GET past a peer's share outlived its one deadline",
                ),
            )),
            1,
        ),
        &["A issued a GET past its share"],
    ),
    control(
        uploading(
            four_slots(history(
                "i5-globalized-cap",
                &I5_GLOBALIZED,
                I5_WITNESSES,
                I5_OBLIGATIONS,
                Expect::Violation(
                    Obligation::Resources,
                    "a peer's share was charged with another peer's work",
                ),
            )),
            1,
        ),
        &[
            "the pending upload holds A's share",
            "A's GET past its share was refused typed",
        ],
    ),
    control(
        uploading(
            four_slots(history(
                "i5-wrong-peer",
                &I5_WRONG_PEER,
                I5_WITNESSES,
                I5_OBLIGATIONS,
                Expect::Violation(
                    Obligation::Resources,
                    "a peer's share was charged with another peer's work",
                ),
            )),
            1,
        ),
        &[
            "the pending upload holds A's share",
            "A's GET past its share was refused typed",
        ],
    ),
    control(
        uploading(
            four_slots(history(
                "i5-b-uncharged",
                &I5_B_UNCHARGED,
                I5_WITNESSES,
                I5_OBLIGATIONS,
                Expect::Violation(
                    Obligation::Resources,
                    "a retained GET left its peer's share before its release",
                ),
            )),
            1,
        ),
        &["holds armed", "A's GET past its share was refused typed"],
    ),
    control(
        uploading(
            four_slots(history(
                "i5-b-late",
                &I5_B_LATE,
                I5_WITNESSES,
                I5_OBLIGATIONS,
                Expect::Violation(
                    Obligation::Progress,
                    "an eligible peer's GET starved behind a saturated share",
                ),
            )),
            1,
        ),
        &["the pending upload holds A's share"],
    ),
    control(
        uploading(
            four_slots(history(
                "i5-b-timed-out",
                &I5_B_TIMED_OUT,
                I5_WITNESSES,
                I5_OBLIGATIONS,
                Expect::Violation(
                    Obligation::Progress,
                    "an eligible peer's GET starved behind a saturated share",
                ),
            )),
            1,
        ),
        &[
            "the pending upload holds A's share",
            "A's GET past its share was refused typed",
        ],
    ),
    uploading(
        four_slots(history(
            "i5-get-masking",
            &I5_MASKED_READ,
            I5_WITNESSES,
            I5_OBLIGATIONS,
            Expect::Unsuccessful("the pending upload holds A's share"),
        )),
        1,
    ),
    control(
        uploading(
            history(
                "i3-put-invented-replay",
                &I3_PUT_INVENTED,
                I3_BEYOND_WITNESSES,
                I3_RESULT,
                Expect::Violation(
                    Obligation::History,
                    "an upload resolved its unknown outcome without a matching RESULT",
                ),
            ),
            1,
        ),
        &[
            "a RESULT drop armed",
            "the upload went unknown before its RESULT arrived",
        ],
    ),
    control(
        uploading(
            history(
                "i2-put-accept-old",
                &I2_PUT_ACCEPTED,
                I2_PUT_WITNESSES,
                I2_PUT_OBLIGATIONS,
                Expect::Violation(
                    Obligation::Contain,
                    "the owner accepted the displaced session's frames",
                ),
            ),
            2,
        ),
        &[
            "owner write held",
            "a replacement boot displaced the old session",
            "the displaced client sent beside the successor",
        ],
    ),
    uploading(
        history(
            "i3-put-late",
            &I3_PUT_LATE,
            I3_LATE_WITNESSES,
            I3_RESULT,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "i3-put-unknown-until-result",
            &I3_PUT_UNTIL_RESULT,
            I3_UNTIL_RESULT_WITNESSES,
            I3_UNTIL_RESULT,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "i3-put-first-result",
            &I3_PUT_FIRST_RESULT,
            I3_FIRST_RESULT_WITNESSES,
            I3_UNTIL_RESULT,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "i4-get-read-pool",
            &I4_GET_READ_POOL,
            I4_READ_POOL_WITNESSES,
            I4_SHARE,
            Expect::Pass,
        ),
        1,
    ),
    control(
        uploading(
            history(
                "i4-get-read-pool-always-refuse",
                &I4_GET_READ_POOL_REFUSING,
                I4_READ_POOL_WITNESSES,
                I4_SHARE,
                Expect::Violation(
                    Obligation::Progress,
                    "unrelated work stalled or read bytes outside the visible versions",
                ),
            ),
            1,
        ),
        &[
            "the read-response pool exhausted",
            "the GET under the exhausted pool ended typed within its deadline",
        ],
    ),
    history(
        "i4-get-space",
        &I4_GET_SPACE,
        I4_GET_SPACE_WITNESSES,
        I4_GET_SPACE_OBLIGATIONS,
        Expect::Pass,
    ),
    uploading(
        four_slots(history(
            "i4-put-request",
            &I4_PUT_REQUEST,
            I4_REQUEST_WITNESSES,
            I4,
            Expect::Pass,
        )),
        2,
    ),
    sourcing(
        uploading(
            history(
                "i4-put-source",
                &I4_PUT_SOURCE,
                I4_SOURCE_WITNESSES,
                I4,
                Expect::Pass,
            ),
            1,
        ),
        MANY_SOURCE_BYTES,
    ),
    control(
        uploading(
            history(
                "i3-put-late-early",
                &I3_PUT_LATE_EARLY,
                I3_LATE_WITNESSES,
                I3_RESULT,
                Expect::Violation(
                    Obligation::History,
                    "an upload resolved its unknown outcome before its RESULT was received",
                ),
            ),
            1,
        ),
        &[
            "a RESULT delay armed",
            "the upload went unknown before its RESULT arrived",
        ],
    ),
    control(
        uploading(
            history(
                "i3-put-unknown-until-result-early",
                &I3_PUT_UNTIL_RESULT_EARLY,
                I3_UNTIL_RESULT_WITNESSES,
                I3_UNTIL_RESULT,
                Expect::Violation(
                    Obligation::History,
                    "an upload resolved its unknown outcome before its RESULT was received",
                ),
            ),
            1,
        ),
        &[
            "a RESULT delay armed",
            "the upload went unknown before its RESULT arrived",
        ],
    ),
    control(
        uploading(
            history(
                "i3-put-unknown-until-result-failed",
                &I3_PUT_UNTIL_RESULT_FAILED,
                I3_UNTIL_RESULT_WITNESSES,
                I3_UNTIL_RESULT,
                Expect::Violation(
                    Obligation::History,
                    "an upload resolved its unknown outcome before its RESULT was received",
                ),
            ),
            1,
        ),
        &[
            "a RESULT delay armed",
            "the upload went unknown before its RESULT arrived",
        ],
    ),
    control(
        uploading(
            history(
                "i3-put-late-unresolved",
                &I3_PUT_LATE_UNRESOLVED,
                I3_LATE_WITNESSES,
                I3_RESULT,
                Expect::Violation(
                    Obligation::History,
                    "a delayed matching RESULT left the unknown upload unresolved",
                ),
            ),
            1,
        ),
        &[
            "a RESULT delay armed",
            "the upload went unknown before its RESULT arrived",
        ],
    ),
    control(
        sourcing(
            uploading(
                history(
                    "i4-put-source-over-grant",
                    &I4_PUT_SOURCE_OVER,
                    I4_SOURCE_WITNESSES,
                    I4,
                    Expect::Violation(Obligation::Resources, "an upload passed its granted credit"),
                ),
                1,
            ),
            MANY_SOURCE_BYTES,
        ),
        &["the upload waited on its source slots"],
    ),
    getting(
        uploading(
            four_slots(history(
                "i7-begin-refused-readmitted",
                &I7_BEGIN_DELAYED,
                I7_BEGIN_DELAYED_WITNESSES,
                I7,
                Expect::Pass,
            )),
            2,
        ),
        [0, 0],
    ),
    getting(
        uploading(
            four_slots(history(
                "i7-begin-refused-prompt",
                &I7_BEGIN_PROMPT,
                I7_BEGIN_PROMPT_WITNESSES,
                I7,
                Expect::Pass,
            )),
            2,
        ),
        [0, 0],
    ),
    getting(
        uploading(
            history(
                "i7-cancel-overtakes-begin",
                &I7_CANCEL_DELAYED,
                I7_CANCEL_DELAYED_WITNESSES,
                I7,
                Expect::Pass,
            ),
            1,
        ),
        [0, 0],
    ),
    getting(
        uploading(
            history(
                "i7-begin-ahead-of-cancel",
                &I7_CANCEL_PROMPT,
                I7_CANCEL_PROMPT_WITNESSES,
                I7,
                Expect::Pass,
            ),
            1,
        ),
        [0, 0],
    ),
    getting(
        four_slots(history(
            "i7-get-refused-readmitted",
            &I7_GET_DELAYED,
            I7_GET_DELAYED_WITNESSES,
            I7,
            Expect::Pass,
        )),
        [0, 3],
    ),
    getting(
        four_slots(history(
            "i7-get-refused-prompt",
            &I7_GET_PROMPT,
            I7_GET_PROMPT_WITNESSES,
            I7,
            Expect::Pass,
        )),
        [0, 3],
    ),
    getting(
        history(
            "i6-fill-unwound-submit",
            &I6_UNWOUND,
            I6_UNWOUND_WITNESSES,
            I6,
            Expect::Pass,
        ),
        [0, 0],
    ),
    getting(
        history(
            "i6-fill-submitted",
            &I6_SUBMITTED,
            I6_SUBMITTED_WITNESSES,
            I6,
            Expect::Pass,
        ),
        [0, 0],
    ),
    uploading(
        history(
            "i8-get-on-draining-upload-slot",
            &I8_DRAINING,
            I8_DRAINING_WITNESSES,
            I8,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "i8-get-after-upload-drained",
            &I8_DRAINED,
            I8_DRAINED_WITNESSES,
            I8,
            Expect::Pass,
        ),
        1,
    ),
    history(
        "i9-lost-busy-refusal-unanswered",
        &I9_LOST,
        I9_LOST_WITNESSES,
        I9,
        Expect::Pass,
    ),
    history(
        "i9-busy-refusal-delivered",
        &I9_DELIVERED,
        I9_DELIVERED_WITNESSES,
        I9,
        Expect::Pass,
    ),
    uploading(
        history(
            "i10-turn-after-unwound-upload-write",
            &I10_UNWOUND,
            I10_UNWOUND_WITNESSES,
            I10,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "i10-turn-after-submitted-upload-write",
            &I10_SUBMITTED,
            I10_SUBMITTED_WITNESSES,
            I10,
            Expect::Pass,
        ),
        1,
    ),
    control(
        uploading(
            history(
                "i10-next-turn-unwound",
                &I10_NEXT_UNWOUND,
                I10_UNWOUND_WITNESSES,
                I10,
                Expect::Violation(
                    Obligation::Contain,
                    "an owner turn unwound after the upload's write submit",
                ),
            ),
            1,
        ),
        I10_TAKEN_PREMISE,
    ),
    control(
        uploading(
            history(
                "i10-held-count-differs",
                &I10_LANES_DIFFER,
                I10_UNWOUND_WITNESSES,
                I10,
                Expect::Violation(
                    Obligation::Contain,
                    "an upload's held count left its lane ring's entries",
                ),
            ),
            1,
        ),
        I10_TAKEN_PREMISE,
    ),
    control(
        uploading(
            history(
                "i10-unwound-no-effect",
                &I10_NO_EFFECT,
                I10_UNWOUND_WITNESSES,
                I10,
                Expect::Violation(
                    Obligation::History,
                    "an admitted upload whose write submit unwound claimed no effect",
                ),
            ),
            1,
        ),
        I10_RETURNED_PREMISE,
    ),
    control(
        uploading(
            history(
                "i10-unwound-published",
                &I10_PUBLISHED,
                I10_UNWOUND_WITNESSES,
                I10,
                Expect::Violation(
                    Obligation::History,
                    "an upload whose write submit unwound published",
                ),
            ),
            1,
        ),
        I10_RETURNED_PREMISE,
    ),
    control(
        uploading(
            history(
                "i10-close-unwound",
                &I10_CLOSE_UNWOUND,
                I10_UNWOUND_WITNESSES,
                I10,
                Expect::Violation(
                    Obligation::Contain,
                    "the owner's close unwound after the upload's write submit",
                ),
            ),
            1,
        ),
        I10_ENDED_PREMISE,
    ),
    control(
        uploading(
            history(
                "i10-submitted-turn-unwound",
                &I10_UNDECLARED,
                I10_SUBMITTED_WITNESSES,
                I10,
                Expect::Violation(
                    Obligation::Contain,
                    "the owner's turn unwound submitting the upload's write",
                ),
            ),
            1,
        ),
        I10_PREPARED_PREMISE,
    ),
    uploading(
        history(
            "i11-resident-read-after-insert",
            &I11_AFTER_INSERT,
            I11_AFTER_INSERT_WITNESSES,
            I11,
            Expect::Pass,
        ),
        1,
    ),
    history(
        "i11-resident-read-alone",
        &I11_NO_INSERT,
        I11_NO_INSERT_WITNESSES,
        I11,
        Expect::Pass,
    ),
    control(
        uploading(
            history(
                "i11-resident-read-judged-missed",
                &I11_JUDGED_MISSED,
                I11_AFTER_INSERT_WITNESSES,
                I11,
                Expect::Violation(
                    Obligation::Progress,
                    "unrelated work stalled or read bytes outside the visible versions",
                ),
            ),
            1,
        ),
        I11_PREMISE,
    ),
    getting(
        uploading(
            history(
                "i12-put-begin-after-its-upload-ended",
                &I12_LATE_BEGIN,
                I12_LATE_WITNESSES,
                I12,
                Expect::Pass,
            ),
            1,
        ),
        [0, 0],
    ),
    getting(
        uploading(
            history(
                "i12-put-begin-delivered-once",
                &I12_PROMPT_BEGIN,
                I12_PROMPT_WITNESSES,
                I12,
                Expect::Pass,
            ),
            1,
        ),
        [0, 0],
    ),
    control(
        getting(
            uploading(
                history(
                    "i12-put-judged-live",
                    &I12_JUDGED_LIVE,
                    I12_PROMPT_WITNESSES,
                    I12,
                    Expect::Violation(Obligation::History, FILLED_AFTER_AUTHORITY),
                ),
                1,
            ),
            [0, 0],
        ),
        I12_LIVE_PREMISE,
    ),
    control(
        four_slots(history(
            "i4-get-share-untyped",
            &I4_GET_SHARE_UNTYPED,
            I4_SHARE_WITNESSES,
            I4_SHARE,
            Expect::Violation(
                Obligation::Resources,
                "a GET past the share ended without a typed pressure outcome",
            ),
        )),
        &["saturating reads held", "a GET past the share was issued"],
    ),
    control(
        uploading(
            history(
                "i4-get-read-pool-untyped",
                &I4_GET_READ_POOL_UNTYPED,
                I4_READ_POOL_WITNESSES,
                I4_SHARE,
                Expect::Violation(
                    Obligation::Resources,
                    "a GET under an exhausted read pool ended without its typed pressure",
                ),
            ),
            1,
        ),
        &[
            "the read-response pool exhausted",
            "a GET met the exhausted pool",
        ],
    ),
    control(
        uploading(
            four_slots(history(
                "i4-put-request-untyped",
                &I4_PUT_REQUEST_UNTYPED,
                I4_REQUEST_WITNESSES,
                I4,
                Expect::Violation(
                    Obligation::Resources,
                    "an upload past its share ended without its typed pressure",
                ),
            )),
            2,
        ),
        &[
            "upload stalled before its DATA",
            "a second upload met the peer's upload share",
        ],
    ),
    control(
        uploading(
            history(
                "i4-space-untyped",
                &I4_SPACE_UNTYPED,
                I4_SPACE_WITNESSES,
                I4,
                Expect::Violation(
                    Obligation::Resources,
                    "an upload under pressure ended without a typed refusal",
                ),
            ),
            2,
        ),
        &["fill space exhausted"],
    ),
    control(
        uploading(
            history(
                "i4-put-deferred-published",
                &I4_PUT_DEFERRED_PUBLISHED,
                I4_DEFERRED_WITNESSES,
                I4,
                Expect::Violation(
                    Obligation::History,
                    "a deferred upload published bytes its supplier never gave",
                ),
            ),
            2,
        ),
        &["upload stalled before its DATA"],
    ),
    control(
        sourcing(
            uploading(
                history(
                    "i4-put-source-untapped",
                    &I4_PUT_SOURCE_UNTAPPED,
                    I4_SOURCE_WITNESSES,
                    I4,
                    Expect::Violation(
                        Obligation::Resources,
                        "the credit check saw no captured fragment",
                    ),
                ),
                1,
            ),
            MANY_SOURCE_BYTES,
        ),
        &["the upload waited on its source slots"],
    ),
    control(
        uploading(
            history(
                "i3-put-retry-regressed",
                &I3_PUT_RETRY_REGRESSED,
                I3_RETRY_WITNESSES,
                I3_RESULT,
                Expect::Violation(Obligation::History, "a known upload outcome regressed"),
            ),
            1,
        ),
        &["a RESULT drop armed", "upload published"],
    ),
    control(
        uploading(
            history(
                "i1-put-disagreed",
                &I1_PUT_DISAGREED,
                I1_PUT_WITNESSES,
                I1,
                Expect::Violation(
                    Obligation::Bytes,
                    "a GET disagreed with the upload's judged outcome",
                ),
            ),
            1,
        ),
        &["the upload's actual outcome judged"],
    ),
    uploading(
        history(
            "i13-put-with-metadata",
            &I13_WITH_METADATA,
            I13_WITNESSES,
            I13,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "i13-put-without-metadata",
            &I13_WITHOUT_METADATA,
            I13_WITNESSES,
            I13,
            Expect::Pass,
        ),
        1,
    ),
    control(
        uploading(
            history(
                "i13-put-record-damaged",
                &I13_RECORD_DAMAGED,
                I13_WITNESSES,
                BYTES_HISTORY,
                Expect::Violation(Obligation::Bytes, UNCHECKED_RECORD),
            ),
            1,
        ),
        I13_DAMAGED_PREMISE,
    ),
    control(
        uploading(
            history(
                "i13-put-judged-without-metadata",
                &I13_JUDGED_WITHOUT_METADATA,
                I13_WITNESSES,
                I13,
                Expect::Violation(Obligation::History, ANOTHER_MANIFEST),
            ),
            1,
        ),
        I13_JUDGED_PREMISE,
    ),
    control(
        uploading(
            history(
                "i14-known-result-across-fresh-session",
                &I14_FRESH_SESSION,
                I14_FRESH_WITNESSES,
                I14,
                Expect::Pass,
            ),
            1,
        ),
        &[I14_FIRST_PUBLISHED, I14_REPLACED],
    ),
    control(
        uploading(
            history(
                "i14-known-result-in-one-session",
                &I14_ONE_SESSION,
                I14_ONE_WITNESSES,
                I14,
                Expect::Pass,
            ),
            1,
        ),
        &[I14_FIRST_PUBLISHED, I14_KEPT],
    ),
    control(
        uploading(
            history(
                "i14-known-result-changed",
                &I14_RESULT_CHANGED,
                I14_FRESH_WITNESSES,
                I14,
                Expect::Violation(Obligation::History, "a known attempt result changed"),
            ),
            1,
        ),
        &[I14_FIRST_PUBLISHED, I14_REPLACED],
    ),
    control(
        uploading(
            history(
                "i14-known-result-dropped",
                &I14_RESULT_DROPPED,
                I14_FRESH_WITNESSES,
                I14,
                Expect::Violation(Obligation::History, "a known attempt result changed"),
            ),
            1,
        ),
        &[I14_FIRST_PUBLISHED, I14_REPLACED],
    ),
    getting(
        uploading(
            history(
                "i15-put-cancel-naming-another-key",
                &I15_OTHER_KEY,
                I15_OTHER_KEY_WITNESSES,
                I15,
                Expect::Pass,
            ),
            1,
        ),
        [0, 0],
    ),
    getting(
        uploading(
            history(
                "i15-put-nothing-injected",
                &I15_NOTHING_INJECTED,
                I15_NOTHING_WITNESSES,
                I15,
                Expect::Pass,
            ),
            1,
        ),
        [0, 0],
    ),
    control(
        getting(
            uploading(
                history(
                    "i15-put-cancel-ended-the-upload",
                    &I15_OWN_KEY,
                    I15_OTHER_KEY_WITNESSES,
                    I15,
                    Expect::Violation(Obligation::History, "the rows of one attempt name two keys"),
                ),
                1,
            ),
            [0, 0],
        ),
        I15_OWN_KEY_PREMISE,
    ),
    control(
        history(
            "i16-publish-without-clock-sample",
            &I16_UNSAMPLED,
            I16_UNSAMPLED_WITNESSES,
            I16,
            Expect::Pass,
        ),
        &[I16_WRITTEN],
    ),
    control(
        history(
            "i16-publish-with-clock-sample",
            &I16_SAMPLED,
            I16_SAMPLED_WITNESSES,
            I16,
            Expect::Pass,
        ),
        &[I16_WRITTEN, I16_PUBLISHED],
    ),
    control(
        history(
            "i16-publish-judged-unsampled",
            &I16_JUDGED_UNSAMPLED,
            I16_UNSAMPLED_WITNESSES,
            I16,
            Expect::Violation(
                Obligation::History,
                "a publication acknowledged without a clock sample",
            ),
        ),
        &[I16_WRITTEN],
    ),
    uploading(
        history(
            "i10-held-count-read-after-unwound-take",
            &I10_READING_UNWOUND,
            I10_READING_UNWOUND_WITNESSES,
            I10_READING,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "i10-held-count-read-after-submitted-take",
            &I10_READING_SUBMITTED,
            I10_READING_SUBMITTED_WITNESSES,
            I10_READING,
            Expect::Pass,
        ),
        1,
    ),
    control(
        uploading(
            history(
                "i10-read-between-turns-differs",
                &I10_READING_DIFFERS_BETWEEN,
                I10_READING_UNWOUND_WITNESSES,
                I10_READING,
                Expect::Violation(
                    Obligation::Contain,
                    "an upload's held count left its lane ring's entries",
                ),
            ),
            1,
        ),
        I10_TAKEN_PREMISE,
    ),
    control(
        uploading(
            history(
                "i10-read-after-next-turn-differs",
                &I10_READING_DIFFERS_AFTER,
                I10_READING_UNWOUND_WITNESSES,
                I10_READING,
                Expect::Violation(
                    Obligation::Contain,
                    "an upload's held count left its lane ring's entries",
                ),
            ),
            1,
        ),
        I10_READING_RETURNED_PREMISE,
    ),
    uploading(
        history(
            "i17-put-cancelled-data-late",
            &I17_PUT_DELAYED,
            I17_DELAYED_WITNESSES,
            I3_RESULT,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "i17-put-cancelled-data-prompt",
            &I17_PUT_PROMPT,
            I17_PROMPT_WITNESSES,
            I3_RESULT,
            Expect::Pass,
        ),
        1,
    ),
    control(
        getting(
            uploading(
                history(
                    "i17-put-judged-live",
                    &I17_JUDGED_LIVE,
                    I17_LIVE_WITNESSES,
                    I3_RESULT,
                    Expect::Violation(Obligation::History, "attempt activity after a known result"),
                ),
                1,
            ),
            [0, 0],
        ),
        I17_LIVE_PREMISE,
    ),
];

/// The histories of a held fragment sent again while the receipt has a
/// hole, their sibling and the controls of their credit and result steps.
/// They stand in an array of their own beside `INCIDENTS`, so that
/// neither array passes the size clippy admits for a `const` array.
pub(crate) const RESENT_FRAGMENTS: [History; 4] = [
    getting(
        uploading(
            history(
                "i3-put-duplicate-resent",
                &I3_PUT_DUPLICATE_RESENT,
                I3_RESENT_WITNESSES,
                I3_CREDIT,
                Expect::Pass,
            ),
            1,
        ),
        [0, 0],
    ),
    control(
        getting(
            uploading(
                history(
                    "i3-put-duplicate-resent-credit",
                    &I3_PUT_DUPLICATE_RESENT_CREDIT,
                    I3_RESENT_WITNESSES,
                    I3_CREDIT,
                    Expect::Violation(Obligation::Resources, "a duplicate fragment created credit"),
                ),
                1,
            ),
            [0, 0],
        ),
        &["every fragment duplicated", RESENT],
    ),
    control(
        getting(
            uploading(
                history(
                    "i3-put-duplicate-resent-result",
                    &I3_PUT_DUPLICATE_RESENT_RESULT,
                    I3_RESENT_WITNESSES,
                    I3_CREDIT,
                    Expect::Violation(Obligation::Resources, "a duplicate fragment created credit"),
                ),
                1,
            ),
            [0, 0],
        ),
        &["every fragment duplicated", RESENT],
    ),
    getting(
        uploading(
            history(
                "i3-put-duplicate-filled",
                &I3_PUT_DUPLICATE_FILLED,
                I3_FILLED_WITNESSES,
                I3_CREDIT,
                Expect::Pass,
            ),
            1,
        ),
        [0, 0],
    ),
];

/// The I10 histories whose close meets a device set to prove its stop.
/// They stand apart from `INCIDENTS`, whose const array is at the size
/// clippy's `large_const_arrays` admits.
pub(crate) const PROVEN_STOP_CLOSES: [History; 2] = [
    uploading(
        history(
            "i10-proven-stop-close-unwound",
            &I10_CLOSE_PROVEN,
            I10_CLOSE_PROVEN_WITNESSES,
            I10,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "i10-proven-stop-close-submitted",
            &I10_SUBMITTED_CLOSE_PROVEN,
            I10_SUBMITTED_CLOSE_PROVEN_WITNESSES,
            I10,
            Expect::Pass,
        ),
        1,
    ),
];

/// The histories of a PUT ACK that arrives after a later one, and the
/// three controls that fail through their rule: one through the
/// comparison's base clause and one through its grant clause, both at the
/// late ACK's arrival, and one through the check at the upload's result.
/// They stand apart from `INCIDENTS`, as `PROVEN_STOP_CLOSES` does.
pub(crate) const ACKS_AFTER_A_LATER_ONE: [History; 5] = [
    sourcing(
        getting(
            uploading(
                history(
                    "i3-put-ack-late",
                    &I3_PUT_ACK_LATE,
                    I3_ACK_LATE_WITNESSES,
                    I3_ACK_LATE,
                    Expect::Pass,
                ),
                1,
            ),
            [0, 0],
        ),
        MANY_SOURCE_BYTES,
    ),
    sourcing(
        getting(
            uploading(
                history(
                    "i3-put-ack-in-order",
                    &I3_PUT_ACK_IN_ORDER,
                    I3_ACK_IN_ORDER_WITNESSES,
                    I3_ACK_LATE,
                    Expect::Pass,
                ),
                1,
            ),
            [0, 0],
        ),
        MANY_SOURCE_BYTES,
    ),
    control(
        sourcing(
            getting(
                uploading(
                    history(
                        "i3-put-ack-judged-regressed",
                        &I3_PUT_ACK_JUDGED_REGRESSED,
                        I3_ACK_LATE_WITNESSES,
                        I3_ACK_LATE,
                        Expect::Violation(
                            Obligation::Resources,
                            "the attempt's receipt base or grant regressed",
                        ),
                    ),
                    1,
                ),
                [0, 0],
            ),
            MANY_SOURCE_BYTES,
        ),
        &[STALE_ACK_DELAYED, STALE_ACK_AHEAD],
    ),
    control(
        sourcing(
            getting(
                uploading(
                    history(
                        "i3-put-ack-judged-grant-regressed",
                        &I3_PUT_ACK_JUDGED_GRANT_REGRESSED,
                        I3_ACK_LATE_WITNESSES,
                        I3_ACK_LATE,
                        Expect::Violation(
                            Obligation::Resources,
                            "the attempt's receipt base or grant regressed",
                        ),
                    ),
                    1,
                ),
                [0, 0],
            ),
            MANY_SOURCE_BYTES,
        ),
        &[STALE_ACK_DELAYED, STALE_ACK_AHEAD],
    ),
    control(
        sourcing(
            getting(
                uploading(
                    history(
                        "i3-put-ack-result-judged-regressed",
                        &I3_PUT_ACK_RESULT_JUDGED_REGRESSED,
                        I3_ACK_LATE_WITNESSES,
                        I3_ACK_LATE,
                        Expect::Violation(
                            Obligation::Resources,
                            "the attempt's receipt base or grant regressed",
                        ),
                    ),
                    1,
                ),
                [0, 0],
            ),
            MANY_SOURCE_BYTES,
        ),
        &[STALE_ACK_DELAYED, STALE_ACK_AHEAD, STALE_ACK_KEPT],
    ),
];

/// The histories of an upload fragment resent after the owner consumed it.
/// They stand apart from `INCIDENTS`, as `PROVEN_STOP_CLOSES` does.
pub(crate) const CONSUMED_FRAGMENTS_RESENT: [History; 3] = [
    uploading(
        history(
            "i31-put-consumed-fragments-resent",
            &I31_RESENDING,
            I31_RESENDING_WITNESSES,
            I31_OBLIGATIONS,
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "i31-put-fragments-carried-once",
            &I31_PROMPT,
            I31_PROMPT_WITNESSES,
            I31_OBLIGATIONS,
            Expect::Pass,
        ),
        1,
    ),
    control(
        uploading(
            history(
                "i31-put-resent-judged-validated-twice",
                &I31_RESENDING_TWICE,
                I31_RESENDING_WITNESSES,
                I31_OBLIGATIONS,
                Expect::Violation(
                    Obligation::History,
                    "an attempt validated one fragment twice",
                ),
            ),
            1,
        ),
        I31_RESENDING_PREMISE,
    ),
];

/// The histories that judge an upload's source slots at its deadline and
/// before it. They stand apart from `INCIDENTS`, as `PROVEN_STOP_CLOSES`
/// does.
pub(crate) const DEADLINE_HELD_SOURCES: [History; 3] = [
    uploading(
        history(
            "i1-put-kept",
            &I1_PUT_KEPT,
            I1_PUT_KEPT_WITNESSES,
            &[Obligation::Custody],
            Expect::Pass,
        ),
        1,
    ),
    uploading(
        history(
            "i1-put-released",
            &I1_PUT_RELEASED,
            I1_PUT_RELEASED_WITNESSES,
            &[Obligation::History],
            Expect::Pass,
        ),
        1,
    ),
    control(
        uploading(
            history(
                "i1-put-kept-judged-recycled",
                &I1_PUT_KEPT_RECYCLED,
                I1_PUT_KEPT_WITNESSES,
                &[Obligation::Custody],
                Expect::Violation(
                    Obligation::Custody,
                    "a deadline recycled sources the device still held",
                ),
            ),
            1,
        ),
        I1_PUT_KEPT_PREMISE,
    ),
];

/// The histories that judge an upload's credit past a lost first send of
/// PUT DATA 1. They stand apart from `INCIDENTS`, as `PROVEN_STOP_CLOSES`
/// does.
pub(crate) const SOURCES_PAST_A_LOST_SEND: [History; 3] = [
    sourcing(
        uploading(
            history(
                "i4-put-source-first-send-lost",
                &I4_PUT_SOURCE_LOST,
                I4_SOURCE_LOST_WITNESSES,
                I4_SOURCE_LOST_OBLIGATIONS,
                Expect::Pass,
            ),
            1,
        ),
        MANY_SOURCE_BYTES,
    ),
    sourcing(
        uploading(
            history(
                "i4-put-source-no-send-lost",
                &I4_PUT_SOURCE_KEPT,
                I4_SOURCE_KEPT_WITNESSES,
                I4_SOURCE_LOST_OBLIGATIONS,
                Expect::Pass,
            ),
            1,
        ),
        MANY_SOURCE_BYTES,
    ),
    control(
        sourcing(
            uploading(
                history(
                    "i4-put-source-first-send-lost-over-grant",
                    &I4_PUT_SOURCE_LOST_SHRUNK,
                    I4_SOURCE_LOST_WITNESSES,
                    I4_SOURCE_LOST_OBLIGATIONS,
                    Expect::Violation(Obligation::Resources, "an upload passed its granted credit"),
                ),
                1,
            ),
            MANY_SOURCE_BYTES,
        ),
        I4_SOURCE_LOST_PREMISE,
    ),
];

/// The histories of an expiry sweep below a version's deadline and at it:
/// one tick below, judged in the step that holds the clock, and one tick
/// and two whole seconds below, judged in a later turn through the rule of
/// an expiry before the deadline. They stand apart from `INCIDENTS`, as
/// `PROVEN_STOP_CLOSES` does.
pub(crate) const SWEEPS_BELOW_A_DEADLINE: [History; 7] = [
    history(
        "i1-sweep-below-deadline",
        &I1_SWEEP_BELOW,
        I1_SWEEP_BELOW_WITNESSES,
        I1_SWEEP,
        Expect::Pass,
    ),
    history(
        "i1-sweep-at-deadline",
        &I1_SWEEP_AT,
        I1_SWEEP_AT_WITNESSES,
        I1_SWEEP,
        Expect::Pass,
    ),
    control(
        history(
            "i1-sweep-below-judged-removed",
            &I1_SWEEP_BELOW_REMOVED,
            I1_SWEEP_BELOW_WITNESSES,
            I1_SWEEP,
            Expect::Violation(Obligation::History, I1_SWEEP_EARLY_END),
        ),
        I1_SWEEP_BELOW_PREMISE,
    ),
    history(
        "i1-sweep-below",
        &I1_HELD_SWEEP_TICK,
        I1_HELD_SWEEP_TICK_WITNESSES,
        I1_SWEEP,
        Expect::Pass,
    ),
    history(
        "i1-sweep-seconds-below",
        &I1_HELD_SWEEP_SECONDS,
        I1_HELD_SWEEP_SECONDS_WITNESSES,
        I1_SWEEP,
        Expect::Pass,
    ),
    control(
        history(
            "i1-sweep-removed",
            &I1_HELD_SWEEP_REMOVED,
            I1_HELD_SWEEP_SECONDS_WITNESSES,
            I1_SWEEP,
            Expect::Violation(
                Obligation::History,
                "expiry removed a label before its deadline",
            ),
        ),
        I1_HELD_SWEEP_PREMISE,
    ),
    control(
        history(
            "i1-sweep-unbound",
            &I1_HELD_SWEEP_UNBOUND,
            I1_HELD_SWEEP_SECONDS_WITNESSES,
            I1_SWEEP,
            Expect::Violation(
                Obligation::History,
                "expiry removed a label before its deadline",
            ),
        ),
        I1_HELD_SWEEP_PREMISE,
    ),
];

/// The histories that judge the owner's PUT ACKs against the fragment count
/// of the upload's manifest, and the four controls of that judgment, one
/// for each field it compares. They stand apart from `INCIDENTS`, as
/// `PROVEN_STOP_CLOSES` does.
pub(crate) const ACKS_WITHIN_THE_MANIFEST: [History; 6] = [
    control(
        sourcing(
            uploading(
                history(
                    "i32-put-whole-fragments-within-their-count",
                    &I32_WHOLE,
                    I32_WITNESSES,
                    I32_OBLIGATIONS,
                    Expect::Pass,
                ),
                1,
            ),
            I32_WHOLE_LEN as u32,
        ),
        I32_PREMISE,
    ),
    control(
        sourcing(
            uploading(
                history(
                    "i32-put-short-last-fragment-within-its-count",
                    &I32_SHORT,
                    I32_WITNESSES,
                    I32_OBLIGATIONS,
                    Expect::Pass,
                ),
                1,
            ),
            I32_SHORT_LEN as u32,
        ),
        I32_PREMISE,
    ),
    i32_control(
        "i32-put-receipt-base-judged-by-a-smaller-count",
        &I32_SMALLER_RECEIPT_BASE,
    ),
    i32_control(
        "i32-put-receipt-grant-judged-by-a-smaller-count",
        &I32_SMALLER_RECEIPT_GRANT,
    ),
    i32_control(
        "i32-put-ack-base-judged-by-a-smaller-count",
        &I32_SMALLER_ACK_BASE,
    ),
    i32_control(
        "i32-put-ack-grant-judged-by-a-smaller-count",
        &I32_SMALLER_ACK_GRANT,
    ),
];

/// The histories of source retention under a receipt stalled at a hole, and
/// the two controls that fail through the rules their steps raise: one at
/// the judgment of the source slots and one at the upload's outcome.
/// They stand apart from `INCIDENTS`, as `PROVEN_STOP_CLOSES` does.
///
/// The property is the one the `net::upload` module documentation states
/// for source custody: a source slot stays held until the receipt passes
/// its fragment. The histories judge it through the rule "retransmission
/// retention ended before the receipt base passed its fragment", which
/// the `retention` check of `oracle::attempts` raises and
/// `narrate/rules.rs` lists among the oracle's texts.
pub(crate) const RETENTION_UNDER_A_STALLED_RECEIPT: [History; 4] = [
    control(
        getting(
            uploading(
                history(
                    "i3-put-hole-stalled",
                    &I3_PUT_STALLED,
                    I3_STALLED_WITNESSES,
                    I3_STALLED,
                    Expect::Pass,
                ),
                1,
            ),
            [0, 0],
        ),
        I3_STALLED_PREMISE,
    ),
    control(
        getting(
            uploading(
                history(
                    "i3-put-sources-at-receipt",
                    &I3_PUT_UNSTALLED,
                    I3_UNSTALLED_WITNESSES,
                    I3_UNSTALLED,
                    Expect::Pass,
                ),
                1,
            ),
            [0, 0],
        ),
        &["upload DATA supplied"],
    ),
    control(
        getting(
            uploading(
                history(
                    "i3-put-hole-stalled-judged-released",
                    &I3_PUT_STALLED_RELEASED,
                    I3_STALLED_WITNESSES,
                    I3_STALLED,
                    Expect::Violation(
                        Obligation::Custody,
                        "retransmission retention ended before the receipt base passed its fragment",
                    ),
                ),
                1,
            ),
            [0, 0],
        ),
        I3_STALLED_PREMISE,
    ),
    control(
        getting(
            uploading(
                history(
                    "i3-put-sources-judged-unreceived",
                    &I3_PUT_UNRECEIVED,
                    I3_UNSTALLED_WITNESSES,
                    I3_UNSTALLED,
                    Expect::Violation(
                        Obligation::History,
                        "an upload claimed publication without a delivered RESULT",
                    ),
                ),
                1,
            ),
            [0, 0],
        ),
        I3_UNRECEIVED_PREMISE,
    ),
];

#[cfg(test)]
mod tests {
    use crate::oracle::Obligation;
    use crate::sim::manifest::Manifest;
    use crate::sim::trace::{Loaded, Outcome, PAYLOAD, Terminal, load};
    use crate::sim::turn::End;

    use super::super::super::bundle::{Site, admit, failure_code, traced};
    use super::super::super::replay::{FailureIdentity, Replayed, replay, violated};
    use super::super::{Expect, cataloged};
    use super::{
        ACKS_AFTER_A_LATER_ONE, ACKS_WITHIN_THE_MANIFEST, CONSUMED_FRAGMENTS_RESENT,
        DEADLINE_HELD_SOURCES, INCIDENTS, PROVEN_STOP_CLOSES, RESENT_FRAGMENTS,
        RETENTION_UNDER_A_STALLED_RECEIPT, RETRIED_PREPARES, SOURCES_PAST_A_LOST_SEND,
        SWEEPS_BELOW_A_DEADLINE,
    };
    use crate::net::observe::Failure;
    use crate::net::terminal_tests::{OBLIGATIONS, record_controls};

    fn manifest(name: &str) -> Manifest {
        let text = crate::sim::manifest_tests::sample(name, &"a".repeat(64), "x86_64-linux");
        Manifest::parse(&text).expect("a valid manifest")
    }

    fn ran(name: &str) -> (Outcome, Option<[u8; PAYLOAD]>, Vec<u8>) {
        let bytes = traced(admit(&manifest(name)).expect("admitted"), Vec::new()).sink;
        let loaded = load(&bytes, 1_000_000).expect("a loadable bundle");
        let Terminal::Complete { outcome, .. } = loaded.terminal else {
            panic!("{name}: {:?}", loaded.terminal);
        };
        (outcome, loaded.violation, bytes)
    }

    /// History `name` recorded under `root`: its terminal, its violation
    /// record and the bundle.
    fn ran_at(name: &str, root: u64) -> (Terminal, Option<[u8; PAYLOAD]>, Vec<u8>) {
        let (loaded, bytes) = loaded_at(name, root);
        (loaded.terminal, loaded.violation, bytes)
    }

    fn loaded_at(name: &str, root: u64) -> (Loaded, Vec<u8>) {
        let mut manifest = manifest(name);
        manifest.root = root;
        let closed = traced(admit(&manifest).expect("admitted"), Vec::new());
        let loaded = load(&closed.sink, manifest.capacity().records()).expect("a loadable bundle");
        (loaded, closed.sink)
    }

    /// Under each pinned root `i3-put-hole-stalled` and
    /// `i3-put-sources-at-receipt` end in a pass with no violation record,
    /// and each run replays to an equal digest. The verdicts are collected
    /// first and asserted after every run has ended.
    #[test]
    fn the_stalled_receipt_histories_pass_at_pinned_roots() {
        let mut wrong = Vec::new();
        for name in ["i3-put-hole-stalled", "i3-put-sources-at-receipt"] {
            for root in [1, 250, 500] {
                let (terminal, violation, bytes) = ran_at(name, root);
                let passed = violation.is_none()
                    && matches!(
                        terminal,
                        Terminal::Complete {
                            outcome: Outcome::Pass,
                            ..
                        }
                    );
                let replayed = replay(&bytes).is_ok_and(|ran| ran.0 == Replayed::Reproduced);
                if !passed || !replayed {
                    wrong.push(format!(
                        "{name} at {root}: passed {passed}, replayed equal {replayed}"
                    ));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    fn hole_at(root: u64) -> (Outcome, Option<[u8; PAYLOAD]>) {
        let (terminal, violation, _) = ran_at("i3-put-hole", root);
        let Terminal::Complete { outcome, .. } = terminal else {
            panic!("{root}: {terminal:?}");
        };
        (outcome, violation)
    }

    /// History `name` under `root` replays to an equal digest and passes
    /// with no violation; the replay runs first, so a failing run is
    /// replayed too.
    fn passes_at(name: &str, root: u64) {
        let (terminal, violation, bytes) = ran_at(name, root);
        assert_eq!(
            replay(&bytes).expect("a replay").0,
            Replayed::Reproduced,
            "{name} at {root}"
        );
        assert!(
            matches!(
                terminal,
                Terminal::Complete {
                    outcome: Outcome::Pass,
                    ..
                }
            ) && violation.is_none(),
            "{name} at {root}: {terminal:?} {violation:?}"
        );
    }

    /// Roots 1, 2 and 3 of the upload judged at its deadline with every hold
    /// in place, and of the same upload released before its deadline: each
    /// run records no failure.
    /// A run that a limit stops before its script ends records none either,
    /// so each run must also end complete with a pass and replay to an
    /// equal digest.
    #[test]
    fn the_pinned_roots_of_both_histories_record_no_failure() {
        use super::super::tests::first_failure;
        for name in ["i1-put-kept", "i1-put-released"] {
            for root in [1, 2, 3] {
                assert_eq!(first_failure(name, root), None, "{name} under root {root}");
                passes_at(name, root);
            }
        }
    }

    /// The expiry sweep one tick below a version's deadline keeps the
    /// version, and the sweep at the deadline removes it, under each
    /// sampled root.
    #[test]
    fn the_expiry_sweep_keeps_a_version_below_its_deadline_second() {
        for name in ["i1-sweep-below-deadline", "i1-sweep-at-deadline"] {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                passes_at(name, root);
            }
        }
    }

    /// Under each sampled root an expiry sweep in a turn after the hold,
    /// whose sample is one tick, or two whole seconds, below the published
    /// version's deadline, removes nothing and leaves the key bound to it,
    /// and a sweep at the deadline unbinds it: each run ends as its history
    /// declares, complete with a pass, and replays to an equal digest.
    #[test]
    fn a_sweep_below_the_deadline_removes_nothing() {
        use super::super::tests::ends_as_declared_at;
        for name in ["i1-sweep-below", "i1-sweep-seconds-below"] {
            let history = SWEEPS_BELOW_A_DEADLINE
                .iter()
                .find(|history| history.name == name)
                .expect(name);
            for root in [1, 250, 500] {
                ends_as_declared_at(history, root);
            }
        }
    }

    fn violates_at(name: &str, root: u64, rule: &Failure) {
        let (terminal, violation, bytes) = ran_at(name, root);
        assert_eq!(
            replay(&bytes).expect("a replay").0,
            Replayed::Reproduced,
            "{name} at {root}"
        );
        assert!(
            matches!(
                terminal,
                Terminal::Complete {
                    outcome: Outcome::Violation,
                    ..
                }
            ) && violation == Some(failure_code(rule)),
            "{name} at {root}: {terminal:?} {violation:?}"
        );
    }

    /// A local fill whose first write submit unwinds is aborted without
    /// unwinding again, under each sampled root: the storage abandons the extent in
    /// place instead of returning it with its right still counted.
    #[test]
    fn an_unwound_first_submit_leaves_the_fill_abortable() {
        for name in ["i6-fill-unwound-submit", "i6-fill-submitted"] {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                passes_at(name, root);
            }
        }
    }

    /// The resident reads exactly after an insert under another key and
    /// with nothing bound under that key, under each sampled root.
    #[test]
    fn a_resident_reads_exactly_after_an_insert_under_another_key() {
        for name in ["i11-resident-read-after-insert", "i11-resident-read-alone"] {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                passes_at(name, root);
            }
        }
    }

    /// A published upload still reads `Published` after its session is
    /// replaced and within one session, under each sampled root.
    #[test]
    fn a_published_upload_keeps_its_outcome_across_a_fresh_session() {
        for name in [
            "i14-known-result-across-fresh-session",
            "i14-known-result-in-one-session",
        ] {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                passes_at(name, root);
            }
        }
    }

    /// A PUT CANCEL that carries a live upload's wire identity and another
    /// key ends no request of the peer, and the upload publishes, under
    /// each sampled root.
    #[test]
    fn a_put_cancel_naming_another_key_leaves_the_upload_live() {
        for name in [
            "i15-put-cancel-naming-another-key",
            "i15-put-nothing-injected",
        ] {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                passes_at(name, root);
            }
        }
    }

    #[test]
    fn a_put_cancel_naming_the_upload_s_key_fails_the_active_request_check_under_pinned_roots() {
        let rule = Failure::Violation(
            Obligation::History,
            rule!("the rows of one attempt name two keys"),
        );
        for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
            violates_at("i15-put-cancel-ended-the-upload", root, &rule);
        }
    }

    /// The steps of `i15-put-cancel-naming-another-key` with nothing
    /// injected: the owner sends no answer for the `answered` step to read.
    const I15_UNANSWERED: [super::Step; 9] = super::replaced(
        super::I15_OTHER_KEY,
        "inject",
        super::step("hold", super::i15_authorized, super::i15_hold),
    );

    /// A wait for the owner's answer that receives none ends the run
    /// unsuccessful under the answer's premise. The PUT ERROR the owner
    /// sends at the upload's deadline is no answer to an injected frame.
    #[test]
    fn a_wait_the_owner_never_answers_ends_unsuccessful_under_its_premise() {
        assert_eq!(
            first_failure_under("i15-put-cancel-naming-another-key", &I15_UNANSWERED),
            Some(Failure::Unsuccessful(
                "the owner answered the injected CANCEL"
            ))
        );
    }

    /// An answer on a fresh wire identity settles it: under each sampled root, a
    /// refused BEGIN, a CANCEL answered unknown ahead of its BEGIN, and a
    /// refused GET leave no admitted request on their rows once the client
    /// settled, with the answers delayed behind the client's retransmissions.
    #[test]
    fn an_answer_on_a_fresh_identity_leaves_no_admitted_request() {
        for name in [
            "i7-begin-refused-readmitted",
            "i7-begin-refused-prompt",
            "i7-cancel-overtakes-begin",
            "i7-begin-ahead-of-cancel",
            "i7-get-refused-readmitted",
            "i7-get-refused-prompt",
        ] {
            for root in [7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                passes_at(name, root);
            }
        }
    }

    /// A PUT BEGIN that arrives after its upload ended starts no second
    /// fill, under each sampled root: with the first BEGIN delayed past the
    /// upload's publication and with it delivered promptly, the owner began
    /// one fill and binds no request at the upload's wire slot. The
    /// judgment run while the upload is live ends in its violation under
    /// each of those roots and replays to an equal digest.
    #[test]
    fn a_put_begin_after_its_upload_ended_starts_no_second_fill() {
        let roots = [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305];
        for name in [
            "i12-put-begin-after-its-upload-ended",
            "i12-put-begin-delivered-once",
        ] {
            for root in roots {
                passes_at(name, root);
            }
        }
        let rule = Failure::Violation(Obligation::History, rule!(super::FILLED_AFTER_AUTHORITY));
        for root in roots {
            violates_at("i12-put-judged-live", root, &rule);
        }
    }

    /// A GET on the wire slot of an upload the owner ended is admitted on
    /// the peer's share alone, under each sampled root: with the ended upload's
    /// write still outstanding and after it drained, the GET reads the
    /// resident version exactly.
    #[test]
    fn a_get_on_an_ended_uploads_wire_slot_is_admitted() {
        for name in [
            "i8-get-after-upload-drained",
            "i8-get-on-draining-upload-slot",
        ] {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                passes_at(name, root);
            }
        }
    }

    /// A PUT ACK of base 1 that arrives behind the complete receipt leaves
    /// the client's receipt base and grant where they were, under three
    /// pinned roots, and so does the same ACK in order.
    #[test]
    fn a_late_put_ack_never_lowers_the_clients_receipt() {
        for name in ["i3-put-ack-late", "i3-put-ack-in-order"] {
            for root in [1, 250, 500] {
                passes_at(name, root);
            }
        }
    }

    /// An upload that went `Unknown` behind a delayed RESULT stays `Unknown`
    /// until that RESULT is accepted, under each sampled root, and an
    /// upload with no delay publishes on its first RESULT. The judgment
    /// handed `Published` before a RESULT is accepted, and the judgment
    /// handed `Failed` before any settling reply, each end in the violation
    /// under each of those roots and replay to an equal digest.
    #[test]
    fn an_unknown_upload_stays_unknown_until_its_result_is_accepted() {
        for name in ["i3-put-unknown-until-result", "i3-put-first-result"] {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                passes_at(name, root);
            }
        }
        let rule = Failure::Violation(
            Obligation::History,
            rule!("an upload resolved its unknown outcome before its RESULT was received"),
        );
        for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
            violates_at("i3-put-unknown-until-result-early", root, &rule);
            violates_at("i3-put-unknown-until-result-failed", root, &rule);
        }
    }

    fn failed_after_an_error(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        let planted = Some(super::UploadOutcome::Failed(super::Status::DeviceError));
        super::until_result_judge(world, planted, 1)
    }

    fn published_after_an_error(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        super::until_result_judge(world, Some(super::UploadOutcome::Published), 1)
    }

    const FAILED_AFTER_AN_ERROR: [super::Step; 8] = super::replaced(
        super::I3_PUT_UNTIL_RESULT,
        "resolved",
        super::step(
            "resolved-after-error",
            super::went_unknown,
            failed_after_an_error,
        ),
    );

    const PUBLISHED_AFTER_AN_ERROR: [super::Step; 8] = super::replaced(
        super::I3_PUT_UNTIL_RESULT,
        "resolved",
        super::step(
            "resolved-after-error",
            super::went_unknown,
            published_after_an_error,
        ),
    );

    /// A PUT ERROR settles an `Unknown` upload `Failed` with no RESULT, so
    /// the judgment handed `Failed` and one PUT ERROR the owner sent raises
    /// no violation: the run ends unsuccessful under the judgment's
    /// witness. Only a RESULT publishes, so the judgment handed `Published`
    /// and one PUT ERROR still fails through the rule.
    #[test]
    fn a_sent_put_error_excuses_a_failed_end_and_no_published_one() {
        let control = "i3-put-unknown-until-result-failed";
        assert_eq!(
            first_failure_under(control, &FAILED_AFTER_AN_ERROR),
            Some(Failure::Unsuccessful(
                "a later matching RESULT resolved the unknown outcome"
            ))
        );
        assert_eq!(
            first_failure_under(control, &PUBLISHED_AFTER_AN_ERROR),
            declared(control)
        );
    }

    /// The control that judges the late ACK against a receipt one base
    /// above the one read, and the control that judges the decided upload
    /// against such a receipt after the late ACK's check passed, each end
    /// in the rule's violation under the three roots the passing histories
    /// are pinned to and replay to an equal digest.
    #[test]
    fn a_receipt_judged_one_base_below_violates_at_the_late_ack_and_at_the_result() {
        let rule = Failure::Violation(
            Obligation::Resources,
            rule!("the attempt's receipt base or grant regressed"),
        );
        for name in [
            "i3-put-ack-judged-regressed",
            "i3-put-ack-result-judged-regressed",
        ] {
            for root in [1, 250, 500] {
                violates_at(name, root, &rule);
            }
        }
    }

    /// The control that judges the late ACK against a receipt one grant
    /// above the one read, with the base as read, ends in the rule's
    /// violation under the three roots the passing histories are pinned to
    /// and replays to an equal digest. Only the grant clause of the
    /// comparison fails it: the client's base equals the base judged
    /// against.
    #[test]
    fn i3_put_ack_judged_grant_regressed_violates_under_the_pinned_roots() {
        let rule = Failure::Violation(
            Obligation::Resources,
            rule!("the attempt's receipt base or grant regressed"),
        );
        for root in [1, 250, 500] {
            violates_at("i3-put-ack-judged-grant-regressed", root, &rule);
        }
    }

    /// The owner turn after a turn that unwound in an upload's write submit
    /// returns, under each sampled root, and so does the turn after a write
    /// that submitted.
    #[test]
    fn a_turn_after_an_unwound_upload_write_returns() {
        for name in [
            "i10-turn-after-submitted-upload-write",
            "i10-turn-after-unwound-upload-write",
        ] {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                passes_at(name, root);
            }
        }
    }

    /// Every ready upload's held count equals its lane ring's entries at
    /// the read between the take turn and the owner's next turn and at the
    /// read after it, under each sampled root: with the take turn's write
    /// submit unwinding and with the write submitted. For those roots, each
    /// control whose read reports a held fragment its ring lacks fails
    /// through the rule.
    #[test]
    fn a_ready_upload_s_held_count_equals_its_lane_ring_at_each_read() {
        let roots = [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305];
        for name in [
            "i10-held-count-read-after-submitted-take",
            "i10-held-count-read-after-unwound-take",
        ] {
            for root in roots {
                passes_at(name, root);
            }
        }
        let rule = Failure::Violation(
            Obligation::Contain,
            rule!("an upload's held count left its lane ring's entries"),
        );
        for name in [
            "i10-read-between-turns-differs",
            "i10-read-after-next-turn-differs",
        ] {
            for root in roots {
                violates_at(name, root, &rule);
            }
        }
    }

    /// Each reading history activates Contain through the mark of its two
    /// agreeing reads alone: without that mark its witnesses, the premise
    /// that the turn between the reads returned among them, activate no
    /// Contain check.
    #[test]
    fn a_reading_history_activates_contain_through_its_judged_mark_alone() {
        for name in [
            "i10-held-count-read-after-submitted-take",
            "i10-held-count-read-after-unwound-take",
        ] {
            let history = INCIDENTS.iter().find(|i| i.name == name).expect(name);
            let premises: Vec<&'static str> = history
                .witnesses
                .iter()
                .copied()
                .filter(|&witness| witness != super::I10_HELD_COUNT_READ)
                .collect();
            assert_eq!(premises.len() + 1, history.witnesses.len(), "{name}");
            assert!(premises.contains(&super::I10_READING_RETURNED), "{name}");
            assert!(
                !super::super::activated(&premises).contains(&Obligation::Contain),
                "{name}"
            );
        }
    }

    /// The record the owner publishes for an upload holds the metadata and
    /// payload lengths its PREPARE named, under each sampled root: with 32
    /// bytes of metadata prepared and with none.
    #[test]
    fn a_published_upload_s_record_holds_the_lengths_its_prepare_named() {
        for name in ["i13-put-with-metadata", "i13-put-without-metadata"] {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                passes_at(name, root);
            }
        }
    }

    /// A written fill published while the storage's clock gives no sample is
    /// refused and a later GET reads the incumbent, under each sampled root;
    /// under the turn's sample the same fill publishes and is read back.
    /// For those roots, the control returns a lease when the step requires
    /// a refusal.
    #[test]
    fn a_publication_without_a_clock_sample_is_refused_and_publishes_nothing() {
        let roots = [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305];
        for name in [
            "i16-publish-with-clock-sample",
            "i16-publish-without-clock-sample",
        ] {
            for root in roots {
                passes_at(name, root);
            }
        }
        let rule = Failure::Violation(
            Obligation::History,
            rule!("a publication acknowledged without a clock sample"),
        );
        for root in roots {
            violates_at("i16-publish-judged-unsampled", root, &rule);
        }
    }

    /// A PUT PREPARE that names another manifest than its published upload
    /// is refused and no frame behind the refusal replays the attempt, under
    /// each sampled root; the upload's own PREPARE draws its RESULT again.
    /// For those roots, each control judges that RESULT as the answer to a
    /// changed PREPARE and ends in the rule.
    #[test]
    fn a_changed_prepare_is_refused_and_the_unchanged_one_replays_the_result() {
        let roots = [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305];
        for name in [
            "i33-put-changed-prepare-refused",
            "i33-put-unchanged-prepare-replayed",
        ] {
            for root in roots {
                passes_at(name, root);
            }
        }
        let rule = Failure::Violation(
            Obligation::History,
            rule!("a changed retry replayed the attempt"),
        );
        for name in [
            "i33-put-unchanged-judged-changed",
            "i33-put-unchanged-retired-as-changed",
        ] {
            for root in roots {
                violates_at(name, root, &rule);
            }
        }
    }

    /// The `put-prepare` step of the I33 histories with no PREPARE sent.
    fn i33_nothing_prepared(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        world.history.marks.len() as u64
    }

    /// The injecting step of the I33 histories with nothing injected: the
    /// link's rules are set anew and the wait for an answer begins, and the
    /// owner receives no frame to answer.
    fn i33_nothing_injected(world: &mut super::Mixed<'_, '_, '_>, now: u64) -> u64 {
        super::set_rules(world, Vec::new());
        world.history.since = now;
        world.history.marks.len() as u64
    }

    const I33_UNPREPARED: [super::Step; 10] = super::replaced(
        super::I33_CHANGED_RETRY,
        "put-prepare",
        super::step("no-prepare", super::always, i33_nothing_prepared),
    );

    const I33_UNANSWERED: [super::Step; 10] = super::replaced(
        super::I33_CHANGED_RETRY,
        "changed-prepare",
        super::step("hold", super::i33_quiet, i33_nothing_injected),
    );

    /// A wait for the upload's PREPARE that none ends is bounded: the
    /// `learn` step ends the run unsuccessful under the PREPARE's premise.
    #[test]
    fn a_prepare_the_link_never_holds_ends_unsuccessful_under_its_premise() {
        assert_eq!(
            first_failure_under("i33-put-changed-prepare-refused", &I33_UNPREPARED),
            Some(Failure::Unsuccessful(super::I33_LEARNED))
        );
    }

    /// A wait for the owner's answer that none ends is bounded: the
    /// `answered` step ends the run unsuccessful under the answer's premise.
    #[test]
    fn an_injection_the_owner_never_answers_ends_unsuccessful_under_its_premise() {
        assert_eq!(
            first_failure_under("i33-put-changed-prepare-refused", &I33_UNANSWERED),
            Some(Failure::Unsuccessful(super::I33_ANSWER_READ))
        );
    }

    /// The injecting step of `i33-put-changed-prepare-refused`, after which
    /// the PREPARE the answer is read against names key 2.
    fn i33_injected_under_another_key(world: &mut super::Mixed<'_, '_, '_>, now: u64) -> u64 {
        let marked = super::i33_inject_changed(world, now);
        let prepare = world
            .history
            .learned
            .as_mut()
            .expect("the PREPARE's header");
        prepare.key = super::key(2);
        marked
    }

    /// The injecting step of `i33-put-changed-prepare-refused` with the
    /// upload's own PREPARE injected behind the changed one in the same
    /// turn, under the next sequence, so the owner queues its refusal and
    /// the RESULT again in one poll.
    fn i33_changed_then_unchanged(world: &mut super::Mixed<'_, '_, '_>, now: u64) -> u64 {
        let marked = super::i33_inject_changed(world, now);
        let learned = world.history.learned.expect("the PREPARE's header");
        let again = crate::net::frame::Header {
            sequence: learned.sequence + super::I33_SEQUENCE_JUMP + 1,
            ..learned
        };
        world.scene.inject(super::CLIENT, &again);
        world.scene.clients[super::CLIENT]
            .sessions_mut()
            .set_send(super::PeerId(0), again.sequence + 1);
        marked
    }

    const I33_ANSWER_OF_ANOTHER_KEY: [super::Step; 10] = super::replaced(
        super::I33_CHANGED_RETRY,
        "changed-prepare",
        super::step(
            "changed-prepare-another-key",
            super::i33_quiet,
            i33_injected_under_another_key,
        ),
    );

    const I33_REPLAY_IN_ONE_POLL: [super::Step; 10] = super::replaced(
        super::I33_CHANGED_RETRY,
        "changed-prepare",
        super::step(
            "changed-then-unchanged",
            super::i33_quiet,
            i33_changed_then_unchanged,
        ),
    );

    /// A refusal counts as the owner's answer only under the PREPARE's key:
    /// read against a PREPARE of another key, the owner's PUT ERROR is no
    /// answer and the run ends unsuccessful under the answer's premise.
    #[test]
    fn a_refusal_under_another_key_is_not_the_owner_s_answer() {
        assert_eq!(
            first_failure_under(
                "i33-put-changed-prepare-refused",
                &I33_ANSWER_OF_ANOTHER_KEY
            ),
            Some(Failure::Unsuccessful(super::I33_ANSWER_READ))
        );
    }

    /// A RESULT the owner queues behind its refusal in one poll fails
    /// through the rule: the changed retry's steps with the upload's own
    /// PREPARE injected behind the changed one end in the violation, not
    /// unsuccessful under the answer's premise.
    #[test]
    fn a_result_queued_behind_the_refusal_in_one_poll_fails_through_the_rule() {
        assert_eq!(
            first_failure_under("i33-put-changed-prepare-refused", &I33_REPLAY_IN_ONE_POLL),
            Some(Failure::Violation(
                Obligation::History,
                rule!("a changed retry replayed the attempt")
            ))
        );
    }

    /// The `answered` step of `i33-put-unchanged-prepare-replayed` with the
    /// learned PREPARE renamed to the next fill serial before the answer is
    /// read.
    fn replayed_under_another_serial(world: &mut super::Mixed<'_, '_, '_>, now: u64) -> u64 {
        let prepare = world
            .history
            .learned
            .as_mut()
            .expect("the PREPARE's header");
        prepare.allocation += 1;
        super::i33_replayed(world, now)
    }

    /// That step with the learned PREPARE naming a body one byte longer.
    fn replayed_of_another_manifest(world: &mut super::Mixed<'_, '_, '_>, now: u64) -> u64 {
        let prepare = world.history.learned.expect("the PREPARE's header");
        world.history.learned = Some(super::i33_longer(prepare));
        super::i33_replayed(world, now)
    }

    const I33_ANOTHER_SERIAL: [super::Step; 10] = super::replaced(
        super::I33_UNCHANGED_RETRY,
        "answered",
        super::step(
            "answered-another-serial",
            super::i33_answered,
            replayed_under_another_serial,
        ),
    );

    const I33_ANOTHER_MANIFEST: [super::Step; 10] = super::replaced(
        super::I33_UNCHANGED_RETRY,
        "answered",
        super::step(
            "answered-another-manifest",
            super::i33_answered,
            replayed_of_another_manifest,
        ),
    );

    /// A PUT RESULT counts as the RESULT again only under the PREPARE's
    /// serial and manifest: read against a PREPARE of another fill serial,
    /// or of another body length, the owner's RESULT ends the run
    /// unsuccessful under the reading's name.
    #[test]
    fn a_result_of_another_serial_or_manifest_is_not_the_result_again() {
        for script in [&I33_ANOTHER_SERIAL, &I33_ANOTHER_MANIFEST] {
            assert_eq!(
                first_failure_under("i33-put-unchanged-prepare-replayed", script),
                Some(Failure::Unsuccessful(super::I33_AGAIN))
            );
        }
    }

    /// The owner's close returns on a device set to prove its stop, under
    /// each sampled root: after an upload's write submit unwound, where the
    /// device proves its stop to the close, and after a write that
    /// submitted, where the close finds every command returned.
    #[test]
    fn a_close_on_a_proven_stop_returns_after_an_unwound_upload_write() {
        for name in [
            "i10-proven-stop-close-submitted",
            "i10-proven-stop-close-unwound",
        ] {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                passes_at(name, root);
            }
        }
    }

    /// A GET refused on a wire slot a cancelled GET still binds is never
    /// admitted, under each sampled root: with the one ERROR lost and the
    /// slot then freed, the owner drops the client's retransmissions and
    /// the client ends at its deadline; with the ERROR delivered, the
    /// client ends with the refusal.
    #[test]
    fn a_get_refused_on_a_bound_slot_is_never_admitted_after_the_slot_frees() {
        for name in [
            "i9-busy-refusal-delivered",
            "i9-lost-busy-refusal-unanswered",
        ] {
            for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                passes_at(name, root);
            }
        }
    }

    #[test]
    fn a_setup_get_the_owner_admits_late_is_not_counted_as_the_refused_get() {
        passes_at("i9-busy-refusal-delivered", 1899);
    }

    #[test]
    fn a_lost_fragment_released_after_its_receipt_passes() {
        assert_eq!(hole_at(2_946_512_557_381_983_801), (Outcome::Pass, None));
    }

    #[test]
    fn a_lost_fragment_first_seen_held_after_its_receipt_passes() {
        assert_eq!(hole_at(8_865_281_517_519_135_030), (Outcome::Pass, None));
    }

    /// The listed `i3-put-hole`, declared with the ending of a run in which no
    /// turn saw the lost fragment's source held: unsuccessful under the
    /// premise of the custody judgment.
    fn unseen_hole() -> super::History {
        let listed = INCIDENTS
            .iter()
            .find(|history| history.name == "i3-put-hole")
            .expect("a listed history");
        super::History {
            expect: Expect::Unsuccessful(super::LOST_SOURCE_SEEN),
            ..*listed
        }
    }

    /// Under this root the first `lost-held` turn follows the release of the
    /// lost fragment's source. The run ends unsuccessful under the premise
    /// that a turn saw the source held, with an empty violation record, and
    /// replays to an equal digest.
    #[test]
    fn a_lost_fragment_never_seen_held_leaves_its_custody_unwitnessed() {
        use super::super::tests::ends_as_declared_at;
        ends_as_declared_at(&unseen_hole(), 2_079_899_249_879_653_367);
    }

    /// Under roots 193, 274, 344 and 464, the four of roots 1 to 500 with
    /// this ending, the upload's receipt covers the lost fragment and the
    /// client then frees its source before `lost-held` has its first turn, so
    /// that turn finds the source free. Three of the four are pinned. Each run
    /// ends unsuccessful under the premise that a turn saw the source held,
    /// with an empty violation record, and replays to an equal digest. A step
    /// that credited the witness unseen would pass these runs, one that judged
    /// the unseen source as released early would end them in a violation, and
    /// one that left them to end under the custody witness or another text
    /// would record that text.
    #[test]
    fn a_lost_fragment_freed_before_its_first_custody_turn_ends_unsuccessful_under_the_premise() {
        use super::super::tests::ends_as_declared_at;
        let unseen = unseen_hole();
        for root in [193, 274, 464] {
            ends_as_declared_at(&unseen, root);
        }
    }

    /// `i3-put-hole` with its qualified read judged against a version the
    /// upload's outcome does not allow.
    const I3_HOLE_READ_OTHER: [super::Step; 16] = super::replaced(
        super::I3_PUT_HOLE,
        "qualified-read",
        super::step(
            "qualified-read-other",
            super::fresh_decided,
            super::exact_against_other,
        ),
    );

    /// The premise that a turn saw the lost fragment's source held is
    /// recorded behind the history's other judgments. Under a root whose
    /// first `lost-held` turn follows the release, a qualified read judged
    /// against another version ends the run in that judgment's violation; a
    /// premise recorded at `lost-held` would end it unsuccessful before the
    /// read ran.
    #[test]
    fn a_later_judgment_s_violation_is_recorded_ahead_of_the_unseen_hold() {
        for root in [193, 2_079_899_249_879_653_367] {
            assert_eq!(
                ended_under_at("i3-put-hole", &I3_HOLE_READ_OTHER, root).1,
                Some(Failure::Violation(
                    Obligation::Bytes,
                    rule!("a GET disagreed with the upload's judged outcome"),
                )),
                "{root}"
            );
        }
    }

    /// A cancelled upload's supplied fragments reach the owner and are
    /// validated into no fill once the client knows the result, under each
    /// sampled root: with every PUT DATA frame delayed past the result and
    /// with none delayed. For those roots, the judgment run on a count noted
    /// while the upload is live ends in its violation: the owner validated
    /// the delayed fragments before the wait ended.
    #[test]
    fn a_cancelled_upload_s_data_after_its_known_result_is_not_validated() {
        let roots = [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305];
        for name in [
            "i17-put-cancelled-data-late",
            "i17-put-cancelled-data-prompt",
        ] {
            for root in roots {
                passes_at(name, root);
            }
        }
        let rule = Failure::Violation(
            Obligation::History,
            rule!("attempt activity after a known result"),
        );
        for root in roots {
            violates_at("i17-put-judged-live", root, &rule);
        }
    }

    /// The delayed history's steps over a link that delays nothing: the
    /// prompt history's `arm` and `cancel` in place of its own, so the owner
    /// validates the supplied fragments before the client knows the result.
    const I17_LATE_UNDELAYED: [super::Step; 13] = super::replaced(
        super::replaced(
            super::I17_PUT_DELAYED,
            "arm",
            super::step("arm", super::always, super::i17_tap_only),
        ),
        "cancel",
        super::step("cancel", super::i17_both_taken, super::i17_cancel_prompt),
    );

    /// A delayed history whose DATA the owner validated before the client
    /// knew the result ends unsuccessful under the premise that separates it
    /// from its prompt sibling.
    #[test]
    fn a_delayed_history_validated_before_its_result_ends_unsuccessful_under_its_premise() {
        assert_eq!(
            first_failure_under("i17-put-cancelled-data-late", &I17_LATE_UNDELAYED),
            Some(Failure::Unsuccessful(
                "the owner validated no fragment before the known result"
            ))
        );
    }

    /// Supplies I17's fragments with every transmit reference withheld from
    /// then on, so the device never returns the slots the upload's DATA
    /// holds.
    fn i17_supply_nic_held(world: &mut super::Mixed<'_, '_, '_>, now: u64) -> u64 {
        world.history.hold_nic = true;
        super::i17_supply(world, now)
    }

    const I17_NIC_HELD: [super::Step; 13] = super::replaced(
        super::I17_PUT_PROMPT,
        "put-supply",
        super::step("put-supply", super::always, i17_supply_nic_held),
    );

    /// A cancelled upload whose slots the device still holds cannot retire:
    /// the run ends unsuccessful under the retirement's premise and marks no
    /// retirement.
    #[test]
    fn a_cancelled_upload_the_device_still_holds_ends_unsuccessful_under_its_retirement() {
        assert_eq!(
            first_failure_under("i17-put-cancelled-data-prompt", &I17_NIC_HELD),
            Some(Failure::Unsuccessful(super::I17_RETIRED))
        );
    }

    /// I17's result step judging `Published` in place of the client's own
    /// outcome, `Failed(Cancelled)`: the owner's answer to the PUT CANCEL.
    fn i17_result_noted_published(world: &mut super::Mixed<'_, '_, '_>, now: u64) -> u64 {
        super::i17_judge_result(world, Some(super::UploadOutcome::Published), now, false)
    }

    /// I17's result step judging `Failed` under a status the owner did not
    /// answer the PUT CANCEL with.
    fn i17_result_noted_another_status(world: &mut super::Mixed<'_, '_, '_>, now: u64) -> u64 {
        let failed = super::UploadOutcome::Failed(super::Status::DeviceError);
        super::i17_judge_result(world, Some(failed), now, false)
    }

    const I17_NOTED_PUBLISHED: [super::Step; 13] = super::replaced(
        super::I17_PUT_PROMPT,
        "result",
        super::step(
            "result",
            super::i17_result_known_or_late,
            i17_result_noted_published,
        ),
    );

    const I17_NOTED_ANOTHER_STATUS: [super::Step; 13] = super::replaced(
        super::I17_PUT_PROMPT,
        "result",
        super::step(
            "result",
            super::i17_result_known_or_late,
            i17_result_noted_another_status,
        ),
    );

    /// History `i17-put-cancelled-data-prompt` run with `script` under each
    /// sampled root ends in the regressed-outcome violation.
    fn ends_regressed_at_each_root(script: &'static [super::Step]) {
        for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
            assert_eq!(
                ended_under_at("i17-put-cancelled-data-prompt", script, root).1,
                Some(Failure::Violation(
                    Obligation::History,
                    rule!("a known upload outcome regressed"),
                )),
                "{root}"
            );
        }
    }

    /// The retirement compares the client's outcome with the result the
    /// history noted: a noted `Published` beside the client's own
    /// `Failed(Cancelled)` ends the run in the regressed-outcome violation.
    #[test]
    fn a_noted_publication_the_client_does_not_hold_at_retirement_fails_as_regressed() {
        ends_regressed_at_each_root(&I17_NOTED_PUBLISHED);
    }

    /// The retirement compares the whole outcome, its status included: a
    /// noted `Failed(DeviceError)` beside the client's own
    /// `Failed(Cancelled)` ends the run in the regressed-outcome violation.
    #[test]
    fn a_noted_failure_under_another_status_at_retirement_fails_as_regressed() {
        ends_regressed_at_each_root(&I17_NOTED_ANOTHER_STATUS);
    }

    /// I17's retirement judging `Published` in place of the client's own
    /// outcome.
    fn i17_retired_as_published(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        let id = world.history.put.expect("a PUT");
        let retired = world.scene.clients[0].retire(id);
        super::i17_judge_retired(world, Some(super::UploadOutcome::Published), retired)
    }

    const I17_PUBLISHED_THROUGHOUT: [super::Step; 13] = super::replaced(
        I17_NOTED_PUBLISHED,
        "retire",
        super::step("retire", super::always, i17_retired_as_published),
    );

    /// An upload that retires `Published` admits the uploaded object alone
    /// to the read that follows, under each sampled root: with `Published`
    /// judged at the result and at the retirement, the read of the
    /// predecessor, which the owner still serves since the upload never
    /// published, ends the run in the Bytes violation.
    #[test]
    fn an_upload_retired_as_published_admits_only_the_uploaded_object_to_the_read() {
        for root in [3, 7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
            assert_eq!(
                ended_under_at(
                    "i17-put-cancelled-data-prompt",
                    &I17_PUBLISHED_THROUGHOUT,
                    root
                )
                .1,
                Some(Failure::Violation(
                    Obligation::Bytes,
                    rule!("a GET disagreed with the upload's judged outcome"),
                )),
                "{root}"
            );
        }
    }

    #[test]
    fn a_healed_share_admits_a_get_on_the_reused_wire_slot() {
        let results: Vec<_> = [
            16_710_703_373_766_321_148,
            12_409_440_846_135_954_690,
            7_783_306_599_864_612_271,
        ]
        .into_iter()
        .map(|seed| {
            let mut manifest = manifest("i4-get-share").with("actors", 16);
            manifest.root = seed;
            let closed = traced(admit(&manifest).expect("admitted"), Vec::new());
            let loaded =
                load(&closed.sink, manifest.capacity().records()).expect("a loadable bundle");
            (seed, loaded.terminal, loaded.violation)
        })
        .collect();
        assert!(
            results.iter().all(|(_, terminal, violation)| {
                matches!(
                    terminal,
                    Terminal::Complete {
                        outcome: Outcome::Pass,
                        ..
                    }
                ) && violation.is_none()
            }),
            "{results:?}"
        );
    }

    /// The incident histories of `INCIDENTS` and of the arrays that stand
    /// beside it.
    fn incidents() -> impl Iterator<Item = &'static super::History> {
        INCIDENTS
            .iter()
            .chain(RESENT_FRAGMENTS.iter())
            .chain(PROVEN_STOP_CLOSES.iter())
            .chain(ACKS_AFTER_A_LATER_ONE.iter())
            .chain(CONSUMED_FRAGMENTS_RESENT.iter())
            .chain(DEADLINE_HELD_SOURCES.iter())
            .chain(SOURCES_PAST_A_LOST_SEND.iter())
            .chain(SWEEPS_BELOW_A_DEADLINE.iter())
            .chain(ACKS_WITHIN_THE_MANIFEST.iter())
            .chain(RETRIED_PREPARES.iter())
            .chain(RETENTION_UNDER_A_STALLED_RECEIPT.iter())
    }

    /// The passing histories of those arrays.
    fn passing() -> impl Iterator<Item = &'static super::History> {
        incidents().filter(|i| i.expect == Expect::Pass)
    }

    #[test]
    fn every_passing_incident_passes_and_replays_equal() {
        for incident in passing() {
            let (outcome, violation, bytes) = ran(incident.name);
            assert_eq!(outcome, Outcome::Pass, "{}: {violation:?}", incident.name);
            assert_eq!(
                replay(&bytes).expect("a replay").0,
                Replayed::Reproduced,
                "{}",
                incident.name
            );
        }
    }

    #[test]
    fn every_passing_incident_activates_the_obligations_it_declares() {
        for incident in passing() {
            let activated = super::super::activated(incident.witnesses);
            for obligation in incident.obligations {
                let activated = activated.contains(obligation);
                assert!(
                    activated,
                    "{}: {obligation:?} has no witnessed check",
                    incident.name
                );
            }
        }
    }

    /// Under each sampled root a retry's second send of a held fragment,
    /// carried while the middle fragment is still lost, raises no ACK's
    /// receipt base past the fragments the link carried, and the same
    /// upload with the hole filled by the mask's resend passes as well.
    /// The histories show nothing for the grant: for this three-fragment
    /// object its bound is the fragment count, which every PUT ACK that
    /// parses keeps.
    #[test]
    fn a_held_fragment_sent_again_before_a_lost_one_creates_no_credit() {
        for name in ["i3-put-duplicate-resent", "i3-put-duplicate-filled"] {
            for root in [1, 250, 500] {
                passes_at(name, root);
            }
        }
    }

    /// Under each sampled root a displaced session's GET keeps its slot
    /// through the polls in which the owner cancels its held read, and a
    /// replacement that finds the read released finds the device idle and
    /// the old work drained.
    #[test]
    fn a_displaced_get_keeps_its_slot_through_the_polls_that_cancel_its_held_read() {
        for name in ["i2-get-settled", "i2-get-drained-first"] {
            for root in [1, 2, 3] {
                passes_at(name, root);
            }
        }
    }

    /// Under each pinned root the owner compares a resent fragment it
    /// already consumed and retains none again, and the same upload with
    /// each fragment carried once publishes.
    #[test]
    fn a_consumed_fragment_resent_is_validated_once_under_pinned_roots() {
        let passing = CONSUMED_FRAGMENTS_RESENT
            .iter()
            .filter(|i| i.expect == Expect::Pass);
        for incident in passing {
            for root in [1, 2, 3] {
                passes_at(incident.name, root);
            }
        }
    }

    /// Under each sampled root the owner has refused a displaced boot's
    /// frame by the time it fell due, and a displaced boot that stays
    /// silent draws no refusal over the same wait.
    #[test]
    fn a_displaced_boots_frame_is_refused_once_due_and_a_silent_boot_draws_no_refusal() {
        for name in ["i2-get-frame-due", "i2-get-silent"] {
            for root in [1, 2, 3] {
                passes_at(name, root);
            }
        }
    }

    /// The mark of the comparison with the fragment count activates History
    /// by itself, so the histories' declaration does not rest on the exact
    /// read that follows the comparison.
    #[test]
    fn the_ack_comparison_s_mark_activates_history_by_itself() {
        assert!(super::super::activated(&[super::I32_WITHIN]).contains(&Obligation::History));
    }

    /// Both histories of the PUT ACKs within the manifest's count pass and
    /// replay equal under three pinned roots. A run that a limit stops
    /// before its script ends is no pass here.
    #[test]
    fn the_put_acks_stay_within_the_manifest_s_count_at_pinned_roots() {
        for name in [
            "i32-put-whole-fragments-within-their-count",
            "i32-put-short-last-fragment-within-its-count",
        ] {
            for root in [1, 250, 500] {
                passes_at(name, root);
            }
        }
    }

    /// The client supplies every fragment before a turn runs, so it holds
    /// the whole object at once: each history's source bound is its own
    /// object's length.
    #[test]
    fn each_ack_history_s_source_bound_is_its_object_s_length() {
        for (name, len) in [
            (
                "i32-put-whole-fragments-within-their-count",
                super::I32_WHOLE_LEN,
            ),
            (
                "i32-put-short-last-fragment-within-its-count",
                super::I32_SHORT_LEN,
            ),
        ] {
            let history = ACKS_WITHIN_THE_MANIFEST
                .iter()
                .find(|h| h.name == name)
                .expect(name);
            assert_eq!(history.source_bytes as usize, len, "{name}");
        }
    }

    fn cancel_unsupplied(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        let id = world.history.put.expect("a PUT");
        world.scene.clients[0].cancel(id);
        1
    }

    /// An upload cancelled before any DATA is decided with no receipt of
    /// its fragments, so the premise `I32_RECEIPT` stays unformed and the
    /// run reports `Failure::Unsuccessful(I32_RECEIPT)`; it does not wait
    /// for the receipt until a limit stops it.
    #[test]
    fn an_upload_decided_without_its_receipt_ends_unsuccessful_under_the_premise() {
        const CANCELLED: [super::Step; 9] = super::replaced(
            super::I32_WHOLE,
            "put-supply",
            super::step("put-cancel", super::always, cancel_unsupplied),
        );
        assert_eq!(
            ended_under("i32-put-whole-fragments-within-their-count", &CANCELLED),
            (End::Done, Some(Failure::Unsuccessful(super::I32_RECEIPT)))
        );
    }

    /// The incident family's obligation record lists the rule of each
    /// control of `ACKS_WITHIN_THE_MANIFEST` under the family's control
    /// test, so the record names what those controls distinguish.
    #[test]
    fn the_family_record_lists_the_rule_of_each_ack_control() {
        let listed = record_controls(
            &OBLIGATIONS,
            "incident-histories-hold-their-witnesses-and-replay",
        );
        let test = concat!(
            "net::world_tests::histories::incidents::tests::",
            "every_incident_control_fails_through_its_named_check"
        );
        let mut controls = 0;
        for control in &ACKS_WITHIN_THE_MANIFEST {
            let Expect::Violation(_, rule) = control.expect else {
                continue;
            };
            controls += 1;
            assert!(listed.contains(&(test, rule)), "{}: {rule}", control.name);
        }
        assert_eq!(controls, 4);
    }

    /// Each control of an array that stands apart from `INCIDENTS` ends in
    /// its violation and replays equal under three pinned roots.
    #[test]
    fn each_control_apart_from_incidents_fails_through_its_check_under_pinned_roots() {
        let apart = CONSUMED_FRAGMENTS_RESENT
            .iter()
            .chain(DEADLINE_HELD_SOURCES.iter())
            .chain(SOURCES_PAST_A_LOST_SEND.iter())
            .chain(SWEEPS_BELOW_A_DEADLINE.iter())
            .chain(ACKS_WITHIN_THE_MANIFEST.iter())
            .chain(RETENTION_UNDER_A_STALLED_RECEIPT.iter());
        let mut controls = 0;
        for control in apart {
            let Expect::Violation(obligation, rule) = control.expect else {
                continue;
            };
            controls += 1;
            for root in [1, 250, 500] {
                violates_at(
                    control.name,
                    root,
                    &Failure::Violation(obligation, cataloged(rule)),
                );
            }
        }
        assert_eq!(controls, 12);
    }

    #[test]
    fn every_incident_control_fails_through_its_named_check() {
        use Obligation::{Bytes, Contain, Custody, History, Progress, Resources};
        let killed = [
            (
                "i1-get-equality",
                History,
                "a GET at its expiry sample served the version",
            ),
            (
                "i1-put-recycled",
                Custody,
                "a deadline recycled sources the device still held",
            ),
            (
                "i1-put-no-effect",
                History,
                "a timed-out upload claimed no effect after its DATA reached the owner",
            ),
            (
                "i1-put-published",
                History,
                "a timed-out upload claimed publication before its RESULT",
            ),
            (
                "i1-sweep-removed",
                History,
                "expiry removed a label before its deadline",
            ),
            (
                "i1-sweep-unbound",
                History,
                "expiry removed a label before its deadline",
            ),
            (
                "i3-get-data-never-resent",
                Bytes,
                "a GET after a lost final frame ended without the object",
            ),
            (
                "i4-space-refused-late",
                Resources,
                "a pressured upload outlived its one deadline",
            ),
            (
                "i5-a-capped-late",
                Resources,
                "a GET past a peer's share outlived its one deadline",
            ),
            (
                "i2-get-accept-old",
                Contain,
                "the owner accepted the displaced session's frames",
            ),
            (
                "i2-get-due-accept-old",
                Contain,
                "the owner accepted the displaced session's frames",
            ),
            (
                "i2-get-freed",
                Custody,
                "a displaced session freed its draining slot while its read was held",
            ),
            (
                "i2-get-same-identity",
                Contain,
                "a retry reused its identity across the replacement",
            ),
            (
                "i2-put-accept-old",
                Contain,
                "the owner accepted the displaced session's frames",
            ),
            (
                "i2-put-freed",
                Custody,
                "a displaced upload released sources the device still held",
            ),
            (
                "i2-put-same-identity",
                Contain,
                "a retry reused its identity across the replacement",
            ),
            (
                "i3-put-receipt-as-success",
                History,
                "an upload claimed publication without a delivered RESULT",
            ),
            (
                "i3-put-duplicate-credit",
                Resources,
                "a duplicate fragment created credit",
            ),
            (
                "i3-put-duplicate-resent-credit",
                Resources,
                "a duplicate fragment created credit",
            ),
            (
                "i3-put-duplicate-resent-result",
                Resources,
                "a duplicate fragment created credit",
            ),
            (
                "i3-put-retry-early",
                History,
                "an upload claimed publication without a delivered RESULT",
            ),
            (
                "i3-put-lost-as-failure",
                History,
                "a lost RESULT ended the upload as a failure",
            ),
            (
                "i3-put-invented-replay",
                History,
                "an upload resolved its unknown outcome without a matching RESULT",
            ),
            (
                "i4-get-share-extended",
                Resources,
                "a pressured request outlived its one deadline",
            ),
            (
                "i4-get-read-pool-always-refuse",
                Progress,
                "unrelated work stalled or read bytes outside the visible versions",
            ),
            (
                "i3-put-late-unresolved",
                History,
                "a delayed matching RESULT left the unknown upload unresolved",
            ),
            (
                "i4-put-source-over-grant",
                Resources,
                "an upload passed its granted credit",
            ),
            (
                "i4-space-always-refuse",
                Progress,
                "a healed funded upload never published",
            ),
            (
                "i4-space-erased",
                History,
                "a rejected upload erased the incumbent",
            ),
            (
                "i4-put-deferred-extended",
                Resources,
                "a deferred upload outlived its one deadline",
            ),
            (
                "i4-put-deferred-no-effect",
                History,
                "a deferred upload ended with an outcome its deadline cannot give",
            ),
            (
                "i4-get-share-peer-late",
                Progress,
                "an eligible peer's GET starved behind a saturated share",
            ),
            (
                "i5-globalized-cap",
                Resources,
                "a peer's share was charged with another peer's work",
            ),
            (
                "i5-wrong-peer",
                Resources,
                "a peer's share was charged with another peer's work",
            ),
            (
                "i5-b-uncharged",
                Resources,
                "a retained GET left its peer's share before its release",
            ),
            (
                "i3-put-late-early",
                History,
                "an upload resolved its unknown outcome before its RESULT was received",
            ),
            (
                "i3-put-unknown-until-result-early",
                History,
                "an upload resolved its unknown outcome before its RESULT was received",
            ),
            (
                "i3-put-unknown-until-result-failed",
                History,
                "an upload resolved its unknown outcome before its RESULT was received",
            ),
            (
                "i5-b-late",
                Progress,
                "an eligible peer's GET starved behind a saturated share",
            ),
            (
                "i5-b-timed-out",
                Progress,
                "an eligible peer's GET starved behind a saturated share",
            ),
            (
                "i10-next-turn-unwound",
                Contain,
                "an owner turn unwound after the upload's write submit",
            ),
            (
                "i10-held-count-differs",
                Contain,
                "an upload's held count left its lane ring's entries",
            ),
            (
                "i10-read-between-turns-differs",
                Contain,
                "an upload's held count left its lane ring's entries",
            ),
            (
                "i10-read-after-next-turn-differs",
                Contain,
                "an upload's held count left its lane ring's entries",
            ),
            (
                "i10-unwound-no-effect",
                History,
                "an admitted upload whose write submit unwound claimed no effect",
            ),
            (
                "i10-unwound-published",
                History,
                "an upload whose write submit unwound published",
            ),
            (
                "i10-close-unwound",
                Contain,
                "the owner's close unwound after the upload's write submit",
            ),
            (
                "i10-submitted-turn-unwound",
                Contain,
                "the owner's turn unwound submitting the upload's write",
            ),
            (
                "i11-resident-read-judged-missed",
                Progress,
                "unrelated work stalled or read bytes outside the visible versions",
            ),
            (
                "i12-put-judged-live",
                History,
                "the owner filled after the attempt's authority",
            ),
            (
                "i4-get-share-untyped",
                Resources,
                "a GET past the share ended without a typed pressure outcome",
            ),
            (
                "i4-get-read-pool-untyped",
                Resources,
                "a GET under an exhausted read pool ended without its typed pressure",
            ),
            (
                "i4-put-request-untyped",
                Resources,
                "an upload past its share ended without its typed pressure",
            ),
            (
                "i4-space-untyped",
                Resources,
                "an upload under pressure ended without a typed refusal",
            ),
            (
                "i4-put-deferred-published",
                History,
                "a deferred upload published bytes its supplier never gave",
            ),
            (
                "i4-put-source-untapped",
                Resources,
                "the credit check saw no captured fragment",
            ),
            (
                "i3-put-retry-regressed",
                History,
                "a known upload outcome regressed",
            ),
            (
                "i1-put-disagreed",
                Bytes,
                "a GET disagreed with the upload's judged outcome",
            ),
            (
                "i13-put-record-damaged",
                Bytes,
                "a bound slot's record fails its header or chunk checks",
            ),
            (
                "i13-put-judged-without-metadata",
                History,
                "the owner prepared another manifest",
            ),
            (
                "i14-known-result-changed",
                History,
                "a known attempt result changed",
            ),
            (
                "i14-known-result-dropped",
                History,
                "a known attempt result changed",
            ),
            (
                "i15-put-cancel-ended-the-upload",
                History,
                "the rows of one attempt name two keys",
            ),
            (
                "i16-publish-judged-unsampled",
                History,
                "a publication acknowledged without a clock sample",
            ),
            (
                "i17-put-judged-live",
                History,
                "attempt activity after a known result",
            ),
            (
                "i3-put-ack-judged-regressed",
                Resources,
                "the attempt's receipt base or grant regressed",
            ),
            (
                "i3-put-ack-judged-grant-regressed",
                Resources,
                "the attempt's receipt base or grant regressed",
            ),
            (
                "i3-put-ack-result-judged-regressed",
                Resources,
                "the attempt's receipt base or grant regressed",
            ),
            (
                "i31-put-resent-judged-validated-twice",
                History,
                "an attempt validated one fragment twice",
            ),
            (
                "i1-put-kept-judged-recycled",
                Custody,
                "a deadline recycled sources the device still held",
            ),
            (
                "i4-put-source-first-send-lost-over-grant",
                Resources,
                "an upload passed its granted credit",
            ),
            (
                "i1-sweep-below-judged-removed",
                History,
                "a visibility end by expiry before the deadline",
            ),
            (
                "i32-put-receipt-base-judged-by-a-smaller-count",
                History,
                "an owner row beyond the attempt's manifest",
            ),
            (
                "i32-put-receipt-grant-judged-by-a-smaller-count",
                History,
                "an owner row beyond the attempt's manifest",
            ),
            (
                "i32-put-ack-base-judged-by-a-smaller-count",
                History,
                "an owner row beyond the attempt's manifest",
            ),
            (
                "i32-put-ack-grant-judged-by-a-smaller-count",
                History,
                "an owner row beyond the attempt's manifest",
            ),
            (
                "i33-put-unchanged-judged-changed",
                History,
                "a changed retry replayed the attempt",
            ),
            (
                "i33-put-unchanged-retired-as-changed",
                History,
                "a changed retry replayed the attempt",
            ),
            (
                "i3-put-hole-stalled-judged-released",
                Custody,
                "retransmission retention ended before the receipt base passed its fragment",
            ),
            (
                "i3-put-sources-judged-unreceived",
                History,
                "an upload claimed publication without a delivered RESULT",
            ),
        ];
        for (name, obligation, rule) in killed {
            let declared = incidents().find(|i| i.name == name).expect(name);
            assert_eq!(
                declared.expect,
                Expect::Violation(obligation, rule),
                "{name}"
            );
            assert!(!declared.premise.is_empty(), "{name} declares its premise");
            let (outcome, violation, _) = ran(name);
            assert_eq!(
                (outcome, violation),
                (
                    Outcome::Violation,
                    Some(failure_code(&Failure::Violation(
                        obligation,
                        cataloged(rule)
                    )))
                ),
                "{name}"
            );
        }
        let (outcome, violation, _) = ran("i5-get-masking");
        assert_eq!((outcome, violation), (Outcome::Unsuccessful, None));
        let controls = incidents().filter(|i| i.expect != Expect::Pass).count();
        assert_eq!(controls, killed.len() + 1);
    }

    mod source_past_a_lost_send {
        use super::super::super::tests::first_failure;

        const NAMES: [&str; 2] = [
            "i4-put-source-first-send-lost",
            "i4-put-source-no-send-lost",
        ];

        /// Both histories record no failure at three pinned roots. Roots 21
        /// and 38 are two of those at which the schedule has the client
        /// holding the fragment whose index equals its grant: a client that
        /// sends at its grant fails the history with the lost send there.
        /// The planted client admits a due fragment at `index <= grant` in
        /// `next_data` and in the due check of `net/upload.rs`. Under it
        /// the history with the lost send ends in "an upload passed its
        /// granted credit" at roots 21 and 38, and this test's first
        /// assertion fails.
        /// A run that a limit stops before its script ends records no
        /// failure either, so each run must also end complete with a pass
        /// and replay to an equal digest.
        #[test]
        fn both_histories_pass_at_pinned_roots() {
            let mut endings = Vec::new();
            for name in NAMES {
                for root in [1, 21, 38] {
                    endings.push((name, root, first_failure(name, root)));
                }
            }
            let failed: Vec<_> = endings
                .iter()
                .filter(|(_, _, failure)| failure.is_some())
                .collect();
            assert!(failed.is_empty(), "{failed:?}");
            for (name, root, _) in endings {
                super::passes_at(name, root);
            }
        }
    }

    fn result_admitting_both(world: &mut super::Mixed<'_, '_, '_>, now: u64) -> u64 {
        let judged = super::result_judged(world, now);
        world.history.allowed = vec![super::version_a(), super::long_b()];
        judged
    }

    fn result_left_unknown(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        let id = world.history.put.expect("a PUT");
        let _ = world.collect_put(id);
        super::judge_result(world, Some(super::UploadOutcome::Unknown))
    }

    const REGRESSED_ADMITTING_BOTH: [super::Step; 16] = super::replaced(
        super::I3_PUT_RETRY_REGRESSED,
        "put-result",
        super::step("put-result-both", super::put_decided, result_admitting_both),
    );

    const REGRESSED_LEFT_UNKNOWN: [super::Step; 16] = super::replaced(
        super::I3_PUT_RETRY_REGRESSED,
        "put-result",
        super::step(
            "put-result-unknown",
            super::put_decided,
            result_left_unknown,
        ),
    );

    fn ended_under(name: &str, script: &'static [super::Step]) -> (End, Option<Failure>) {
        ended_under_at(name, script, 3)
    }

    /// The end and the first failure of history `name` run under `root` with
    /// `script` in place of its own.
    fn ended_under_at(
        name: &str,
        script: &'static [super::Step],
        root: u64,
    ) -> (End, Option<Failure>) {
        let (profile, mut plan, goal) = super::super::named(name, root).expect(name);
        plan.script = script;
        let chooser = profile.recorder(&super::super::super::sites_for(&plan));
        let (ran, first, _) = super::super::super::mixed_run(
            chooser,
            &profile,
            plan,
            goal,
            super::super::super::LIMITS,
            &mut (),
        );
        (ran.report.end, first)
    }

    /// The first failure history `name` records under root 3 with `script`
    /// in place of its own.
    fn first_failure_under(name: &str, script: &'static [super::Step]) -> Option<Failure> {
        ended_under(name, script).1
    }

    #[test]
    fn the_regressed_control_kills_only_through_the_published_upload_s_version() {
        let control = "i3-put-retry-regressed";
        assert_eq!(
            first_failure_under(control, &REGRESSED_LEFT_UNKNOWN),
            Some(Failure::Unsuccessful("upload published"))
        );
        assert_eq!(
            ended_under(control, &REGRESSED_ADMITTING_BOTH),
            (End::Done, None)
        );
    }

    type Ready = fn(&super::Mixed<'_, '_, '_>, u64) -> bool;
    type Run = fn(&mut super::Mixed<'_, '_, '_>, u64) -> u64;

    /// `script` with its step `at` running `run` once `ready` holds. A plan
    /// holds its script for the life of the process, so the copy is leaked.
    fn restepped<const N: usize>(
        script: [super::Step; N],
        at: &'static str,
        ready: Ready,
        run: Run,
    ) -> &'static [super::Step] {
        Box::leak(Box::new(super::replaced(
            script,
            at,
            super::step(at, ready, run),
        )))
    }

    /// The failure history `name` declares.
    fn declared(name: &str) -> Option<Failure> {
        let history = INCIDENTS.iter().find(|i| i.name == name).expect(name);
        history.expect.failure()
    }

    /// A GET that received none of its refusals ends `TimedOut` at its
    /// deadline, and a GET the owner serves past a limit ends `Complete`.
    const UNTYPED_GETS: [super::Outcome; 2] = [
        super::Outcome::Failed(super::Status::TimedOut),
        super::Outcome::Complete,
    ];

    /// An upload that sent its BEGIN and received no reply ends `Unknown`
    /// at its deadline, and an upload the owner admits past a limit can end
    /// `Published`.
    const UNTYPED_PUTS: [super::UploadOutcome; 2] = [
        super::UploadOutcome::Unknown,
        super::UploadOutcome::Published,
    ];

    /// The later claims of a published upload that withdraw its publication.
    const WITHDRAWN: [super::UploadOutcome; 2] = [
        super::UploadOutcome::Failed(super::Status::TimedOut),
        super::UploadOutcome::NotStarted,
    ];

    fn share_judged<const AT: usize>(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        let _ = super::collect_pressured_get(world);
        let since = world.history.since;
        super::judge_pressured_outcome(world, Some(UNTYPED_GETS[AT]), since)
    }

    fn pool_judged<const AT: usize>(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        let _ = super::collect_pool_get(world);
        let since = world.history.since;
        super::judge_pool_outcome(world, Some(UNTYPED_GETS[AT]), since)
    }

    fn second_judged<const AT: usize>(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        let _ = super::collect_second_put(world);
        let since = world.history.since;
        super::judge_second_outcome(world, Some(UNTYPED_PUTS[AT]), since)
    }

    fn space_judged<const AT: usize>(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        let _ = super::collect_refused_put(world);
        let since = world.history.since;
        super::judge_refused_outcome(world, Some(UNTYPED_PUTS[AT]), since)
    }

    fn later_judged<const AT: usize>(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        super::judge_later(world, Some(WITHDRAWN[AT]))
    }

    /// Hands the exact judge a complete read that lacks the admitted
    /// version's last byte.
    fn short_read(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        let _ = super::fresh_result(world);
        let admitted = world.history.allowed[0].clone();
        let short = &admitted[..admitted.len() - 1];
        super::judge_exact(world, Some(super::Outcome::Complete), short)
    }

    /// Hands the exact judge the admitted version's bytes from a read that
    /// ended `Incomplete`.
    fn unfinished_read(world: &mut super::Mixed<'_, '_, '_>, _: u64) -> u64 {
        let _ = super::fresh_result(world);
        let admitted = world.history.allowed[0].clone();
        let unfinished = super::Outcome::Incomplete(super::Status::TimedOut);
        super::judge_exact(world, Some(unfinished), &admitted)
    }

    /// Each judge of a typed, regressed or disagreed outcome fails through
    /// its rule for two outcomes beside the one its control plants: a
    /// refusal the link lost and a request served past its limit, a
    /// published upload's later claim of a failure or of no effect, and a
    /// read that ended one byte short or `Incomplete`.
    #[test]
    fn each_outcome_judge_fails_through_its_rule_for_two_more_outcomes_a_defect_gives() {
        let handed: [(&str, [&'static [super::Step]; 2]); 6] = [
            (
                "i4-get-share-untyped",
                [share_judged::<0> as Run, share_judged::<1>].map(|run| {
                    let ready = super::over_share_decided;
                    restepped(super::I4_GET_SHARE, "over-share-ended", ready, run)
                }),
            ),
            (
                "i4-get-read-pool-untyped",
                [pool_judged::<0> as Run, pool_judged::<1>].map(|run| {
                    restepped(
                        super::I4_GET_READ_POOL,
                        "pool-refused",
                        super::pool_decided,
                        run,
                    )
                }),
            ),
            (
                "i4-put-request-untyped",
                [second_judged::<0> as Run, second_judged::<1>].map(|run| {
                    let ready = super::second_decided;
                    restepped(super::I4_PUT_REQUEST, "second-refused", ready, run)
                }),
            ),
            (
                "i4-space-untyped",
                [space_judged::<0> as Run, space_judged::<1>]
                    .map(|run| restepped(super::I4_SPACE, "put-refused", super::put_decided, run)),
            ),
            (
                "i3-put-retry-regressed",
                [later_judged::<0> as Run, later_judged::<1>]
                    .map(|run| restepped(super::I3_PUT_RETRY, "later", super::past_retention, run)),
            ),
            (
                "i1-put-disagreed",
                [short_read as Run, unfinished_read].map(|run| {
                    restepped(super::I1_PUT, "qualified-read", super::fresh_decided, run)
                }),
            ),
        ];
        for (control, scripts) in handed {
            for (at, script) in scripts.into_iter().enumerate() {
                assert_eq!(
                    first_failure_under(control, script),
                    declared(control),
                    "{control}, outcome {at}"
                );
            }
        }
    }

    /// Each control that plants the outcome of a request with a deadline
    /// judges it at the request's issue time. Its plant step, first run
    /// after the deadline passed, ends the run under the control's own rule,
    /// ahead of which the judge checks the deadline.
    #[test]
    fn each_timed_control_fails_through_its_rule_when_its_plant_runs_past_the_deadline() {
        let late: [(&str, &'static [super::Step]); 6] = [
            (
                "i4-get-share-untyped",
                restepped(
                    super::I4_GET_SHARE_UNTYPED,
                    "over-share-untyped",
                    super::put_deadline_passed,
                    super::pressured_untyped,
                ),
            ),
            (
                "i4-get-read-pool-untyped",
                restepped(
                    super::I4_GET_READ_POOL_UNTYPED,
                    "pool-untyped",
                    super::put_deadline_passed,
                    super::pool_untyped,
                ),
            ),
            (
                "i4-put-request-untyped",
                restepped(
                    super::I4_PUT_REQUEST_UNTYPED,
                    "second-untyped",
                    super::put_deadline_passed,
                    super::second_untyped,
                ),
            ),
            (
                "i4-space-untyped",
                restepped(
                    super::I4_SPACE_UNTYPED,
                    "put-untyped",
                    super::put_deadline_passed,
                    super::refused_untyped,
                ),
            ),
            (
                "i4-put-deferred-published",
                restepped(
                    super::I4_PUT_DEFERRED_PUBLISHED,
                    "deadline-published",
                    super::put_deadline_passed,
                    super::deferred_published,
                ),
            ),
            (
                "i4-put-deferred-no-effect",
                restepped(
                    super::I4_PUT_DEFERRED_NO_EFFECT,
                    "deadline-no-effect",
                    super::put_deadline_passed,
                    super::deferred_no_effect,
                ),
            ),
        ];
        for (control, script) in late {
            assert_eq!(
                first_failure_under(control, script),
                declared(control),
                "{control}"
            );
        }
    }

    /// The eight controls the seeded test pins under two roots and the
    /// family's obligation record lists by rule.
    const TEXT_CONTROLS: [&str; 8] = [
        "i4-get-share-untyped",
        "i4-get-read-pool-untyped",
        "i4-put-request-untyped",
        "i4-space-untyped",
        "i4-put-deferred-published",
        "i4-put-source-untapped",
        "i3-put-retry-regressed",
        "i1-put-disagreed",
    ];

    /// The incident family's obligation record lists the rule of each
    /// control in [`TEXT_CONTROLS`] under the family's control test.
    #[test]
    fn the_family_record_lists_the_rule_of_each_incident_text_control() {
        let listed = record_controls(
            &OBLIGATIONS,
            "incident-histories-hold-their-witnesses-and-replay",
        );
        let test = concat!(
            "net::world_tests::histories::incidents::tests::",
            "every_incident_control_fails_through_its_named_check"
        );
        for name in TEXT_CONTROLS {
            let Some(Failure::Violation(_, rule)) = declared(name) else {
                panic!("{name} declares no violation");
            };
            assert!(listed.contains(&(test, rule.text())), "{name}: {rule}");
        }
    }

    #[test]
    fn each_incident_text_control_fails_through_its_check_under_pinned_roots() {
        for name in TEXT_CONTROLS {
            let declared = INCIDENTS.iter().find(|i| i.name == name).expect(name);
            let Expect::Violation(obligation, rule) = declared.expect else {
                panic!("{name}: {:?}", declared.expect);
            };
            let identity = FailureIdentity::of_failure(
                &Failure::Violation(obligation, cataloged(rule)),
                Site::Run,
            );
            for root in [7_677_221_855_602_090_617, 10_289_227_118_843_548_305] {
                let (loaded, _) = loaded_at(name, root);
                assert_eq!(
                    declared.ends_as_declared(&loaded),
                    Ok(()),
                    "{name} at {root}"
                );
                assert_eq!(violated(&loaded), Some(identity), "{name} at {root}");
            }
        }
    }
}
