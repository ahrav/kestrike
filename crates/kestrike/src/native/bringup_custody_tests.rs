//! The native stages' close stage and a hosted start's custody of its
//! network function: the custody ends where the driver's close consumed the
//! port, and stands where the close was refused and the port handed back.

use std::sync::Arc;

use super::super::dataplane::claim;
use super::super::dataplane_tests::{bound, host, mappings};
use super::super::ena::{EnaPort, PortReading, Unclosed};
use super::super::env::Environment;
use super::super::pci::{Command, Function};
use super::super::pci_tests::{Dir, command_at};
use super::super::registration_tests::{Recorder, new_arena, ready, watchdog};
use super::{Native, Stages};
use crate::bind::{Host, VFIO};
use crate::storage::test_platform::TestPlatform;

/// The command register of a function as a probe leaves it, with bus mastering on, and with bus mastering off.
const LIVE: u16 = 0x0406;
const QUIET: u16 = 0x0402;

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
        let open = |_: &Host, _: &str| Command::file_backed(&register.0);
        let mut stages = Native::default();
        let claimed = claim(&host, &recorded, open).expect("the function is claimed");
        stages.custody.claim(claimed);
        let reading = PortReading::Port(c"net_ena".to_owned(), eni.mac);
        stages.custody.record(reading);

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
