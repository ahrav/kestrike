//! A retained PUT success replays its RESULT after the key was invalidated.
//!
//! `oracle::obligation` names this behavior among the PUT subclaims of `HANDOFF_ALIASES`, as
//! `put-historical-success-never-revives`: a historical Published replays after invalidation without making
//! the covered version eligible again.
//!
//! Each test publishes an upload of two fragments and resends the upload's PREPARE, unchanged, within the
//! retained row's window: the reply is PUT RESULT carrying the published serial, the volume's
//! `writes_submitted` does not move and no PUT starts. The first test invalidates the key through the owner
//! before the resend (`Owner::invalidate`; a lookup of the key then misses), and a lookup after the replay
//! still misses: the replay maps nothing again. Its sibling resends without the invalidation and is answered
//! the same way, with the key mapped before and after.

use super::frame::{Header, Kind};
use super::geometry::FRAGMENT_LEN;
use super::owner_tests::{PRINCIPALS, key, payload};
use super::put_tests::{Scene, prepare, ready_upload, scene};
use crate::storage::WorkBudget;

/// The key name the shared upload fixture `put_tests::ready_upload` uploads under.
const NAME: u8 = 5;

/// The PREPARE's time to live in milliseconds, the value `put_tests::ready_upload` sends, so the resent PREPARE
/// carries the fingerprint of the first.
const TTL_MS: u32 = 60_000;

/// The turns the history gives the upload's last fragments to reach the device and publish, 100 us each; the
/// retained row outlives them by the owner's linger.
const PUBLISH_TURNS: u64 = 40;

/// What one history left, read after the scene ended.
#[derive(Debug, Default)]
struct Outcome {
    /// The first step that did not form, or `None` when the history ran as written.
    unformed: Option<String>,
    /// The serial the owner's PUT AUTHORITY gave the upload.
    serial: u64,
    /// Every PUT RESULT the owner sent while the upload ran.
    published: Vec<Header>,
    /// Whether a lookup through a fresh registration found the key once the upload published.
    visible_published: bool,
    /// Whether the history invalidated the key through the owner.
    invalidated: bool,
    /// Whether a lookup through a fresh registration found the key when the PREPARE was resent.
    visible_at_resend: bool,
    /// The volume's `writes_submitted` before the resend and after its replies.
    writes: [u64; 2],
    /// Every PUT frame the owner answered the resent PREPARE with.
    replies: Vec<Header>,
    /// Whether a lookup through a fresh registration found the key after the owner answered the resend.
    visible_after_replay: bool,
    /// The owner's live PUTs after the resend.
    live: u32,
}

/// The history inside one scene: peer 1 uploads a two-fragment object under key `NAME` and the owner publishes it;
/// with `invalidate`, the owner then invalidates the key; the peer resends the upload's PREPARE, unchanged, inside
/// the retained row's window.
fn history(
    scene: &mut Scene<'_, '_>,
    invalidate: bool,
    outcome: &mut Outcome,
) -> Result<(), String> {
    let object = payload(2 * FRAGMENT_LEN as usize, 37);
    let body_len =
        u32::try_from(object.len()).map_err(|_| String::from("the object's length fits u32"))?;
    let (at, serial) = ready_upload(scene, &object);
    outcome.serial = serial;
    for index in 0..2 {
        let (header, body) = scene.fragment(at, serial, &object, index);
        scene.inject_edited(1, &header, &body, |_| {});
    }
    scene.turns(PUBLISH_TURNS);
    outcome.published = scene
        .replies(1)
        .into_iter()
        .filter(|reply| reply.kind == Kind::PutResult)
        .collect();
    outcome.visible_published = scene.visible(NAME);
    if invalidate {
        scene
            .owner
            .invalidate(&key(NAME), 4, &mut WorkBudget::new(1 << 12))
            .map_err(|error| format!("the owner invalidates the key: {error:?}"))?;
        outcome.invalidated = true;
    }
    outcome.visible_at_resend = scene.visible(NAME);
    outcome.writes[0] = scene.owner.volume_report().writes_submitted;
    let resent = scene.frame(
        1,
        Kind::PutPrepare,
        at,
        NAME,
        prepare(serial, body_len, TTL_MS),
    );
    scene.inject(1, &resent);
    scene.turns(4);
    outcome.replies = scene.replies(1);
    outcome.visible_after_replay = scene.visible(NAME);
    outcome.writes[1] = scene.owner.volume_report().writes_submitted;
    outcome.live = scene.live();
    Ok(())
}

/// Runs the history over the net test scene, with or without the invalidation. The scene ends before the outcome
/// is returned, so a test judges values and no fixture is alive when an assertion fails.
fn run(invalidate: bool) -> Outcome {
    let mut outcome = Outcome::default();
    scene(&PRINCIPALS, |mut scene| {
        outcome.unformed = history(&mut scene, invalidate, &mut outcome).err();
    });
    outcome
}

#[unit_fixture]
/// The premises both histories share: every step formed, the upload published once under its serial, and the
/// published key was visible to a fresh registration.
fn premises(outcome: &Outcome) {
    assert_eq!(
        outcome.unformed, None,
        "premise: the upload, the invalidation and the resend run as written"
    );
    let results: Vec<(Kind, u64)> = outcome
        .published
        .iter()
        .map(|reply| (reply.kind, reply.allocation))
        .collect();
    assert_eq!(
        results,
        [(Kind::PutResult, outcome.serial)],
        "premise: the upload publishes once, and its PUT RESULT carries its serial"
    );
    assert!(
        outcome.visible_published,
        "premise: a lookup through a fresh registration finds the published key"
    );
}

#[unit_fixture]
/// Judges the resent PREPARE's answer: the one reply is the retained PUT RESULT carrying the published serial, no
/// write was submitted for it, and it started no PUT.
fn judge_the_replay(outcome: &Outcome) {
    let replies: Vec<(Kind, u64, u16)> = outcome
        .replies
        .iter()
        .map(|reply| (reply.kind, reply.allocation, reply.status))
        .collect();
    assert_eq!(
        replies.len(),
        1,
        "the resent PREPARE draws one reply: {replies:?}"
    );
    assert_eq!(
        (replies[0].0, replies[0].1),
        (Kind::PutResult, outcome.serial),
        "a retained success replays: the resent PREPARE is answered with PUT RESULT carrying the \
         published serial; the reply was {:?}",
        replies[0]
    );
    assert_eq!(
        outcome.writes[1], outcome.writes[0],
        "a replayed success submits no write"
    );
    assert_eq!(outcome.live, 0, "a replayed success starts no PUT");
}

/// A published upload's key is invalidated through the owner, so a lookup of it misses, and the upload's
/// PREPARE is resent inside the retained row's window. The owner answers with the retained PUT RESULT carrying the
/// published serial and submits no write, and a lookup of the key after the replay still misses.
#[test]
fn a_retained_success_replays_its_result_after_its_key_was_invalidated() {
    let outcome = run(true);
    premises(&outcome);
    assert!(
        outcome.invalidated && !outcome.visible_at_resend,
        "premise: the owner invalidated the key, and a lookup through a fresh registration misses it"
    );
    judge_the_replay(&outcome);
    assert!(
        !outcome.visible_after_replay,
        "a replayed success maps nothing: a lookup of the invalidated key after the replay still misses"
    );
}

/// The same history without the invalidation: the key is still mapped when the PREPARE is resent, the owner
/// answers with the same retained PUT RESULT, and the key stays mapped after it.
#[test]
fn a_retained_success_replays_its_result_while_its_key_is_mapped() {
    let outcome = run(false);
    premises(&outcome);
    assert!(
        !outcome.invalidated && outcome.visible_at_resend,
        "premise: no invalidation ran, and a lookup through a fresh registration still finds the key"
    );
    judge_the_replay(&outcome);
    assert!(
        outcome.visible_after_replay,
        "a replayed success leaves the published key mapped"
    );
}
