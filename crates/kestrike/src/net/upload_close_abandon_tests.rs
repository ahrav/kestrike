//! An upload that the owner's close left Unknown, and its abandon.
//!
//! An owner close during a PUT's writes ends the upload `UploadOutcome::Unknown` at the
//! client; the upload retires only after `abandon` accepted it, and after the abandon no source slot holds
//! a fragment. The outcome and the retirement rule are `net/upload.rs`'s (`Upload::known`); the close is
//! the owner's (`Owner::close`).
//!
//! Two tests over the net scene (`put_tests::scene`), each with one three-fragment upload of key 6:
//!
//! - `an_unknown_upload_retires_only_after_abandon`: the fragments are supplied and the scene is driven
//!   until the owner's volume report shows writes submitted and not yet done; the owner then closes.
//!   Driven on, the owner reports no blocker and the client decides `Unknown` at the upload's deadline. `retire` must answer false
//!   and leave the upload live, `abandon` must answer true, and after four more turns no source slot holds
//!   a fragment and `retire` answers true with no upload left.
//! - `a_published_upload_retires_without_abandon`: the counterpart. The same upload with no close ends
//!   `Published`; `abandon` refuses it and `retire` releases it with no abandon, so the wait of the first
//!   test belongs to the `Unknown` outcome the close produced.
//!
//! Each test decides its observations into plain values inside the scene, lets the scene release its
//! fixtures, and asserts afterwards, premises first. A premise that does not form fails the test under the
//! premise's own name before any judgment is read.

use super::adapters::{FRAGMENT, drive, upload};
use super::owner_tests::{PRINCIPALS, payload};
use super::put_tests::{Scene, scene};
use super::requests::RequestId;
use super::upload::UploadOutcome;

/// The key name of the upload both tests make; the scene's own object is key 1.
const NAME: u8 = 6;

/// The fragments of the upload.
const FRAGMENTS: u32 = 3;

/// Microseconds the upload has before its deadline: more than either test runs to see its writes in flight or
/// its publication, and less than the 63 ms after which the client's 20 resends of 3 ms could run out, so the
/// deadline is what ends an upload the owner no longer answers.
const WAIT_US: u64 = 50_000;

/// Turns a test waits for the owner's first write to be in flight.
const WRITE_TURNS: u64 = 20;

/// Turns a test waits for the closed owner to quiesce, or the living one to publish, and the client to
/// decide.
const DECIDE_TURNS: u64 = 2_000;

/// Turns driven after the retirement question is asked, for the transport to return every source slot.
const RETURN_TURNS: u64 = 4;

/// What a test saw, decided while the scene held its fixtures and judged after it released them.
#[derive(Debug, Default)]
struct Seen {
    /// The premises that formed, by name, in the order the test reached them.
    formed: Vec<&'static str>,
    /// The outcome the client decided for the upload, if it decided one.
    outcome: Option<UploadOutcome>,
    /// Whether the owner reported no blocker when the wait for the decision ended.
    quiesced: Option<bool>,
    /// `retire`'s answer before any abandon, and the uploads the client still held after it.
    retire_first: Option<(bool, usize)>,
    /// `abandon`'s answer.
    abandoned: Option<bool>,
    /// Source slots that held a fragment after the last drive.
    held: Option<usize>,
    /// `retire`'s answer at the end, and the uploads the client still held after it.
    retire_last: Option<(bool, usize)>,
}

impl Seen {
    /// Records the premise `name` when `formed`, and says whether the test goes on.
    fn premise(&mut self, formed: bool, name: &'static str) -> bool {
        if formed {
            self.formed.push(name);
        }
        formed
    }

    /// Fails the test under the first of `wanted` that did not form.
    fn require(&self, wanted: &[&'static str]) {
        for name in wanted {
            assert!(
                self.formed.contains(name),
                "premise not formed: {name}; formed {:?}",
                self.formed
            );
        }
    }
}

const SUPPLIED: &str = "the client took every fragment";
const WRITING: &str = "the owner's volume had writes submitted and not yet done at the close";
const DECIDED: &str = "the client decided the upload";

/// Source slots of client 0 that hold a fragment.
fn held(scene: &Scene<'_, '_>) -> usize {
    scene.clients[0]
        .sources()
        .iter()
        .filter(|slot| slot.piece().is_some())
        .count()
}

/// Starts the upload of a three-fragment object under key `NAME` and supplies every fragment.
fn supplied(scene: &mut Scene<'_, '_>, seen: &mut Seen) -> Option<RequestId> {
    let object = payload(FRAGMENTS as usize * FRAGMENT, 83);
    let id = upload(scene, NAME, &object, WAIT_US);
    let took = (0..FRAGMENTS).all(|index| {
        let start = index as usize * FRAGMENT;
        let piece = &object[start..object.len().min(start + FRAGMENT)];
        scene.clients[0].supply(id, index, piece).is_ok()
    });
    seen.premise(took, SUPPLIED).then_some(id)
}

/// Asks `retire` and counts the uploads the client still holds.
fn retire(scene: &mut Scene<'_, '_>, id: RequestId) -> (bool, usize) {
    let retired = scene.clients[0].retire(id);
    (retired, scene.clients[0].live_uploads())
}

/// An owner close while the upload's writes are in flight ends the upload `Unknown`; `retire` refuses it
/// until `abandon` accepted it, and after the abandon every source slot is free and `retire` releases it.
#[test]
fn an_unknown_upload_retires_only_after_abandon() {
    let mut seen = Seen::default();
    scene(&PRINCIPALS, |mut scene| {
        let Some(id) = supplied(&mut scene, &mut seen) else {
            return;
        };
        let mut writing = false;
        for _ in 0..WRITE_TURNS {
            drive(&mut scene, 1);
            let volume = scene.owner.volume_report();
            if volume.writes_submitted > volume.writes_done {
                writing = true;
                break;
            }
        }
        if !seen.premise(writing, WRITING) {
            return;
        }
        scene.owner.close(scene.turn * 100);
        for _ in 0..DECIDE_TURNS {
            drive(&mut scene, 1);
            if scene.owner.blockers().is_none() && scene.clients[0].put_outcome(id).is_some() {
                break;
            }
        }
        seen.quiesced = Some(scene.owner.blockers().is_none());
        seen.outcome = scene.clients[0].put_outcome(id);
        if !seen.premise(seen.outcome.is_some(), DECIDED) {
            return;
        }
        seen.retire_first = Some(retire(&mut scene, id));
        seen.abandoned = Some(scene.clients[0].abandon(id));
        drive(&mut scene, RETURN_TURNS);
        seen.held = Some(held(&scene));
        seen.retire_last = Some(retire(&mut scene, id));
    });
    seen.require(&[SUPPLIED, WRITING, DECIDED]);
    assert_eq!(
        seen.quiesced,
        Some(true),
        "the closed owner holds no live request and its volume quiesced"
    );
    assert_eq!(
        seen.outcome,
        Some(UploadOutcome::Unknown),
        "an owner close during writes ends the upload Unknown"
    );
    assert_eq!(
        seen.retire_first,
        Some((false, 1)),
        "an Unknown upload does not retire before abandon; it stays live"
    );
    assert_eq!(
        seen.abandoned,
        Some(true),
        "abandon accepts an upload whose outcome is Unknown"
    );
    assert_eq!(
        seen.held,
        Some(0),
        "after the abandon no source slot holds a fragment"
    );
    assert_eq!(
        seen.retire_last,
        Some((true, 0)),
        "the abandoned upload retires and the client holds no upload"
    );
}

/// The first test's upload with no close: the owner publishes it, the client decides `Published`,
/// `abandon` refuses it and `retire` releases it with no abandon.
#[test]
fn a_published_upload_retires_without_abandon() {
    let mut seen = Seen::default();
    scene(&PRINCIPALS, |mut scene| {
        let Some(id) = supplied(&mut scene, &mut seen) else {
            return;
        };
        for _ in 0..DECIDE_TURNS {
            drive(&mut scene, 1);
            if scene.clients[0].put_outcome(id).is_some() {
                break;
            }
        }
        seen.outcome = scene.clients[0].put_outcome(id);
        if !seen.premise(seen.outcome.is_some(), DECIDED) {
            return;
        }
        seen.abandoned = Some(scene.clients[0].abandon(id));
        drive(&mut scene, RETURN_TURNS);
        seen.held = Some(held(&scene));
        seen.retire_last = Some(retire(&mut scene, id));
    });
    seen.require(&[SUPPLIED, DECIDED]);
    assert_eq!(
        seen.outcome,
        Some(UploadOutcome::Published),
        "an upload whose owner stays open ends Published"
    );
    assert_eq!(
        seen.abandoned,
        Some(false),
        "abandon refuses an upload whose outcome is known"
    );
    assert_eq!(seen.held, Some(0), "every source slot returned");
    assert_eq!(
        seen.retire_last,
        Some((true, 0)),
        "a Published upload retires with no abandon"
    );
}
