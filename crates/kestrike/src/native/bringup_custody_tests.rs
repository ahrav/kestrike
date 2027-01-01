//! The native stages' close and finish stages and a hosted start's custody
//! of its network function: the custody ends where the driver's close
//! consumed the port and where the environment's finish returned `Ok`, and
//! stands where the close was refused and the port handed back, and where
//! the finish failed.

use std::sync::Arc;

use super::super::dataplane::claim;
use super::super::dataplane_tests::{bound, host, mappings};
use super::super::ena::{EnaPort, PortReading, Unclosed};
use super::super::env::{Environment, Unfinished};
use super::super::pci::{Command, Function};
use super::super::pci_tests::{Dir, command_at};
use super::super::registration_tests::{Recorder, new_arena, ready, watchdog};
use super::{Native, Stages};
use crate::bind::{Host, Mappings, VFIO};
use crate::storage::test_platform::TestPlatform;

/// The command register of a function as a probe leaves it, with bus mastering on, and with bus mastering off.
const LIVE: u16 = 0x0406;
const QUIET: u16 = 0x0402;

/// Native stages that hold a claim of the scripted function whose command register stands in `register`, with control of it shown by one reading of the recorded port.
fn controlling(host: &Host, recorded: &Mappings, register: &Dir) -> Native {
    let open = |_: &Host, _: &str| Command::file_backed(&register.0);
    let mut stages = Native::default();
    let claimed = claim(host, recorded, open).expect("the function is claimed");
    stages.custody.claim(claimed);
    let mac = recorded.eni.as_ref().unwrap().eni.mac;
    let reading = PortReading::Port(c"net_ena".to_owned(), mac);
    stages.custody.record(reading);
    stages
}

/// A detached environment with one registration live, whose finish refuses ahead of either finalizer.
fn registered() -> Environment {
    let env = Environment::detached();
    env.registered();
    env
}

/// The refusal of a finish of [`registered`], which ran no finalizer.
fn refused() -> Result<(), Unfinished> {
    registered().finish_with(&watchdog(), |_| {
        unreachable!("a refused finish finalizes nothing")
    })
}

/// SHOWN CONTROL at the port's close: the native stages' close stage ends a
/// hosted start's custody of its network function where the driver's close
/// consumed the port, whatever its status, and leaves it standing where the
/// close was refused and the port handed back. Each row gives the stages a
/// claim of a scripted function whose register reads bus mastering on, and
/// one reading of the recorded port, which shows control. The custody is
/// then read by what a caller of the stages observes, the stop of the
/// function: where the custody stands it clears bus mastering and reads the
/// clear back, and where it has ended it reads the register once, writes
/// nothing and fails on a register that reads bus mastering on.
///
/// The case rejects a close stage that ends the custody behind a clean
/// close alone: behind a failed driver close such a stage leaves the
/// custody standing, and the stop then writes the register of a function
/// that no port of the environment holds. The refused close is the control:
/// it shows that the custody stood ahead of each close.
#[test]
fn the_native_close_stage_ends_the_custody_where_the_driver_s_close_consumed_the_port() {
    let (env, arena) = (Environment::detached(), new_arena());
    let (host, root) = host();
    let recorded = mappings(false);
    let eni = &recorded.eni.as_ref().unwrap().eni;
    bound(&host, &eni.bdf, VFIO);
    let own = Dir::new(QUIET, None);
    let rows = [
        ("a clean close", Some(0), false),
        ("a failed driver close", Some(-libc::EIO), false),
        ("a refused close", None, true),
    ];
    for (what, status, stands) in rows {
        let register = Dir::new(LIVE, Some(false));
        let mut stages = controlling(&host, &recorded, &register);

        let registration = ready(&env, &arena);
        let function = Function::file_backed(&own.0).unwrap();
        let supervisor = Arc::new(Recorder::new());
        let port = EnaPort::detached(function, None, registration.id(), true, supervisor)
            .driver_close(move || status.unwrap_or(0));
        let undone = registration.unregister(&watchdog()).unwrap();
        // A close on another registration's undo proof is refused and hands the port back.
        let other = ready(&env, &arena).unregister(&watchdog()).unwrap();
        let proof = if status.is_some() { &undone } else { &other };
        let closed = Stages::<TestPlatform>::close_port(&mut stages, port, proof);
        let handed_back = matches!(closed, Err(Unclosed::Refused(_)));
        assert_eq!(handed_back, status.is_none(), "{what}: the port");
        assert_eq!(closed.is_ok(), status == Some(0), "{what}: the close");

        let shown = Stages::<TestPlatform>::stop_function(&mut stages);
        let left = if stands { QUIET } else { LIVE };
        assert_eq!(shown.is_ok(), stands, "{what}: the stop of the function");
        assert_eq!(command_at(&register.0), Some(left), "{what}: the register");
    }
    let _ = std::fs::remove_dir_all(root);
}

/// SHOWN CONTROL at the environment's finish: a finish that returned `Ok`
/// ends a hosted start's custody of its network function, and a finish that
/// failed leaves it standing. Each row gives the stages a claim and a
/// reading that shows control, as the close's case does, then one answer of
/// a finish, and reads the custody by the stop of the function. The first
/// two rows give the custody's judgment of a finish an `Ok` and a refusal.
/// The last runs the native stages' finish stage over a detached
/// environment with a registration live, which refuses ahead of either
/// finalizer.
///
/// No row runs the native stage to an `Ok`, since such a finish runs the
/// native finalizers, which are sound only behind an initialization that a
/// detached environment never made, so the stage's hand of an `Ok` to the
/// judgment is held by reading.
///
/// The case rejects a judgment that ends the custody behind no finish, under
/// which a stop asked behind a finished environment writes the register of
/// a function that no port of the environment holds; a judgment that ends
/// it behind a finish that failed; and a native finish stage that ends it
/// whatever its finish answered.
#[test]
fn a_finish_ends_the_custody_where_it_returned_ok_and_leaves_it_standing_where_it_failed() {
    type Finish = fn(&mut Native) -> Result<(), Unfinished>;
    let (host, root) = host();
    let recorded = mappings(false);
    bound(&host, &recorded.eni.as_ref().unwrap().eni.bdf, VFIO);
    let rows: [(&str, Finish, bool); 3] = [
        (
            "the judgment of a finish that returned `Ok`",
            |stages| stages.custody.finished(Ok(())),
            false,
        ),
        (
            "the judgment of a finish that failed",
            |stages| stages.custody.finished(refused()),
            true,
        ),
        (
            "the native finish stage, refused",
            |stages| Stages::<TestPlatform>::finish(stages, registered(), &watchdog()),
            true,
        ),
    ];
    for (what, finish, stands) in rows {
        let register = Dir::new(LIVE, Some(false));
        let mut stages = controlling(&host, &recorded, &register);

        let finished = finish(&mut stages);
        assert_eq!(finished.is_err(), stands, "{what}: the finish's answer");

        let stopped = Stages::<TestPlatform>::stop_function(&mut stages);
        let left = if stands { QUIET } else { LIVE };
        assert_eq!(stopped.is_ok(), stands, "{what}: the stop of the function");
        assert_eq!(command_at(&register.0), Some(left), "{what}: the register");
    }
    let _ = std::fs::remove_dir_all(root);
}

/// The native stages say that they hold a claim from where their custody
/// took one, and not ahead of it: the release reads this to tell a start
/// whose caller claimed its network function, whose port's stop stage asks
/// the claim's own stop and makes no stop of the allowed functions, from one
/// that claimed nothing. The case rejects native stages that never say so,
/// under which a hosted start's release would run the stop of the allowed
/// functions under its claim, and ones that always do.
#[test]
fn the_native_stages_say_they_hold_a_claim_once_their_custody_took_one() {
    let (host, root) = host();
    let recorded = mappings(false);
    bound(&host, &recorded.eni.as_ref().unwrap().eni.bdf, VFIO);
    let register = Dir::new(LIVE, None);
    let open = |_: &Host, _: &str| Command::file_backed(&register.0);
    let mut stages = Native::default();
    assert!(!Stages::<TestPlatform>::claims(&stages), "ahead of a claim");
    let claimed = claim(&host, &recorded, open).expect("the function is claimed");
    stages.custody.claim(claimed);
    assert!(Stages::<TestPlatform>::claims(&stages), "behind the claim");
    let _ = std::fs::remove_dir_all(root);
}
