//! The outcome of an unanswered upload against what a send call did with its BEGIN.
//!
//! The documentation of `UploadOutcome::NotStarted`: "No send call reached any frame
//! of this upload, so the owner never saw it." An upload whose BEGIN a send call reached is therefore
//! never `NotStarted`, whether the transport took that BEGIN or left it untaken.
//!
//! The scenario, over one upload of an `UploadCore` that the owner never answers. The core stages the
//! upload's BEGIN in `UploadCore::poll`, and `UploadCore::handed` records what the send batch did with
//! it, with the two flags `Client::send_batch` passes: whether the frame was in a chunk offered to a
//! send call (`reached`) and whether the transport took it (`taken`). The upload then ends in one of
//! the four ways an unanswered upload ends: its deadline passes, the caller cancels it, its session
//! ends, or the client closes. The check is `UploadCore::outcome` after that end, with the kinds of
//! the control frames the next poll stages.
//!
//! The faulted case is the BEGIN a send call reached and the transport left untaken. Its counterparts run
//! the same steps with a BEGIN the transport took, which ends the same way, and with a BEGIN no send
//! call reached and an upload never polled, which end `NotStarted`.
//!
//! Each run computes its observations into plain values and drops its fixtures before it returns, so a
//! test asserts with no fixture alive and a failed check ends in libtest's `FAILED` line. A setup step that does not
//! go as scripted is an `Err` that starts with "premise:".

use crate::storage::{CacheVersion, EngineBudget};

use super::client_namespace::ClientRequests;
use super::datagram::PeerId;
use super::fetch::Releases;
use super::frame::Kind;
use super::owner_tests::key;
use super::requests::RequestTable;
use super::session::{Admitted, Caps};
use super::upload::{UploadConfig, UploadCore, UploadOutcome};

/// The upload's session.
const SESSION: Admitted = Admitted {
    peer: PeerId(0),
    epoch: 1,
    caps: Caps {
        slots: 4,
        window: 4,
    },
};

const DEADLINE_US: u64 = 1_000_000;

/// What the send batch did with the upload's BEGIN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Begin {
    /// No poll staged it.
    Unpolled,
    /// A poll staged it, and the batch offered its chunk to no send call.
    Unreached,
    /// A send call reached it and the transport took it.
    Taken,
    /// A send call reached it and the transport left it untaken.
    Untaken,
}

/// How the unanswered upload ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// A tick at the upload's deadline.
    Deadline,
    /// The caller's cancel.
    Cancel,
    /// The end of the upload's session.
    Session,
    /// The client's close.
    Close,
}

const ENDS: [End; 4] = [End::Deadline, End::Cancel, End::Session, End::Close];

/// The upload's outcome after its end, and the kinds of the control frames the next poll staged.
type Seen = (Option<UploadOutcome>, Vec<Kind>);

/// The kinds of the control frames the core has due at `now_us`.
fn staged(core: &mut UploadCore<'_>, requests: &mut ClientRequests<'_>, now_us: u64) -> Vec<Kind> {
    let mut kinds = Vec::new();
    core.poll(requests, now_us, 8, |_, header| {
        kinds.push(header.kind);
        true
    });
    kinds
}

/// Admits one upload, gives its BEGIN the fate `begin`, ends it by `end`, and returns what the core
/// then says of it. The fixtures are gone when this returns.
fn run(begin: Begin, end: End) -> Result<Seen, String> {
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut budget = EngineBudget::new(1 << 20);
    let mut requests =
        ClientRequests::new(RequestTable::new(4, 1, 4), &releases, &mut budget).unwrap();
    let config = UploadConfig {
        retry_us: 1_000,
        attempts: 3,
    };
    let mut core = UploadCore::new(config, Box::default(), &mut requests, &mut budget).unwrap();
    let id = core
        .put(
            &mut requests,
            SESSION,
            key(6),
            CacheVersion(0),
            0,
            DEADLINE_US,
        )
        .unwrap();
    let wire = requests.upload(id).unwrap().wire();

    let handed = match begin {
        Begin::Unpolled => None,
        Begin::Unreached => Some((false, false)),
        Begin::Taken => Some((true, true)),
        Begin::Untaken => Some((true, false)),
    };
    let mut premise = None;
    if let Some((reached, taken)) = handed {
        let first = staged(&mut core, &mut requests, 0);
        if first != [Kind::PutBegin] {
            premise = Some(format!("premise: the first poll staged {first:?}"));
        }
        core.handed(&mut requests, (SESSION.peer, wire), reached, taken);
    }
    let before = core.outcome(&requests, id);
    if before.is_some() {
        premise = premise.or(Some(format!(
            "premise: the upload had the outcome {before:?} before its end"
        )));
    }

    let after_us = match end {
        End::Deadline => {
            core.tick(&mut requests, DEADLINE_US);
            DEADLINE_US + 1
        }
        End::Cancel => {
            core.cancel(&mut requests, id);
            10
        }
        End::Session => {
            core.end_session(&mut requests, SESSION.epoch);
            10
        }
        End::Close => {
            core.close_all(&mut requests);
            10
        }
    };
    let outcome = core.outcome(&requests, id);
    let next = staged(&mut core, &mut requests, after_us);
    drop(core);
    drop(requests);
    match premise {
        Some(premise) => Err(premise),
        None => Ok((outcome, next)),
    }
}

#[unit_fixture]
/// What an upload whose BEGIN a send call reached shows after `end`: `Unknown` with nothing more to
/// send, or, after a cancel, no outcome yet and a PUT CANCEL staged for the owner to answer.
fn reached(end: End) -> Result<Seen, String> {
    Ok(match end {
        End::Cancel => (None, vec![Kind::PutCancel]),
        End::Deadline | End::Session | End::Close => (Some(UploadOutcome::Unknown), vec![]),
    })
}

/// An upload whose BEGIN a send call reached and the transport left untaken ends `Unknown` at its
/// deadline, at the end of its session and at the client's close, and a cancel leaves it undecided
/// with a PUT CANCEL staged. No end decides it `NotStarted`.
#[test]
fn an_upload_whose_begin_a_send_call_reached_untaken_never_ends_not_started() {
    for end in ENDS {
        let seen = run(Begin::Untaken, end);
        assert_ne!(
            seen.as_ref().map(|(outcome, _)| *outcome),
            Ok(Some(UploadOutcome::NotStarted)),
            "{end:?}: a send call reached the BEGIN, so the owner may have seen the upload"
        );
        assert_eq!(seen, reached(end), "an untaken BEGIN, then {end:?}");
    }
}

/// The counterpart without the fault: the same steps with a BEGIN the transport took end the same way.
#[test]
fn an_upload_whose_begin_the_transport_took_ends_unknown() {
    for end in ENDS {
        assert_eq!(
            run(Begin::Taken, end),
            reached(end),
            "a taken BEGIN, then {end:?}"
        );
    }
}

/// The other side of the property: an upload no send call reached, never polled or staged in a chunk
/// the batch offered to no send call, ends `NotStarted` by each of the four ends and stages nothing
/// more, a cancel included.
#[test]
fn an_upload_no_send_call_reached_ends_not_started() {
    for begin in [Begin::Unpolled, Begin::Unreached] {
        for end in ENDS {
            assert_eq!(
                run(begin, end),
                Ok((Some(UploadOutcome::NotStarted), vec![])),
                "{begin:?}, then {end:?}"
            );
        }
    }
}
