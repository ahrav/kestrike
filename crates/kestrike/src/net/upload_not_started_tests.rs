//! The NotStarted outcome of an upload against what the owner saw of the attempt.
//!
//! The oracle's rule "NotStarted after the owner saw the attempt": an upload attempt whose
//! rows show the owner's authority, READY, a fragment, a receipt, a write or a fill never ends `NotStarted`.
//!
//! Both tests run one upload of key 6 on the live owner scene of net/put_tests.rs, record it as oracle rows
//! and judge the rows with the shared oracle (`oracle::check`).
//!
//! - `an_upload_the_owner_answered_ends_unknown_at_its_deadline`: `net::adapters::Attempt::begin_waiting`
//!   starts the upload with its deadline 20 ms away, so the client holds the owner's authority serial and
//!   READY; the test supplies no fragment and drives the scene one turn at a time past the deadline,
//!   observing after every turn. The rows hold the Authority and Ready rows and no publication, the client's
//!   result is `Unknown`, and the oracle finds no violation.
//! - `an_upload_the_owner_never_saw_ends_not_started`: the same PUT with a deadline of 1 ms, polled past it
//!   before any send call took its BEGIN, as `upload_tests::a_begin_never_handed_to_send_has_not_started`
//!   does. The rows hold no row of the owner, the client's result is `NotStarted`, and the oracle judges the
//!   rows and passes them: `NotStarted` is the result of an attempt the owner saw nothing of.
//!
//! Each test reads what happened into one value inside the scene, lets the scene go, then compares.

use crate::oracle::{ActionKind, KeyId, Label, Obligation, PutOutcome, Recorder, check};
use crate::storage::CacheVersion;

use super::adapters::{Attempt, LEN, drive, put_outcome, tenures};
use super::owner_tests::{PRINCIPALS, key};
use super::put_tests::scene;
use super::upload::UploadOutcome;

/// The key name and label of the upload.
const NAMED: (u8, Label) = (6, Label(1));
/// The answered upload's deadline, from its start: 200 turns of the scene's 100 us.
const WAIT_US: u64 = 20_000;
/// Turns the answered upload is driven for at most; its deadline lies inside them.
const TURNS: u64 = 2_000;

/// What one attempt left: whether its rows hold the owner's Authority and Ready rows, the client's result,
/// and the oracle's verdict on the rows.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    authority: bool,
    ready: bool,
    outcome: Option<UploadOutcome>,
    /// The obligation and rule the oracle found violated.
    violated: Option<(Obligation, &'static str)>,
    /// The oracle judged the attempt's rows (`Obligation::History`) and passed them.
    passed: bool,
}

/// Judges `rec`'s rows and reads them with `outcome` into a [`Seen`].
fn judged(rec: Recorder, outcome: Option<UploadOutcome>) -> Seen {
    let has = |kind: ActionKind| rec.rows().iter().any(|row| row.kind == kind);
    let (authority, ready) = (has(ActionKind::Authority), has(ActionKind::Ready));
    let verdict = check(&rec.finish());
    Seen {
        authority,
        ready,
        outcome,
        violated: verdict.violated(),
        passed: verdict.satisfies(&[Obligation::History]),
    }
}

#[test]
fn an_upload_the_owner_answered_ends_unknown_at_its_deadline() {
    let mut seen = None;
    scene(&PRINCIPALS, |mut scene| {
        let mut rec = Recorder::new(1);
        let mut tenures = tenures(&scene);
        let mut attempt =
            Attempt::begin_waiting(&mut scene, &mut rec, NAMED, LEN, &mut tenures, WAIT_US);
        let answered = attempt.serial.is_some() && attempt.ready;
        for _ in 0..TURNS {
            if attempt.outcome.is_some() {
                break;
            }
            drive(&mut scene, 1);
            attempt.observe(&scene, &mut rec);
        }
        let outcome = attempt.outcome;
        seen = Some((answered, judged(rec, outcome)));
    });
    let (answered, seen) = seen.expect("the scene ran its body");
    assert!(
        answered,
        "premise: the client held the owner's authority serial and READY before the deadline"
    );
    assert_eq!(
        seen.violated, None,
        "the oracle judges the rows of an upload the owner answered"
    );
    assert_eq!(
        seen,
        Seen {
            authority: true,
            ready: true,
            outcome: Some(UploadOutcome::Unknown),
            violated: None,
            passed: true,
        },
        "an upload the owner answered ends Unknown, never NotStarted"
    );
}

#[test]
fn an_upload_the_owner_never_saw_ends_not_started() {
    let mut seen = None;
    scene(&PRINCIPALS, |mut scene| {
        let mut rec = Recorder::new(1);
        let (name, label) = NAMED;
        let op = rec.put_begin(KeyId(name), label, 0, LEN);
        let now = scene.turn * 100;
        let id = scene.clients[0]
            .put(key(name), CacheVersion(0), now, 1_000)
            .expect("the client admits the PUT");
        scene.clients[0].poll(now + 1_000);
        let outcome = scene.clients[0].put_outcome(id);
        if let Some(outcome) = outcome {
            rec.put_result(op, (KeyId(name), label), None, put_outcome(outcome));
        }
        seen = Some(judged(rec, outcome));
    });
    let seen = seen.expect("the scene ran its body");
    assert_eq!(
        seen,
        Seen {
            authority: false,
            ready: false,
            outcome: Some(UploadOutcome::NotStarted),
            violated: None,
            passed: true,
        },
        "NotStarted is the result of an attempt the owner saw nothing of, and the oracle accepts it"
    );
    assert_eq!(
        put_outcome(UploadOutcome::NotStarted),
        PutOutcome::NotStarted
    );
}
