use super::{Ending, HANDED, LANE_UNWOUND, Stopped, ended_of, refused};
use crate::failover::report::Phase;
use crate::failover::restart::tests::volume_id;
use crate::failover::retire::Target;
use crate::host::cause::Cause;
use crate::host::exit_tests::RERUNS;
use crate::host::fallback::Fallback;
use crate::host::incarnation::Fell;
use crate::host::link::Status;
use crate::host::time_namespace::Refused;
use crate::host::{Exit, Rerun};
use crate::storage::store_tests::shard;
use crate::storage::{AttachError, LoadCause, LoadRefusal, OpenReason};

/// The ending [`refused`] makes of a bring-up that ended short with `exit` and `cause`, behind a fallback that
/// kept the checkpoint and a clean stop.
fn short(exit: Exit, cause: Cause) -> Ending {
    let kept = Some(Fell::Back(Fallback::Kept));
    refused((&exit, cause, None), (None, Ok(())), (kept, None, None))
}

/// The exit of a bring-up held on a refused load, at the `(g, owner, E)` its tenure was acquired at.
fn held() -> Exit {
    let recovery = Target {
        generation: crate::net::ownership::ShardGeneration::new(1).unwrap(),
        owner: crate::failover::records::Host::new(7).unwrap(),
        attempts: 4,
    };
    Exit::Held { recovery }
}

/// A bring-up whose volume attach refused ends coded by its fault, with the fault's text as its reason, though it
/// carries the attach error as its cause. A bring-up held on a refused load is coded by its open reason, with its
/// exit's code as its reason.
#[test]
fn a_refused_volume_attach_is_coded_by_its_fault_and_a_held_load_by_its_open_reason() {
    let fault = "volume attach: Closed";
    let attach = Cause::Open(OpenReason::Attach(AttachError::Closed));
    let ending = short(Exit::Fault(fault.to_owned()), attach);
    assert_eq!(
        (ending.code.as_str(), ending.reason.as_deref()),
        ("Exit::Fault", Some(fault))
    );
    assert!(matches!(ending.stopped, Stopped::Clean));

    let load = OpenReason::Caused(LoadRefusal::StaleWrite, LoadCause::Saved);
    let ending = short(held(), Cause::Open(load));
    assert_eq!(
        (ending.code.as_str(), ending.reason.as_deref()),
        ("LoadRefusal::StaleWrite cause=Saved", Some("Exit::Held"))
    );
}

#[test]
fn an_incarnation_its_time_namespace_check_refused_is_coded_by_the_refusal_s_text_with_its_exit() {
    let refusal = Refused::Unverified {
        kind: std::io::ErrorKind::PermissionDenied,
    };
    let ended = |exit: Exit| {
        let cause = Cause::TimeNamespace(refusal);
        refused((&exit, cause, None), (None, Ok(())), (None, None, None))
    };
    let text = "time_namespace::Refused::Unverified kind=PermissionDenied path=/proc/thread-self/ns rule=ONE-TIME-NAMESPACE";
    let ending = ended(Exit::Rerun(Rerun::TimeNamespace));
    assert_eq!(
        (ending.code.as_str(), ending.reason.as_deref()),
        (text, Some("Exit::Rerun(TimeNamespace)"))
    );
    assert!(matches!(ending.stopped, Stopped::Clean));
    let ending = ended(Exit::Rerun(Rerun::Unwound));
    assert_eq!(
        (ending.code.as_str(), ending.reason.as_deref()),
        (text, Some("Exit::Rerun(Unwound)"))
    );
    let ending = ended(Exit::Fault("lane".to_owned()));
    assert_eq!(
        (ending.code.as_str(), ending.reason.as_deref()),
        (text, Some("lane"))
    );
}

/// The ending of a refused open whose code is its exit's is coded by the rerun's kind, for each kind of the table
/// the exit's cases keep by hand, so that code tells one rerun from another. An ending that another value codes
/// keeps the kind elsewhere: a fallen bring-up is coded by its open reason and carries the exit's code as its
/// reason, and a failed record write is coded as a fault. The codes are written by hand, and the match on the
/// kind is exhaustive, so a kind with no code stops the build.
#[test]
fn a_rerun_is_coded_by_its_kind_for_every_kind_of_the_exit_s_table() {
    for kind in RERUNS {
        let code = match kind {
            Rerun::ControllerEvent => "Exit::Rerun ControllerEvent",
            Rerun::Metadata => "Exit::Rerun Metadata",
            Rerun::PortClosed => "Exit::Rerun PortClosed",
            Rerun::RecordedHolder => "Exit::Rerun RecordedHolder",
            Rerun::Poisoned => "Exit::Rerun Poisoned",
            Rerun::Unwound => "Exit::Rerun Unwound",
            Rerun::Takeover => "Exit::Rerun Takeover",
            Rerun::RoleChanged => "Exit::Rerun RoleChanged",
            Rerun::Records => "Exit::Rerun Records",
            Rerun::Unactivated => "Exit::Rerun Unactivated",
            Rerun::Withdrawn => "Exit::Rerun Withdrawn",
            Rerun::Planned => "Exit::Rerun Planned",
            Rerun::TimeNamespace => "Exit::Rerun TimeNamespace",
        };
        let exit = Exit::Rerun(kind);
        let cause = Cause::Exit(exit.clone());
        let ending = refused((&exit, cause, None), (None, Ok(())), (None, None, None));
        assert_eq!(
            (ending.code.as_str(), ending.reason.as_deref()),
            (code, None),
            "{kind:?}"
        );
    }
}

/// A held bring-up's final status counts as published only where the tenure's take from its link's cell returned
/// it, and that status goes to [`HANDED`]. A status the incarnation returned unpublished, and a hand-over whose
/// take returned nothing, each record the final status as unpublished and leave [`HANDED`] as it was.
#[test]
fn a_final_status_reads_published_only_where_the_tenure_took_it_from_the_cell() {
    let status = Status::idle(
        shard(),
        volume_id(),
        crate::host::link::tests::run(2),
        Phase::Held,
    );
    let load = || {
        Cause::Open(OpenReason::Caused(
            LoadRefusal::StaleWrite,
            LoadCause::Saved,
        ))
    };
    let ended = |unpublished: Option<Box<Status>>, taken: Option<Option<Status>>| {
        let kept = Some(Fell::Back(Fallback::Kept));
        refused(
            (&held(), load(), None),
            (None, Ok(())),
            (kept, unpublished, taken),
        )
    };
    let unpublished = Some("final status unpublished");
    HANDED.set(None);
    let ending = ended(Some(Box::new(status)), None);
    assert_eq!(ending.record.as_deref(), unpublished);
    let ending = ended(None, Some(None));
    assert_eq!(ending.record.as_deref(), unpublished);
    assert_eq!(HANDED.take(), None);

    let ending = ended(None, Some(Some(status)));
    assert_eq!(ending.record, None);
    assert_eq!(HANDED.take(), Some(status));
}

/// An accepted tenure whose store lane's end unwound never reads as a clean one: its end names the lane, alone
/// behind a stop request and behind the exit's detail and a failed clock otherwise. A lane that ended leaves the
/// end as the exit and the clock make it.
#[test]
fn an_accepted_tenure_whose_store_lane_s_end_unwound_is_no_clean_tenure() {
    assert_eq!(ended_of(&Exit::Stopped, false, false), None);
    assert_eq!(
        ended_of(&Exit::Stopped, false, true).as_deref(),
        Some(LANE_UNWOUND)
    );
    let both = ended_of(&Exit::Deposed, true, true);
    assert_eq!(both, Some(format!("clock, Exit::Deposed; {LANE_UNWOUND}")));
    assert_eq!(
        ended_of(&Exit::Deposed, false, false).as_deref(),
        Some("Exit::Deposed")
    );
}
