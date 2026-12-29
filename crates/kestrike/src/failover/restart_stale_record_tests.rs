//! A restart whose attach refused the binding's record holds with that refusal as its cause.
//!
//! The attach refuses a mappings record that it cannot hold to the running host with `SpdkAttachError::Stale`,
//! ahead of its device lock and of its connect. A record of another boot is one such record, as a reboot
//! leaves it in a state directory that it keeps, and the storage case
//! `a_restart_over_a_standing_mappings_file_of_another_boot_holds_with_the_stale_record_as_its_driver_cause`
//! runs a restart's own attach over one. The case here starts at that error: it runs `Restart::run` over the
//! in-memory store through a [`Fencer`] whose connect returns it, as the host's recovery runs the restart, and
//! reads what the hold carries:
//!
//! - the cause: the refusal prints as the restart's driver check with a driver condition of its own. The ready
//!   step's check, which a transport failure ends with as well, names no cause, so a restart that passed over
//!   the refused record and failed at its ready step fails this judgment;
//! - DEVICE-FAILURE-HOLD: no flip, the step-1 target as the recovery hint and no bump, since a refused record
//!   is host-local state and shows no volume loss;
//! - no park: the incarnation ends with the held restart's final status, which the host builds for a hold
//!   alone;
//! - the report's labels: the entry of that status reads the check `driver` and the next step `hold`, which
//!   the alarm row `hold-device` lists.
//!
//! A premise is what the run needs to be the case at all; its assertion says `premise`.

use super::report::tests::kebab;
use super::report::{Ended, Phase};
use super::restart::tests::{restart, sample, shard_now, shard_record, store, volume_record};
use super::retire::Target;
use crate::host::HostGate;
use crate::host::cause::Cause;
use crate::host::fencer::Fencer;
use crate::storage::SpdkAttachError;
use crate::storage::device::connect::{ConnectError, Connected};
use crate::storage::gate_fixture::{Reserving, Ticking, arena, limits};
use crate::storage::store_tests::client;
use std::cell::Cell;

#[test]
fn a_restart_behind_a_record_of_another_boot_holds_with_its_cause_in_the_driver_check() {
    let record = shard_record(4);
    let store = store(record, volume_record());
    let (arena, clock, connects) = (arena(), Ticking::default(), Cell::new(0));
    let connect = || -> Connected<Reserving> {
        connects.set(connects.get() + 1);
        Err(ConnectError::Attach(SpdkAttachError::Stale))
    };
    let mut fencer = Fencer::new(&HostGate::qualified(), connect, limits(), &arena, &clock);
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap_err();
    assert_eq!(
        connects.get(),
        1,
        "premise: the restart passed its records and ran the connect once"
    );

    assert_eq!(
        Cause::Restart(refused.check.clone()).to_string(),
        "restart::Check::Driver driver=StaleRecord",
        "the hold names the refused record as its cause"
    );
    let target = Target::of(&record);
    assert_eq!(
        (refused.flip, refused.recovery),
        (None, Some(target)),
        "DEVICE-FAILURE-HOLD: no flip, and the step-1 target as the recovery hint"
    );
    assert_eq!(shard_now(&store), record, "DEVICE-FAILURE-HOLD: no bump");

    let run = crate::host::link::tests::run(7);
    let last = crate::host::agent::tests::refused_final(&record, run, refused.check);
    assert_eq!(
        (last.phase, last.ended),
        (Phase::Held, Some(Ended::Held)),
        "the incarnation ends held, with no park"
    );
    let entry = last
        .entry
        .expect("premise: the final status carries an entry");
    assert_eq!(
        (
            entry.recovery.check.map(kebab),
            entry.recovery.next.map(kebab)
        ),
        (Some("driver".to_owned()), Some("hold".to_owned())),
        "the report's entry reads the labels the alarm row `hold-device` lists"
    );
}
