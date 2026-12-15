use super::{Ending, Stopped, refused};
use crate::host::Exit;
use crate::host::cause::Cause;
use crate::host::fallback::Fallback;
use crate::host::incarnation::Fell;
use crate::storage::{AttachError, LoadCause, LoadRefusal, OpenReason};

/// The ending [`refused`] makes of a bring-up that ended short with `exit` and `cause`, behind a fallback that
/// kept the checkpoint and a clean stop.
fn short(exit: Exit, cause: Cause) -> Ending {
    let kept = Some(Fell::Back(Fallback::Kept));
    refused((&exit, cause, None), (None, Ok(())), (kept, None, None))
}

/// A bring-up whose volume attach refused ends coded by its fault, with the fault's text as its reason, though it
/// carries the attach error as its cause. A bring-up that ended short with no fault is coded by its open reason,
/// with its exit's code as its reason.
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
    let ending = short(Exit::Deposed, Cause::Open(load));
    assert_eq!(
        (ending.code.as_str(), ending.reason.as_deref()),
        ("LoadRefusal::StaleWrite cause=Saved", Some("Exit::Deposed"))
    );
}
