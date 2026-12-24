//! A writer's bring-up that fails, over the scripted driver: what the attach's failure policy of a fence
//! premise's side does with a refused attach, with a step that fails behind the attach and with a diagnostic
//! standard error refuses. Each case runs in a child of its own, since a bring-up that parks never returns.
//! The cases check the policy over the scripted stop and park; the bound volume's own attach runs on the cell
//! alone, and no scripted stop is a proof that a device's memory access ended.

use std::time::Duration;

use super::super::cases::tabled;
use crate::native::{ArenaRegistration, Environment, registration_tests};
use crate::storage::device::identify_tests::SERIAL;
use crate::storage::device::spdk::attach_tests::{CONFIG, configure, configure_with, script};
use crate::storage::device::spdk::connect;
use crate::storage::device::spdk::disk::{SpdkAttachError, SpdkConfig, SpdkDisk, attached};
use crate::storage::device::spdk::disk_tests::{Call, SCRIPT, Scripted, calls};
use crate::storage::device::spdk::hardware_tests::{
    ParkOnUnwind, RAW, Refused, arena_on, masks, readied, scripted_volume, shut,
};
use crate::storage::owner_fixture::{TestPlatform, heap_storage_on};
use crate::storage::{Disk, PoolKind};

/// The patience of a stop that is to be proven.
const WITHIN: Duration = Duration::from_secs(5);
/// How long behind a bring-up's start a case reads whether it returned.
const PARKED_FOR: Duration = Duration::from_secs(1);
/// The time a case's child has.
const DEADLINE: Duration = Duration::from_secs(120);

fn in_child(name: &str, body: fn()) {
    let tests = "storage::device::spdk::hardware_tests::fence_premise::tests::bringup";
    crate::exact_child::run(&format!("{tests}::{name}"), DEADLINE, body);
}

/// Scripts a controller at `bdf` on this thread and returns the attach of it, which leases its device from the
/// registration it is given.
fn scripted(
    bdf: &'static str,
) -> impl FnOnce(&mut ArenaRegistration<'_>) -> Result<SpdkDisk<'static, Scripted>, SpdkAttachError>
{
    SCRIPT.take();
    script(bdf, SERIAL, 9);
    move |registration| configure(bdf, registration)
}

type Attached = Result<SpdkDisk<'static, Scripted>, SpdkAttachError>;

/// An attach that fails and leaves nothing attached.
fn refuses<'l>(_: &mut ArenaRegistration<'_>) -> Result<SpdkDisk<'l, Scripted>, SpdkAttachError> {
    Err(SpdkAttachError::Connect)
}

/// Points this process's standard error at `/dev/full`, where every write fails.
fn refuse_standard_error() {
    use std::os::fd::AsRawFd;
    let full = std::fs::OpenOptions::new().write(true).open("/dev/full");
    // SAFETY: both descriptors are open, and `dup2` only repoints descriptor 2.
    assert_eq!(unsafe { libc::dup2(full.unwrap().as_raw_fd(), 2) }, 2);
}

/// A step that fails behind the attach hands the driver and its registration to the shared proven stop: the
/// registration is mapped already, so the map behind the attach is refused, the failure names that step, and
/// the controller is detached behind its proven disable.
#[test]
fn a_step_that_fails_behind_the_attach_ends_its_driver_through_the_proven_stop() {
    in_child(
        "a_step_that_fails_behind_the_attach_ends_its_driver_through_the_proven_stop",
        || {
            const BDF: &str = "0000:ab:0a.0";
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let registration = registration_tests::ready(&env, &arena);
            let Err(reason) = readied(scripted(BDF), registration, Refused::Stops(WITHIN)) else {
                panic!("a refused map fails the bring-up");
            };
            assert!(reason.starts_with("map and verify: "), "{reason}");
            assert!(
                !attached().contains(BDF),
                "the proven stop detached the controller"
            );
        },
    );
}

#[test]
fn a_step_that_fails_under_the_unwinding_policy_unwinds_only_behind_the_proven_stop() {
    in_child(
        "a_step_that_fails_under_the_unwinding_policy_unwinds_only_behind_the_proven_stop",
        || {
            const STOPPED: &str = "0000:ab:0e.0";
            const KEPT: &str = "0000:ab:0f.0";
            let unwound = std::thread::spawn(|| {
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let registration = registration_tests::ready(&env, &arena);
                drop(readied(
                    scripted(STOPPED),
                    registration,
                    Refused::Unwinds(WITHIN),
                ));
            })
            .join();
            let reason = unwound.expect_err("a refused map fails the bring-up");
            let reason = reason.downcast_ref::<String>().expect("the failure's text");
            assert!(reason.starts_with("map and verify: "), "{reason}");
            assert!(
                !attached().contains(STOPPED),
                "the proven stop detached the controller ahead of the unwind"
            );

            let (holding, held) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let registration = registration_tests::ready(&env, &arena);
                let attach = scripted(KEPT);
                SCRIPT.with_borrow_mut(|script| {
                    script.registers.extend(std::iter::repeat_n(masks(), 4096));
                });
                let parking = holding.clone();
                connect::HELD.set(Some(Box::new(move |why: &str| {
                    let detached = calls().contains(&Call::Detach);
                    parking.send(Some((why.to_owned(), detached))).unwrap();
                })));
                drop(readied(
                    attach,
                    registration,
                    Refused::Unwinds(Duration::ZERO),
                ));
                holding.send(None).unwrap();
            });
            let unproven = "the controller's stop stayed unproven".to_owned();
            assert_eq!(held.recv_timeout(DEADLINE / 4), Ok(Some((unproven, false))));
            assert!(attached().contains(KEPT));
        },
    );
}

#[test]
fn a_case_that_unwinds_under_the_parking_guard_parks_and_one_that_returns_does_not() {
    in_child(
        "a_case_that_unwinds_under_the_parking_guard_parks_and_one_that_returns_does_not",
        || {
            let ran = |unwinds: bool| {
                let (holding, held) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let parking = holding.clone();
                    connect::HELD.set(Some(Box::new(move |why: &str| {
                        parking.send(Some(why.to_owned())).unwrap();
                    })));
                    let guard = ParkOnUnwind;
                    assert!(!unwinds, "a check of the case failed");
                    drop(guard);
                    holding.send(None).unwrap();
                });
                held.recv_timeout(DEADLINE / 4)
            };
            assert_eq!(ran(false), Ok(None), "a case that returns parks nothing");
            let parked = "a hardware case unwound with its controller attached".to_owned();
            assert_eq!(ran(true), Ok(Some(parked)));
        },
    );
}

#[test]
fn a_volume_s_shut_that_unwinds_parks_inside_the_shut_and_one_that_returns_detaches() {
    in_child(
        "a_volume_s_shut_that_unwinds_parks_inside_the_shut_and_one_that_returns_detaches",
        || {
            const RETURNED: &str = "scripted:shut-returned";
            const UNWOUND: &str = "scripted:shut-unwound";
            let ran = |address: &'static str, unwinds: bool| {
                let (holding, held) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let (env, arena) = (
                        Environment::detached(),
                        arena_on(TestPlatform::heap(4096), 16, 5),
                    );
                    let mut registration = registration_tests::ready(&env, &arena);
                    let storage = heap_storage_on(RAW, 3 * 16384);
                    let volume =
                        scripted_volume(&storage, &arena, &mut registration, address, |_| {});
                    if unwinds {
                        Scripted::on_disconnect(Box::new(|| panic!("the disconnect unwound")));
                    }
                    let parking = holding.clone();
                    connect::HELD.set(Some(Box::new(move |why: &str| {
                        let detached = calls().contains(&Call::Detach);
                        parking.send(Some((why.to_owned(), detached))).unwrap();
                    })));
                    shut(volume, registration);
                    holding.send(None).unwrap();
                });
                held.recv_timeout(DEADLINE / 4)
            };
            assert_eq!(
                ran(RETURNED, false),
                Ok(None),
                "a shut that returns parks nothing"
            );
            assert!(
                !attached().contains(RETURNED),
                "the shut that returned detached its controller"
            );
            let parked = "a hardware case unwound with its controller attached".to_owned();
            assert_eq!(ran(UNWOUND, true), Ok(Some((parked, false))));
            assert!(attached().contains(UNWOUND));
        },
    );
}

/// An attach that fails with nothing attached returns its failure, and one that fails with its controller
/// attached parks: [`PARKED_FOR`] later that bring-up has not returned and its controller is still attached.
#[test]
fn an_attach_that_fails_clean_returns_and_one_that_kept_its_controller_parks() {
    in_child(
        "an_attach_that_fails_clean_returns_and_one_that_kept_its_controller_parks",
        || {
            const KEPT: &str = "0000:ab:0b.0";
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let registration = registration_tests::registered(&env, &arena);
            let Err(clean) = readied(refuses, registration, Refused::Stops(WITHIN)) else {
                panic!("a refused attach fails the bring-up");
            };
            assert!(clean.starts_with("attach: "), "{clean}");
            let kept = std::thread::spawn(|| {
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let registration = registration_tests::registered(&env, &arena);
                let attach = scripted(KEPT);
                let keeps = |registration: &mut ArenaRegistration<'_>| {
                    std::mem::forget(attach(registration)?);
                    Err(SpdkAttachError::Connect)
                };
                drop(readied::<Scripted>(
                    keeps,
                    registration,
                    Refused::Stops(WITHIN),
                ));
            });
            std::thread::sleep(PARKED_FOR);
            assert!(
                !kept.is_finished(),
                "the bring-up returned with its controller attached"
            );
            assert!(attached().contains(KEPT));
        },
    );
}

/// An attach whose own rollback detach is refused leaves its lease counted by its own code, and the bring-up
/// parks. The scripted controller gives no namespace data, so the attach fails its capture behind the lease it
/// took. With the rollback's detach taken, that failure returns as a value and nothing stays attached. With
/// the script refusing that detach, the attach leaves its address attached and its lease counted, no driver is
/// forgotten, and the bring-up parks in the connect module's hold. The case reads the park through that
/// module's held hook, on the bring-up's own thread: the hold's words name the attach's failure and the
/// controller it kept.
#[test]
fn an_attach_whose_rollback_detach_is_refused_parks_in_the_hold_with_its_lease_counted() {
    in_child(
        "an_attach_whose_rollback_detach_is_refused_parks_in_the_hold_with_its_lease_counted",
        || {
            const CLEAN: &str = "0000:ab:10.0";
            const KEPT: &str = "0000:ab:11.0";
            let failure = format!("attach: {}", SpdkAttachError::Capture);
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let registration = registration_tests::registered(&env, &arena);
            let attach = scripted(CLEAN);
            SCRIPT.with_borrow_mut(|script| script.namespace_data = None);
            let Err(clean) = readied(attach, registration, Refused::Stops(WITHIN)) else {
                panic!("an attach with no namespace data fails the bring-up");
            };
            assert_eq!(clean, failure);
            assert!(
                !attached().contains(CLEAN),
                "the rollback's detach removed the address"
            );
            let (holding, held) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let registration = registration_tests::registered(&env, &arena);
                let attach = scripted(KEPT);
                SCRIPT.with_borrow_mut(|script| {
                    script.namespace_data = None;
                    script.detach.push_back(-libc::ENOMEM);
                });
                connect::HELD.set(Some(Box::new(move |why: &str| {
                    holding.send(why.to_owned()).unwrap();
                })));
                drop(readied(attach, registration, Refused::Stops(WITHIN)));
            });
            let kept = format!(
                "{failure}\nkestrike: the refused attach kept the controller attached behind a refused detach"
            );
            assert_eq!(held.recv_timeout(DEADLINE / 4), Ok(kept));
            assert!(attached().contains(KEPT));
        },
    );
}

#[test]
fn an_attach_whose_rollback_leaves_its_stop_unproven_parks_in_the_hold_with_its_lease_counted() {
    in_child(
        "an_attach_whose_rollback_leaves_its_stop_unproven_parks_in_the_hold_with_its_lease_counted",
        || {
            let failure = format!("attach: {}", SpdkAttachError::Capture);
            let kept = format!(
                "{failure}\nkestrike: the refused attach kept the controller attached with its stop unproven"
            );
            let rows = [
                (Refused::Stops(WITHIN), "0000:ab:12.0"),
                (Refused::Unwinds(WITHIN), "0000:ab:12.1"),
            ];
            for (refused, bdf) in rows {
                let (holding, held) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                    let registration = registration_tests::registered(&env, &arena);
                    SCRIPT.take();
                    script(bdf, SERIAL, 9);
                    SCRIPT.with_borrow_mut(|script| {
                        script.namespace_data = None;
                        script.registers.extend(std::iter::repeat_n(masks(), 4096));
                    });
                    let attach = |registration: &mut ArenaRegistration<'_>| -> Attached {
                        let brief = SpdkConfig {
                            timeout_admin_us: 1,
                            ..CONFIG
                        };
                        let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
                        configure_with(bdf, registration, brief, limits)
                    };
                    let parking = holding.clone();
                    connect::HELD.set(Some(Box::new(move |why: &str| {
                        let detached = calls().contains(&Call::Detach);
                        parking.send(Some((why.to_owned(), detached))).unwrap();
                    })));
                    drop(readied(attach, registration, refused));
                    holding.send(None).unwrap();
                });
                assert_eq!(
                    held.recv_timeout(DEADLINE / 4),
                    Ok(Some((kept.clone(), false))),
                    "{bdf}"
                );
                assert!(attached().contains(bdf), "{bdf}");
            }
        },
    );
}

/// A diagnostic that standard error refuses is dropped: with every write to standard error failing, the
/// bring-up passes both diagnostics and returns its driver, which then stops clean.
#[test]
fn a_diagnostic_standard_error_refuses_is_dropped_and_the_bring_up_goes_on() {
    in_child(
        "a_diagnostic_standard_error_refuses_is_dropped_and_the_bring_up_goes_on",
        || {
            const BDF: &str = "0000:ab:0c.0";
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let registration = registration_tests::registered(&env, &arena);
            let attach = scripted(BDF);
            refuse_standard_error();
            let Ok((registration, disk)) = readied(attach, registration, Refused::Stops(WITHIN))
            else {
                panic!("the bring-up failed behind a refused diagnostic");
            };
            assert!(connect::stop(disk, registration, WITHIN).is_ok());
            assert!(!attached().contains(BDF));
        },
    );
}

/// Whether the calling thread blocks the file size signal.
fn blocks_the_file_size_signal() -> bool {
    let mut mask = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: with a null new set, `pthread_sigmask` only writes the calling thread's mask into `mask`, which
    // `sigismember` then reads.
    unsafe {
        let read = libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), mask.as_mut_ptr());
        assert_eq!(read, 0);
        libc::sigismember(mask.as_ptr(), libc::SIGXFSZ) == 1
    }
}

/// A diagnostic past the file size limit is a refused write and no signal. Standard error is a regular file at
/// the process's file size limit, and each bring-up runs on a thread of its own that starts with the file size
/// signal at its default action and unblocked: there a write past the limit ends the process. Under either
/// failure policy the bring-up passes both diagnostics and returns its driver with the signal blocked on its
/// thread, the driver stops clean, and the file took no byte.
#[test]
fn a_diagnostic_past_the_file_size_limit_is_a_refused_write_and_no_signal() {
    in_child(
        "a_diagnostic_past_the_file_size_limit_is_a_refused_write_and_no_signal",
        || {
            use std::io::{Seek, SeekFrom};
            use std::os::fd::AsFd;
            const LIMIT: u64 = 1 << 20;
            let dir = crate::scratch::own_dir(&std::env::temp_dir(), "fence-premise-limit", 0o700);
            let mut at_limit = std::fs::File::create(dir.join("standard-error")).unwrap();
            at_limit.set_len(LIMIT).unwrap();
            assert_eq!(at_limit.seek(SeekFrom::End(0)).unwrap(), LIMIT);
            let limit = libc::rlimit {
                rlim_cur: LIMIT,
                rlim_max: LIMIT,
            };
            // SAFETY: `SIG_DFL` selects the kernel's default action for the file size signal alone, and
            // `setrlimit` reads `limit`.
            unsafe {
                assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_DFL), libc::SIG_ERR);
                assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit), 0);
            }
            let brought_up = |bdf: &'static str, refused: Refused| {
                let bring_up = move || {
                    let signal = crate::net::serving::only(libc::SIGXFSZ);
                    // SAFETY: `signal` is an initialized set, a null old mask is valid, and the call changes
                    // the mask of this thread alone, which holds no pending signal.
                    let unblocked = unsafe {
                        libc::pthread_sigmask(libc::SIG_UNBLOCK, &signal, std::ptr::null_mut())
                    };
                    assert_eq!(unblocked, 0);
                    assert!(
                        !blocks_the_file_size_signal(),
                        "the premise: the bring-up starts with the signal unblocked"
                    );
                    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                    let registration = registration_tests::registered(&env, &arena);
                    let Ok((registration, disk)) = readied(scripted(bdf), registration, refused)
                    else {
                        panic!("the bring-up failed behind a diagnostic past the file size limit");
                    };
                    assert!(
                        blocks_the_file_size_signal(),
                        "the bring-up left the signal blocked on its thread"
                    );
                    assert!(connect::stop(disk, registration, WITHIN).is_ok());
                    assert!(!attached().contains(bdf));
                };
                std::thread::spawn(bring_up).join()
            };
            let ran = crate::exact_child::on_standard_error(at_limit.as_fd(), || {
                [
                    brought_up("0000:ab:12.0", Refused::Unwinds(WITHIN)),
                    brought_up("0000:ab:13.0", Refused::Stops(WITHIN)),
                ]
            });
            let [unwinds, stops] = ran.expect("both bring-ups were joined");
            assert!(
                unwinds.is_ok() && stops.is_ok(),
                "a bring-up failed past the limit"
            );
            let taken = std::fs::metadata(dir.join("standard-error")).unwrap().len();
            assert_eq!(taken, LIMIT, "the diagnostics added no byte to the file");
            std::fs::remove_dir_all(&dir).unwrap();
        },
    );
}

/// A stop that failed behind its proven disable is named beside the step that failed, so the bring-up reads as
/// a failure of both: the table's refusal hands its driver to the stop, whose detach the script refuses.
#[test]
fn a_failure_of_the_stop_behind_its_proven_disable_is_named_beside_the_step() {
    in_child(
        "a_failure_of_the_stop_behind_its_proven_disable_is_named_beside_the_step",
        || {
            const BDF: &str = "0000:ab:0d.0";
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let mut registration = registration_tests::ready(&env, &arena);
            let disk = scripted(BDF)(&mut registration).unwrap();
            SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::ENOMEM));
            let held = (disk, registration);
            let reason = Refused::Stops(WITHIN).stopped("the table: refused".to_owned(), held);
            assert_eq!(
                reason,
                "the table: refused; behind the proven disable, the controller stayed attached"
            );
        },
    );
}

/// A stop whose disable stays unproven within the patience parks the failed bring-up: [`PARKED_FOR`] later it
/// has not returned, and its controller is still attached under the registration it holds.
#[test]
fn a_stop_that_stays_unproven_parks_the_failed_bring_up_with_its_controller() {
    in_child(
        "a_stop_that_stays_unproven_parks_the_failed_bring_up_with_its_controller",
        || {
            const BDF: &str = "0000:ab:0e.0";
            let parked = std::thread::spawn(|| {
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let registration = registration_tests::ready(&env, &arena);
                let attach = scripted(BDF);
                let (enabled, _) = masks();
                let unproven = std::iter::repeat_n((enabled, 0), 1 << 10);
                SCRIPT.with_borrow_mut(|script| script.registers.extend(unproven));
                drop(readied(
                    attach,
                    registration,
                    Refused::Stops(Duration::ZERO),
                ));
            });
            std::thread::sleep(PARKED_FOR);
            assert!(
                !parked.is_finished(),
                "the bring-up returned with its disable unproven"
            );
            assert!(attached().contains(BDF));
        },
    );
}

/// An attach whose grant leaves no write beside the reservation commands ends through the table's refusal and
/// the proven stop, and no writer starts over it. The scripted driver's reservation share is two commands, and
/// the arena's reservation pool holds the share's two buffers, each as long as a Report of the driver's limits,
/// so the pool refuses no table here. A grant of two is then refused by the table for its depth: the table
/// hands its driver back, and the controller is detached behind its proven disable. The control is a grant of
/// three, which is a table three deep that keeps one write in flight and then stops clean.
#[test]
fn a_grant_that_leaves_no_write_is_the_tables_refusal_and_ends_through_the_proven_stop() {
    in_child(
        "a_grant_that_leaves_no_write_is_the_tables_refusal_and_ends_through_the_proven_stop",
        || {
            const REFUSED: &str = "0000:ab:0f.0";
            const TAKEN: &str = "0000:ab:14.0";
            let env = Environment::detached();
            let arena = arena_on(TestPlatform::heap(4096), 16, 5);
            let mut registration = registration_tests::ready(&env, &arena);
            let disk = scripted(REFUSED)(&mut registration).unwrap();
            let limits = disk.reservation_limits();
            let limits = limits.expect("the scripted driver runs reservation commands");
            let pool = arena.report(PoolKind::Reservation);
            assert_eq!(limits.commands(), 2);
            assert!(
                pool.free >= 2 && pool.buffer_len >= limits.report_bytes(),
                "the premise: the pool holds the share's buffers, {pool:?}"
            );
            let held = (registration, disk);
            let Err(reason) = tabled(held, &arena, (2, 2), Refused::Stops(WITHIN)) else {
                panic!("a grant that leaves no write is refused");
            };
            assert_eq!(reason, "the table: ReservationReserve");
            assert!(
                !attached().contains(REFUSED),
                "the proven stop detached the controller"
            );
            let mut registration = registration_tests::ready(&env, &arena);
            let disk = scripted(TAKEN)(&mut registration).unwrap();
            let granted = tabled((registration, disk), &arena, (3, 2), Refused::Stops(WITHIN));
            let (registration, table, in_flight) = match granted {
                Ok(tabled) => tabled,
                Err(reason) => panic!("a grant of three beside two commands is taken: {reason}"),
            };
            assert_eq!((table.report().depth, in_flight), (3, 1));
            assert!(connect::stop_table(table, registration, WITHIN).is_ok());
            assert!(!attached().contains(TAKEN));
        },
    );
}

/// A grant that leaves room beside the reservation commands gives the writer a table as deep as the grant, and
/// as many writes in flight as the grant holds beside those commands: six commands granted beside four of the
/// reservation steps are a table six deep that keeps two writes in flight. The arena holds the reservation
/// buffers the table reserves, and the table then stops clean.
#[test]
fn a_grant_beside_the_reservation_commands_is_the_count_of_writes_in_flight() {
    in_child(
        "a_grant_beside_the_reservation_commands_is_the_count_of_writes_in_flight",
        || {
            const BDF: &str = "0000:ab:10.0";
            let arena = arena_on(TestPlatform::heap(4096), 16, 5);
            let env = Environment::detached();
            let mut registration = registration_tests::ready(&env, &arena);
            let disk = scripted(BDF)(&mut registration).unwrap();
            let held = (registration, disk);
            let granted = tabled(held, &arena, (6, 4), Refused::Stops(WITHIN));
            let (registration, table, in_flight) = match granted {
                Ok(tabled) => tabled,
                Err(reason) => panic!("a grant of six beside four commands is taken: {reason}"),
            };
            assert_eq!((table.report().depth, in_flight), (6, 2));
            assert!(connect::stop_table(table, registration, WITHIN).is_ok());
            assert!(!attached().contains(BDF));
        },
    );
}
