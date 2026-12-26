use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use super::super::acceptance::{Unjudged, claimed, exit_status};
use super::super::bound::{
    Attaching, Recorded, SPDK, conclude, drain, recorded, release, soak_status,
};
use super::super::output::Sink;
use super::{heap_storage_on, remove, shipped, state};
use crate::failover::records::Reach;
use crate::native::{Environment, registration_tests};
use crate::soak::SoakFailure;
use crate::storage::device::connect::{HELD, stop, stop_table};
use crate::storage::device::{
    Call, Live, SpdkAttachError, calls, recorded_attach, recorded_serving_attach,
    scripted_attached, scripted_registers, scripted_table,
};
use crate::storage::{MetadataOutcome, Named, Provenance, SpdkConfig};

const READS: usize = 4096;

const BRIEF: SpdkConfig = SpdkConfig {
    timeout_admin_us: 1,
    ..SPDK
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Ended {
    Parked {
        why: String,
        disconnects: usize,
        detaches: usize,
    },
    Returned {
        refused: Result<(), String>,
        leases: u32,
    },
}

fn made(call: Call) -> usize {
    calls().iter().filter(|&&made| made == call).count()
}

fn attached_once(bdf: &'static str, live: Live, unproven: bool, config: SpdkConfig) -> Ended {
    let (ending, ended) = mpsc::channel();
    std::thread::spawn(move || {
        let parking = ending.clone();
        HELD.set(Some(Box::new(move |why: &str| {
            let parked = Ended::Parked {
                why: why.to_owned(),
                disconnects: made(Call::Disconnect),
                detaches: made(Call::Detach),
            };
            parking.send(parked).unwrap();
        })));
        let setup = recorded_attach(0, live, bdf);
        if unproven {
            (0..READS).for_each(|_| scripted_registers(false));
        }
        let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut steps = shipped(&setup, &nvme);
        let mut registration = registration_tests::ready(&env, &arena);
        let refused = steps.attach(&mut registration, config).map(drop);
        let leases = registration.devices();
        ending.send(Ended::Returned { refused, leases }).unwrap();
    });
    ended
        .recv_timeout(Duration::from_secs(30))
        .expect("the attach parks or returns")
}

#[test]
fn the_shipped_attach_parks_behind_a_rollback_that_keeps_its_controller_and_names_how() {
    crate::exact_child::run(
        "soak::bound_tests::doors_tests::the_shipped_attach_parks_behind_a_rollback_that_keeps_its_controller_and_names_how",
        Duration::from_secs(120),
        || {
            let refusal = format!("attach: {}", SpdkAttachError::HostIdMismatch);
            let kept = "kestrike: the refused attach kept the controller attached";

            assert_eq!(
                attached_once("0000:5c:1b.4", Live::Recorded, false, SPDK),
                Ended::Returned {
                    refused: Err(refusal.clone()),
                    leases: 0,
                },
                "a rollback whose registers read disabled and whose detach answers 0"
            );
            assert!(!scripted_attached("0000:5c:1b.4"));

            assert_eq!(
                attached_once("0000:5c:1b.5", Live::Recorded, true, BRIEF),
                Ended::Parked {
                    why: format!("{refusal}\n{kept} with its stop unproven"),
                    disconnects: 1,
                    detaches: 0,
                },
                "a rollback whose registers read enabled and ready"
            );
            assert!(scripted_attached("0000:5c:1b.5"));

            assert_eq!(
                attached_once("0000:5c:1b.6", Live::DetachRefused, false, SPDK),
                Ended::Parked {
                    why: format!("{refusal}\n{kept} behind a refused detach"),
                    disconnects: 1,
                    detaches: 1,
                },
                "a rollback whose detach is refused behind the proven disable"
            );
            assert!(scripted_attached("0000:5c:1b.6"));
        },
    );
}

#[test]
fn the_status_prints_the_remedy_of_the_run_s_own_reach() {
    let receipt = Path::new("receipt");
    for outcome in [
        MetadataOutcome::BlankDevice,
        MetadataOutcome::FormatMismatch,
    ] {
        let failure = SoakFailure::Metadata { outcome };
        let (single, shared) = (
            failure.remedy(Reach::Instance),
            failure.remedy(Reach::Shared),
        );
        assert_ne!(
            single, shared,
            "premise: {outcome:?} has an act for each reach"
        );
        for (reach, act) in [
            (Reach::Instance, single),
            (Reach::Attached, single),
            (Reach::Shared, shared),
        ] {
            let (status, lines) = soak_status(Ok(Some((failure, reach))), receipt);
            let lines = lines.expect("a failed run prints its lines");
            let remedy = lines
                .lines()
                .find_map(|line| line.strip_prefix("kestrike-soak: remedy: "));
            assert_eq!((status, remedy), (1, Some(act)), "{outcome:?} {reach:?}");
        }
    }
}

#[test]
fn a_teardown_error_behind_a_recorded_failure_goes_to_standard_error_as_one_notice() {
    crate::exact_child::run(
        "soak::bound_tests::doors_tests::a_teardown_error_behind_a_recorded_failure_goes_to_standard_error_as_one_notice",
        Duration::from_secs(120),
        || {
            use std::os::fd::AsFd;
            let dir = state("teardown-notice");
            let log = dir.join("standard-error");
            let file = std::fs::File::create(&log).unwrap();
            let failure = Some(SoakFailure::Inconclusive);
            let outcome = crate::exact_child::on_standard_error(file.as_fd(), || {
                conclude(Ok(failure), Err("finalize: Blocked".to_owned()))
            });
            let printed = std::fs::read_to_string(&log).unwrap();
            std::fs::remove_file(&log).unwrap();
            remove(&dir);
            assert_eq!(outcome.ok(), Some(Ok(failure)));
            assert_eq!(printed, "soak: finalize: Blocked\n");
        },
    );
}

struct Refusing;

impl Sink for Refusing {
    fn print(&mut self, _: String) -> std::io::Result<()> {
        Err(std::io::ErrorKind::StorageFull.into())
    }
}

#[test]
fn a_refused_claim_whose_print_fails_ends_undelivered_at_exit_3() {
    crate::exact_child::run(
        "soak::bound_tests::doors_tests::a_refused_claim_whose_print_fails_ends_undelivered_at_exit_3",
        Duration::from_secs(120),
        || {
            const BDF: &str = "0000:5c:1b.7";
            let setup = recorded_attach(0, Live::Recorded, BDF);
            let Recorded {
                instance,
                boot,
                nvme,
            } = recorded(setup.host(), &setup.lock).unwrap();
            let provenance = Provenance {
                instance: &instance,
                boot: &boot,
            };
            let device = Named::of(&nvme).unwrap();
            std::fs::write(setup.host().pci(BDF).join("device"), "0x0011\n").unwrap();
            let ended = claimed(setup.host(), provenance, device, &mut Refusing)
                .err()
                .expect("another device at the address refuses the claim");
            assert!(matches!(ended, Err(Unjudged::Undelivered(_))), "{ended:?}");
            assert_eq!(exit_status(ended).0, 3);
        },
    );
}

#[test]
fn a_table_still_unquiesced_at_its_patience_parks_the_table_stop_and_names_the_table() {
    crate::exact_child::run(
        "soak::bound_tests::doors_tests::a_table_still_unquiesced_at_its_patience_parks_the_table_stop_and_names_the_table",
        Duration::from_secs(120),
        || {
            let (ending, ended) = mpsc::channel();
            std::thread::spawn(move || {
                let parking = ending.clone();
                HELD.set(Some(Box::new(move |why: &str| {
                    parking.send(Some(why.to_owned())).unwrap();
                })));
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let mut registration = registration_tests::ready(&env, &arena);
                let (table, _read) = scripted_table(&arena, &mut registration);
                drop(stop_table(table, registration, Duration::ZERO));
                ending.send(None).unwrap();
            });
            assert_eq!(
                ended.recv_timeout(Duration::from_secs(30)),
                Ok(Some("the fencer's table stayed unquiesced".to_owned())),
                "a table that holds a read the device has not answered"
            );
        },
    );
}

#[test]
fn an_arena_whose_registration_stands_is_reported_held_and_not_released() {
    crate::exact_child::run(
        "soak::bound_tests::doors_tests::an_arena_whose_registration_stands_is_reported_held_and_not_released",
        Duration::from_secs(120),
        || {
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            std::mem::forget(registration_tests::ready(&env, &arena));
            let released = release(arena);
            assert!(
                released
                    .as_ref()
                    .is_err_and(|held| held.starts_with("the arena stayed held: registrations 1,")),
                "{released:?}"
            );
            std::mem::forget(env);
        },
    );
}

#[test]
fn a_storage_whose_forgotten_reader_stays_claimed_does_not_drain() {
    crate::exact_child::run(
        "soak::bound_tests::doors_tests::a_storage_whose_forgotten_reader_stays_claimed_does_not_drain",
        Duration::from_secs(60),
        || {
            let mut storage = heap_storage_on(512 << 10, 64 << 10);
            std::mem::forget(storage.register().unwrap());
            let drained = drain(&mut storage);
            assert!(
                drained
                    .as_ref()
                    .is_err_and(|blocked| blocked.starts_with("close service: ")),
                "{drained:?}"
            );
        },
    );
}

#[test]
fn a_stop_whose_registers_never_read_disabled_parks_at_its_patience_and_names_the_stop() {
    crate::exact_child::run(
        "soak::bound_tests::doors_tests::a_stop_whose_registers_never_read_disabled_parks_at_its_patience_and_names_the_stop",
        Duration::from_secs(120),
        || {
            const BDF: &str = "0000:5c:1b.3";
            let (ending, ended) = mpsc::channel();
            std::thread::spawn(move || {
                let parking = ending.clone();
                HELD.set(Some(Box::new(move |why: &str| {
                    let parked = (why.to_owned(), made(Call::Detach));
                    parking.send(Some(parked)).unwrap();
                })));
                let setup = recorded_serving_attach(BDF);
                let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let mut steps = shipped(&setup, &nvme);
                let mut registration = registration_tests::ready(&env, &arena);
                let disk = steps
                    .attach(&mut registration, SPDK)
                    .expect("the attach of a serving controller");
                (0..READS).for_each(|_| scripted_registers(false));
                drop(stop(disk, registration, Duration::from_micros(1)));
                ending.send(None).unwrap();
            });
            assert_eq!(
                ended.recv_timeout(Duration::from_secs(30)),
                Ok(Some((
                    "the controller's stop stayed unproven".to_owned(),
                    0
                ))),
                "(the park's reason, the detaches made)"
            );
            assert!(scripted_attached(BDF));
        },
    );
}
