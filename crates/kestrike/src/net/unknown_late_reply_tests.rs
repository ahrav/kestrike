//! A PUT RESULT or PUT ERROR in the same session still settles an upload its deadline ended `Unknown`,
//! whether or not its resends were spent first.
//!
//! One prepared upload of no fragment in an `UploadCore` gets no reply to its PREPARE, as if the owner's
//! replies were held back. `UploadCore::tick` ends it `Unknown` at its deadline on one of two routes: with
//! no retry timer served before it, or behind the spent resends of its PREPARE, where the upload sends
//! nothing more and stays undecided, since the owner can publish an upload of no fragment on its PREPARE
//! alone. The frames the owner held are delivered afterwards. A PUT
//! RESULT of the upload's session decides it `Published`, a PUT ERROR with a refusal that names its
//! serial decides it `Failed` with that status, and either frame under the same peer's next session
//! leaves it `Unknown`. The control delivers nothing, and the upload stays `Unknown` through later ticks.
//!
//! Each run computes its observations into plain values and drops its fixtures before it returns, so a
//! test asserts with no fixture alive and a failed check ends in the test's own result line. A setup
//! step that does not go as scripted is an `Err` that starts with "premise:".

use crate::storage::{CacheVersion, EngineBudget};

use super::client_namespace::ClientRequests;
use super::fetch::Releases;
use super::frame::{Kind, Status};
use super::owner_tests::key;
use super::requests::RequestTable;
use super::session::Admitted;
use super::upload::{UploadConfig, UploadCore, UploadOutcome};
use super::upload_outcome_tests::{DEADLINE_US, FOREIGN, SESSION, reply, sent};

/// The same peer under its next session.
const NEXT: Admitted = FOREIGN;
const RETRY_US: u64 = 1_000;
const ATTEMPTS: u32 = 3;

/// How the upload reaches the deadline that ends it `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    /// One tick at the deadline, before any retry timer was served.
    Deadline,
    /// A tick at each retry time through the resend budget and two retry times past it, then one tick at
    /// the deadline.
    Resends,
}

/// What one run saw.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// On the route of the spent resends: the frames the two ticks past the resend budget sent, counted,
    /// and the outcome behind them.
    spent: Option<(usize, Option<UploadOutcome>)>,
    /// The time of the tick that decided the upload, the PREPAREs resent before it, and the outcome.
    ended: (u64, usize, Option<UploadOutcome>),
    /// What `receive` answered each late frame, and the outcome after it.
    late: Vec<(bool, Option<UploadOutcome>)>,
    /// The outcome after two further ticks, the second past the deadline.
    end: Option<UploadOutcome>,
}

/// Prepares one upload, lets `tick` end it on `route` with no reply to its PREPARE, then delivers each
/// frame of `late` under its session.
fn timed_out(route: Route, late: &[(Admitted, Kind, Status)]) -> Result<Seen, String> {
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut budget = EngineBudget::new(1 << 20);
    let mut requests =
        ClientRequests::new(RequestTable::new(4, 1, 4), &releases, &mut budget).unwrap();
    let config = UploadConfig {
        retry_us: RETRY_US,
        attempts: ATTEMPTS,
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
        .map_err(|error| format!("premise: put refused: {error:?}"))?;
    let begin = sent(&mut core, &mut requests, 0);
    let authority = reply(id, &requests, Kind::PutAuthority, Status::Missing);
    let granted = core.receive(&mut requests, SESSION, &authority, 10);
    let prepared = core.prepare(&mut requests, id, 0, 0, 60_000).is_ok();
    let prepare = sent(&mut core, &mut requests, 20);
    if (begin.as_slice(), granted, prepared, prepare.as_slice())
        != (&[Kind::PutBegin][..], true, true, &[Kind::PutPrepare][..])
    {
        return Err(format!(
            "premise: the upload did not reach its PREPARE: {begin:?} {granted} {prepared} {prepare:?}"
        ));
    }
    let mut now_us = 20;
    let mut resends = 0;
    let mut spent = None;
    if route == Route::Resends {
        for retry in 0..ATTEMPTS + 2 {
            now_us += RETRY_US;
            core.tick(&mut requests, now_us);
            let again = sent(&mut core, &mut requests, now_us);
            if again.iter().any(|kind| *kind != Kind::PutPrepare) {
                return Err(format!("premise: a retry sent {again:?}"));
            }
            if retry < ATTEMPTS {
                resends += again.len();
            } else {
                let (silent, _) = spent.unwrap_or((0, None));
                spent = Some((silent + again.len(), core.outcome(&requests, id)));
            }
        }
    }
    now_us = DEADLINE_US;
    core.tick(&mut requests, now_us);
    let ended = (now_us, resends, core.outcome(&requests, id));
    let mut answers = Vec::new();
    for (at, &(session, kind, status)) in late.iter().enumerate() {
        let frame = reply(id, &requests, kind, status);
        let taken = core.receive(&mut requests, session, &frame, now_us + 1 + at as u64);
        answers.push((taken, core.outcome(&requests, id)));
    }
    core.tick(&mut requests, now_us + RETRY_US);
    core.tick(&mut requests, 2 * DEADLINE_US);
    Ok(Seen {
        spent,
        ended,
        late: answers,
        end: core.outcome(&requests, id),
    })
}

/// The time, resend count and outcome with which `tick` ends the upload on `route`: at its deadline on
/// either, behind every resend its budget allows on the route of the spent resends.
fn unknown_on(route: Route) -> (u64, usize, Option<UploadOutcome>) {
    let resends = match route {
        Route::Deadline => 0,
        Route::Resends => ATTEMPTS as usize,
    };
    (DEADLINE_US, resends, Some(UploadOutcome::Unknown))
}

/// What the two ticks past the resend budget show on `route`: on the route of the spent resends they send
/// nothing and leave the upload undecided, and the other route has none.
fn waited(route: Route) -> Option<(usize, Option<UploadOutcome>)> {
    (route == Route::Resends).then_some((0, None))
}

const ROUTES: [Route; 2] = [Route::Deadline, Route::Resends];

#[test]
fn an_upload_its_timer_ended_unknown_stays_unknown_without_a_reply() {
    for route in ROUTES {
        let seen = timed_out(route, &[]).unwrap();
        assert_eq!(
            seen.ended.2,
            Some(UploadOutcome::Unknown),
            "premise: tick ends the upload Unknown on {route:?}: {seen:?}"
        );
        assert!(
            seen.spent == waited(route),
            "premise: behind its spent resends the upload sent nothing and stayed undecided: {seen:?}"
        );
        assert!(
            seen.ended.1 > 0 || route == Route::Deadline,
            "premise: the upload resent its PREPARE before it ended: {seen:?}"
        );
        assert_eq!(
            seen.end,
            Some(UploadOutcome::Unknown),
            "{route:?}: {seen:?}"
        );
    }
}

#[test]
fn a_late_result_of_its_session_publishes_an_upload_its_timer_ended_unknown() {
    for route in ROUTES {
        let seen = timed_out(route, &[(SESSION, Kind::PutResult, Status::Missing)]).unwrap();
        assert_eq!(
            seen.ended.2,
            Some(UploadOutcome::Unknown),
            "premise: tick ends the upload Unknown on {route:?}: {seen:?}"
        );
        assert!(
            seen.spent == waited(route),
            "premise: behind its spent resends the upload sent nothing and stayed undecided: {seen:?}"
        );
        assert_eq!(
            (seen.late.as_slice(), seen.end),
            (
                &[(true, Some(UploadOutcome::Published))][..],
                Some(UploadOutcome::Published)
            ),
            "a PUT RESULT of the same session settles the Unknown upload Published on {route:?}: {seen:?}"
        );
    }
}

#[test]
fn a_late_refusal_of_its_session_fails_an_upload_its_timer_ended_unknown() {
    for route in ROUTES {
        let seen = timed_out(route, &[(SESSION, Kind::PutError, Status::TooLarge)]).unwrap();
        assert_eq!(
            seen.ended.2,
            Some(UploadOutcome::Unknown),
            "premise: tick ends the upload Unknown on {route:?}: {seen:?}"
        );
        let failed = Some(UploadOutcome::Failed(Status::TooLarge));
        assert_eq!(
            (seen.late.as_slice(), seen.end),
            (&[(true, failed)][..], failed),
            "a PUT ERROR of the same session settles the Unknown upload Failed with its status on {route:?}: {seen:?}"
        );
    }
}

#[test]
fn a_reply_under_the_next_session_leaves_the_upload_unknown_and_its_own_session_s_result_settles_it()
 {
    for route in ROUTES {
        let seen = timed_out(
            route,
            &[
                (NEXT, Kind::PutResult, Status::Missing),
                (NEXT, Kind::PutError, Status::TooLarge),
                (SESSION, Kind::PutResult, Status::Missing),
            ],
        )
        .unwrap();
        assert_eq!(
            seen.ended.2,
            Some(UploadOutcome::Unknown),
            "premise: tick ends the upload Unknown on {route:?}: {seen:?}"
        );
        assert_eq!(
            seen.late[..2],
            [(false, Some(UploadOutcome::Unknown)); 2],
            "a reply under another session's epoch leaves the upload Unknown on {route:?}: {seen:?}"
        );
        assert_eq!(
            (seen.late[2], seen.end),
            (
                (true, Some(UploadOutcome::Published)),
                Some(UploadOutcome::Published)
            ),
            "the same session's PUT RESULT still settles it on {route:?}: {seen:?}"
        );
    }
}

#[test]
fn the_timer_ends_the_upload_at_its_deadline_and_not_where_its_resend_budget_is_spent() {
    for route in ROUTES {
        let seen = timed_out(route, &[]).unwrap();
        assert_eq!(
            (seen.spent, seen.ended),
            (waited(route), unknown_on(route)),
            "{route:?}: {seen:?}"
        );
    }
}
