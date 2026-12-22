//! A terminal staged inside a refused native submit turns the driver gone, so the staging
//! record the refusal freed is not handed to another command before the proven stop discards
//! it.
//!
//! Each test drives an `SpdkDisk<Scripted>` with one staging record (`limits(1)`) through the
//! Scripted native fixture of `disk_tests`, which stands for SPDK and logs every native call,
//! every submit and every callback it runs. `Script::refused_inline` makes a refused I/O-queue
//! submit run the refused command's own callback with a success status before it answers its
//! nonzero result, which SPDK's contract forbids; the driver must contain that breach. The
//! cases are a read, a write and a reservation Register, each refused once with -EINVAL and
//! once with -ENOMEM.
//!
//! What every case must show, read from the fixture's logs and the driver's witness:
//!
//! - the refusal passes through with its reason and its code, after one native submit;
//!
//! - the fixture ran exactly one callback, the refused command's, inside that submit with
//!   status 0, and the driver holds one staged terminal;
//!
//! - `controller_event()` is `Reset`;
//!
//! - every later submit refuses `DeviceGone` with no code, the native layer sees no further
//!   submit, and the accepted count stays as the refused submit left it;
//!
//! - a pick makes no completion poll and delivers nothing, and the terminal stays staged;
//!
//! - the first quiesce is `Pending`, proves nothing and frees nothing: the terminal is still
//!   staged;
//!
//! - the second quiesce is `Stopped` with a proven stop, the qpair is freed once, and no record
//!   is accepted or staged; a later quiesce frees nothing more and a later submit refuses
//!   `DeviceGone`.
//!
//! The second test runs the same steps with a refusal that runs no callback, as SPDK's contract
//! has it: the refusal passes through with the same reason and code, no terminal is staged, no
//! controller event is recorded, and the driver stays running: the next submit reaches the
//! native layer on the one record and its completion is delivered by one poll. It separates "a
//! terminal was staged inside the submit" from "a submit was refused".

use std::ptr::NonNull;

use super::super::disk::{
    CommandToken, CompletionSink, Disk, DmaRange, QuiesceStatus, RefusalReason,
};
use super::super::status::DeviceStatus;
use super::disk::SpdkDisk;
use super::disk_tests::{Call, Kind, SCRIPT, Scripted, count, limits, register, submit_kind};
use crate::storage::{ControllerEvent, ReservationLimits};

const KINDS: [Kind; 3] = [Kind::Read, Kind::Write, Kind::Register];

/// The native results a case refuses with, each beside the reason the driver reports for it.
const REFUSALS: [(i32, RefusalReason); 2] = [
    (-libc::EINVAL, RefusalReason::InvalidRange),
    (-libc::ENOMEM, RefusalReason::QueueFull),
];

#[unit_fixture]
/// The fixture call that logs a submit of `kind`: a reservation Register logs under its own name before the
/// shared I/O-queue submit.
fn submit_call(kind: Kind) -> Call {
    if kind == Kind::Register {
        Call::Register
    } else {
        Call::Submit
    }
}

#[unit_fixture]
/// A scripted driver with one staging record, reservation limits, and `page` registered and verified.
fn one_record(name: &str, page: &mut [u8; 4096]) -> SpdkDisk<'static, Scripted> {
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted(name, limits(1));
    disk.set_reservation_limits(ReservationLimits::new(3, 2, 10, 20).unwrap());
    register().encode(&mut page[..16]);
    disk.mark_verified(DmaRange::new(NonNull::from(page).cast(), 0, 4096));
    disk
}

#[unit_fixture]
/// How many I/O-queue submits, accepted or refused, the native layer received.
fn native_submits() -> usize {
    SCRIPT.with_borrow(|script| script.submits.len())
}

#[test]
fn a_terminal_staged_inside_a_refused_submit_turns_the_driver_gone_and_is_held_until_the_proven_stop()
 {
    for kind in KINDS {
        for (rc, _) in REFUSALS {
            let case = (kind, rc);
            let mut page = [0u8; 4096];
            let mut disk = one_record(&format!("scripted:inline-refusal-{kind:?}-{rc}"), &mut page);
            SCRIPT.with_borrow_mut(|script| {
                script.submit_rc.push_back(rc);
                script.refused_inline = true;
            });

            assert_eq!(
                submit_kind(&mut disk, kind, 0, &mut page),
                Err((RefusalReason::DeviceGone, Some(-rc))),
                "{case:?}: a refused call that latched the loss answers DeviceGone with the native code"
            );
            assert_eq!(count(submit_call(kind)), 1, "{case:?}: one native submit");
            assert_eq!(native_submits(), 1, "{case:?}: one I/O-queue submit");
            let ran = SCRIPT.with_borrow(|script| script.origins.clone());
            assert_eq!(ran.len(), 1, "{case:?}: one callback ran");
            assert_eq!(
                (ran[0].inside, ran[0].submission, ran[0].status),
                (Call::Submit, Some(0), Some(0)),
                "{case:?}: the refused command's callback ran inside its submit with a success status"
            );
            assert_eq!(
                disk.witness().staged,
                1,
                "{case:?}: the callback staged its terminal inside the refused submit"
            );
            assert_eq!(
                disk.controller_event(),
                Some(ControllerEvent::Reset),
                "{case:?}: a terminal staged during a refused submit turns the driver gone"
            );
            let accepted = disk.witness().accepted;

            for token in 1..3 {
                assert_eq!(
                    submit_kind(&mut disk, kind, token, &mut page),
                    Err((RefusalReason::DeviceGone, None)),
                    "{case:?}: submit {token} after the refused one"
                );
                assert_eq!(
                    native_submits(),
                    1,
                    "{case:?}: submit {token} reaches no native call, so the freed record is not reused"
                );
                assert_eq!(count(submit_call(kind)), 1, "{case:?}: submit {token}");
                assert_eq!(
                    disk.witness().accepted,
                    accepted,
                    "{case:?}: the accepted count stays as the refused submit left it"
                );
            }
            // A submit of the other direction is refused the same way.
            let other = if kind == Kind::Read {
                Kind::Write
            } else {
                Kind::Read
            };
            assert_eq!(
                submit_kind(&mut disk, other, 3, &mut page),
                Err((RefusalReason::DeviceGone, None)),
                "{case:?}: a {other:?} after the refused submit"
            );
            assert_eq!(native_submits(), 1, "{case:?}");
            assert_eq!(disk.witness().accepted, accepted, "{case:?}");

            // The staged terminal is never certified: a pick polls nothing and delivers nothing.
            let mut out = Vec::with_capacity(2);
            disk.pick_completions(&mut CompletionSink::new(&mut out, 2));
            assert!(out.is_empty(), "{case:?}: a pick delivers {out:?}");
            assert_eq!(count(Call::Poll), 0, "{case:?}: a pick polls");
            assert_eq!(disk.witness().staged, 1, "{case:?}: held after the pick");

            // The first quiesce call starts the disable and proves nothing, so the terminal stays held.
            assert_eq!(disk.quiesce(), QuiesceStatus::Pending, "{case:?}");
            disk.pick_completions(&mut CompletionSink::new(&mut out, 2));
            assert!(out.is_empty(), "{case:?}: a pick delivers {out:?}");
            let witness = disk.witness();
            assert_eq!(
                (witness.staged, witness.stop.map(|stop| stop.proven)),
                (1, None),
                "{case:?}: held until the registers prove the stop"
            );
            assert_eq!(count(Call::Free), 0, "{case:?}: no free before the proof");
            assert_eq!(count(Call::Poll), 0, "{case:?}");

            // The register proof frees the qpair and discards the staging once.
            assert_eq!(disk.quiesce(), QuiesceStatus::Stopped, "{case:?}");
            let witness = disk.witness();
            assert_eq!(
                (
                    witness.accepted,
                    witness.staged,
                    witness.stop.map(|stop| stop.proven)
                ),
                (0, 0, Some(true)),
                "{case:?}: the proven stop leaves no record accepted or staged"
            );
            assert_eq!(
                count(Call::Free),
                1,
                "{case:?}: the proven stop frees the qpair"
            );
            assert_eq!(disk.quiesce(), QuiesceStatus::Stopped, "{case:?}");
            assert_eq!(
                count(Call::Free),
                1,
                "{case:?}: one qpair free, one discard"
            );
            disk.pick_completions(&mut CompletionSink::new(&mut out, 2));
            assert!(out.is_empty(), "{case:?}: a pick delivers {out:?}");
            assert_eq!(
                submit_kind(&mut disk, kind, 4, &mut page),
                Err((RefusalReason::DeviceGone, None)),
                "{case:?}: a stopped driver accepts nothing"
            );
            assert_eq!(native_submits(), 1, "{case:?}");
            assert_eq!(count(Call::Poll), 0, "{case:?}");
            assert_eq!(
                disk.controller_event(),
                Some(ControllerEvent::Reset),
                "{case:?}: the event outlives the stop"
            );
        }
    }
}

#[test]
fn a_refused_submit_that_runs_no_callback_leaves_the_driver_running_on_its_one_record() {
    for kind in [Kind::Read, Kind::Write] {
        for (rc, reason) in REFUSALS {
            let case = (kind, rc);
            let mut page = [0u8; 4096];
            let mut disk = one_record(&format!("scripted:plain-refusal-{kind:?}-{rc}"), &mut page);
            SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(rc));

            assert_eq!(
                submit_kind(&mut disk, kind, 0, &mut page),
                Err((reason, Some(-rc))),
                "{case:?}: the native refusal passes through with its code"
            );
            assert_eq!(native_submits(), 1, "{case:?}");
            assert_eq!(
                SCRIPT.with_borrow(|script| script.origins.len()),
                0,
                "{case:?}: a refused submit runs no callback"
            );
            let witness = disk.witness();
            assert_eq!(
                (witness.accepted, witness.staged),
                (0, 0),
                "{case:?}: the refusal frees its record and stages nothing"
            );
            assert_eq!(disk.controller_event(), None, "{case:?}: no event");

            // The driver is still running: the next submit reaches the native layer on the one record.
            assert_eq!(
                submit_kind(&mut disk, kind, 1, &mut page),
                Ok(()),
                "{case:?}"
            );
            assert_eq!(
                native_submits(),
                2,
                "{case:?}: the second submit reached the native layer"
            );
            assert_eq!(disk.witness().accepted, 1, "{case:?}");
            assert_eq!(
                submit_kind(&mut disk, kind, 2, &mut page),
                Err((RefusalReason::QueueFull, None)),
                "{case:?}: the one record is taken"
            );
            assert_eq!(native_submits(), 2, "{case:?}");

            let mut out = Vec::with_capacity(2);
            disk.pick_completions(&mut CompletionSink::new(&mut out, 2));
            assert_eq!(count(Call::Poll), 1, "{case:?}: the pick polls once");
            assert_eq!(out.len(), 1, "{case:?}: {out:?}");
            assert_eq!(
                (out[0].token, out[0].status),
                (CommandToken::from_raw(1), DeviceStatus::Nvme(0)),
                "{case:?}: the accepted command's completion"
            );
            let witness = disk.witness();
            assert_eq!((witness.accepted, witness.staged), (0, 0), "{case:?}");
            assert_eq!(disk.controller_event(), None, "{case:?}");

            assert_eq!(disk.quiesce(), QuiesceStatus::Pending, "{case:?}");
            assert_eq!(count(Call::Free), 0, "{case:?}");
            assert_eq!(disk.quiesce(), QuiesceStatus::Stopped, "{case:?}");
            assert_eq!(count(Call::Free), 1, "{case:?}: one qpair free");
            let witness = disk.witness();
            assert_eq!(
                (
                    witness.accepted,
                    witness.staged,
                    witness.stop.map(|stop| stop.proven)
                ),
                (0, 0, Some(true)),
                "{case:?}"
            );
        }
    }
}
