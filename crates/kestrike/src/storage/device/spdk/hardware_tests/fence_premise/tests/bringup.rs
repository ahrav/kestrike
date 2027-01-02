//! A writer's bring-up that fails, over the scripted driver: what the attach's failure policy of a fence
//! premise's side does with a refused attach, with a step that fails behind the attach and with a diagnostic
//! standard error refuses. Each case runs in a child of its own, since a bring-up that parks never returns.
//! The cases check the policy over the scripted stop and park; the bound volume's own attach runs on the cell
//! alone, and no scripted stop is a proof that a device's memory access ended.

use std::ffi::OsStr;
use std::time::{Duration, Instant};

use super::super::cases::tabled;
use super::custody::pipe_at_capacity;
use crate::native::{
    ArenaRegistration, Environment, RegistrationError, RegistrationStep, registration_tests,
};
use crate::storage::device::identify_tests::SERIAL;
use crate::storage::device::spdk::attach_tests::{CONFIG, configure, configure_with, script};
use crate::storage::device::spdk::connect;
use crate::storage::device::spdk::disk::{SpdkAttachError, SpdkConfig, SpdkDisk, attached};
use crate::storage::device::spdk::disk_tests::{Call, SCRIPT, Scripted, calls};
use crate::storage::device::spdk::hardware_tests::{
    Refused, Unready, arena_on, canaried, injection_installed, masks, readied,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{Disk, PoolKind, Released};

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
            assert!(
                reason.words.starts_with("map and verify: "),
                "{}",
                reason.words
            );
            assert!(
                !attached().contains(BDF),
                "the proven stop detached the controller"
            );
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
            assert!(clean.words.starts_with("attach: "), "{}", clean.words);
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

/// A refused attach that left no controller attached has its registration undone, and its failure says truly
/// what it kept. The attach refuses clean over a registered arena. With the undo taken, the failure is the
/// attach's own with nothing kept, and the arena releases whole: the registration's hold on it ended. With
/// the undo's first step refused by the script, the failure names the attach's error and the undo's, it is
/// kept, and the arena's release is refused for the one registration. A bring-up that dropped the registration
/// at the refusal would say that nothing was kept in both, with the arena held in both.
#[test]
fn a_refused_attach_undoes_its_registration_and_names_an_undo_that_failed() {
    in_child(
        "a_refused_attach_undoes_its_registration_and_names_an_undo_that_failed",
        || {
            let failure = format!("attach: {}", SpdkAttachError::Connect);
            let stops = Refused::Stops(WITHIN);
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let registration = registration_tests::registered(&env, &arena);
            let Err(clean) = readied(refuses, registration, stops) else {
                panic!("a refused attach fails the bring-up");
            };
            assert_eq!(
                (clean.words.as_str(), clean.kept),
                (failure.as_str(), false)
            );
            assert!(
                matches!(arena.release(), Ok(Released::Complete)),
                "the undone registration holds the arena no longer"
            );
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let registration = registration_tests::unregister_refused(&env, &arena);
            let Err(kept) = readied(refuses, registration, stops) else {
                panic!("a refused attach fails the bring-up");
            };
            let undo = RegistrationError {
                step: RegistrationStep::SpdkUnregister,
                code: Some(libc::EIO),
                page: None,
                retained: true,
            };
            let both = format!("{failure}; unregister: {undo:?}");
            assert_eq!((kept.words.as_str(), kept.kept), (both.as_str(), true));
            let held = arena.release().map_err(|blocked| blocked.registrations);
            assert_eq!(held.err(), Some(1), "the kept registration holds the arena");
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
            assert_eq!(clean.words, failure);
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
            const KEPT: &str = "0000:ab:12.0";
            let failure = format!("attach: {}", SpdkAttachError::Capture);
            let (holding, held) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let registration = registration_tests::registered(&env, &arena);
                SCRIPT.take();
                script(KEPT, SERIAL, 9);
                SCRIPT.with_borrow_mut(|script| {
                    script.namespace_data = None;
                    script.registers.extend(std::iter::repeat_n(masks(), 4096));
                });
                let attach = |registration: &mut ArenaRegistration<'_>| -> Attached {
                    let brief = SpdkConfig {
                        timeout_admin_us: 1,
                        slice: None,
                        ..CONFIG
                    };
                    let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
                    configure_with(KEPT, registration, brief, limits)
                };
                let parking = holding.clone();
                connect::HELD.set(Some(Box::new(move |why: &str| {
                    let detached = calls().contains(&Call::Detach);
                    parking.send(Some((why.to_owned(), detached))).unwrap();
                })));
                drop(readied(attach, registration, Refused::Stops(WITHIN)));
                holding.send(None).unwrap();
            });
            let kept = format!(
                "{failure}\nkestrike: the refused attach kept the controller attached with its stop unproven"
            );
            assert_eq!(held.recv_timeout(DEADLINE / 4), Ok(Some((kept, false))));
            assert!(attached().contains(KEPT));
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

/// The canary's step of a bring-up hands a refused buffer to the shared proven stop: with every read buffer of
/// the arena held behind an attach that passed, the canary's acquire is refused, the failure names that step
/// with nothing kept, and the controller is detached behind its proven disable.
#[test]
fn a_canary_whose_buffer_the_arena_refuses_ends_its_driver_through_the_proven_stop() {
    in_child(
        "a_canary_whose_buffer_the_arena_refuses_ends_its_driver_through_the_proven_stop",
        || {
            const BDF: &str = "0000:ab:0e.0";
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let registration = registration_tests::registered(&env, &arena);
            let held = readied(scripted(BDF), registration, Refused::Stops(WITHIN));
            let Ok(held) = held else {
                panic!("the bring-up attaches");
            };
            let taken = std::iter::from_fn(|| arena.acquire(PoolKind::ReadResponse).ok());
            let taken: Vec<_> = taken.collect();
            assert!(!taken.is_empty() && attached().contains(BDF));
            let Err(unready) = canaried(held, &arena, Refused::Stops(WITHIN)) else {
                panic!("a canary with no buffer fails the bring-up");
            };
            let named = unready.words.starts_with("the canary's buffer: ");
            assert!(named && !unready.kept, "{}", unready.words);
            assert!(
                !attached().contains(BDF),
                "the proven stop detached the controller"
            );
        },
    );
}

/// Whether the calling thread blocks the file size signal.
pub(super) fn blocks_the_file_size_signal() -> bool {
    let mut mask = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: with a null new set, `pthread_sigmask` only writes the calling thread's mask into `mask`, which
    // `sigismember` then reads.
    unsafe {
        let read = libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), mask.as_mut_ptr());
        assert_eq!(read, 0);
        libc::sigismember(mask.as_ptr(), libc::SIGXFSZ) == 1
    }
}

/// A diagnostic past the file size limit is a refused write, and no signal is delivered. Standard error is a
/// regular file at the process's file size limit, and the bring-up runs on a thread of its own that starts with
/// the file size signal at its default action and unblocked: there a write past the limit ends the process.
/// The bring-up passes both diagnostics and returns its driver with the signal blocked on its thread, the
/// driver stops clean, and the file took no byte.
#[test]
fn a_diagnostic_past_the_file_size_limit_is_a_refused_write_and_no_signal() {
    in_child(
        "a_diagnostic_past_the_file_size_limit_is_a_refused_write_and_no_signal",
        || {
            use std::io::{Seek, SeekFrom};
            use std::os::fd::AsFd;
            const LIMIT: u64 = 1 << 20;
            let dir = crate::scratch::own_dir(
                &crate::bind::fixture::temp_base(),
                "fence-premise-limit",
                0o700,
            );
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
            const BDF: &str = "0000:ab:13.0";
            let brought_up = || {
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
                    let stops = Refused::Stops(WITHIN);
                    let Ok((registration, disk)) = readied(scripted(BDF), registration, stops)
                    else {
                        panic!("the bring-up failed behind a diagnostic past the file size limit");
                    };
                    assert!(
                        blocks_the_file_size_signal(),
                        "the bring-up left the signal blocked on its thread"
                    );
                    assert!(connect::stop(disk, registration, WITHIN).is_ok());
                    assert!(!attached().contains(BDF));
                };
                std::thread::spawn(bring_up).join()
            };
            let ran = crate::exact_child::on_standard_error(at_limit.as_fd(), brought_up);
            let stops = ran.expect("the bring-up was joined");
            assert!(stops.is_ok(), "the bring-up failed past the limit");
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
                reason.words,
                "the table: refused; behind the proven disable, the controller stayed attached"
            );
        },
    );
}

/// The medium gate behind a production attach is held to the bit the attach returned and to a read the driver
/// refuses, and a gate that fails either reading ends its driver through the shared proven stop before the case
/// fails. Each driver is scripted and leased from a ready registration. The first holds an attach authority,
/// which closes the gate: its bit reads closed, its read of the first block is refused as `NotVerified`, and the
/// step hands the driver on, still attached. The second is the same driver with the attach's bit given as
/// open: the step fails on the bit. The third holds no authority and a range marked verified, so the driver
/// takes the read: the step fails on the read, which is outstanding at the stop. The fourth is given no
/// buffer for its read, every read buffer of the arena being held: the step fails on the read it could not
/// make. Each failure keeps nothing,
/// each controller is detached behind its proven disable, and every read buffer is back in the arena. A step
/// that asserted its readings would unwind with the controller attached, in the third run with the read's
/// buffer at the device.
#[test]
fn a_medium_gate_that_fails_a_reading_ends_its_driver_through_the_proven_stop() {
    in_child(
        "a_medium_gate_that_fails_a_reading_ends_its_driver_through_the_proven_stop",
        || {
            use crate::bind::AttachAuthority;
            use crate::failover::record::{Binding, LocalRecord};
            use crate::storage::device::spdk::disk_tests::limits;
            use crate::storage::device::spdk::hardware_tests::medium_gate_closed;
            use crate::storage::gate_fixture::own;
            const CLOSED: &str = "scripted:medium-gate-closed";
            const OPEN: &str = "scripted:medium-gate-open-at-the-attach";
            const TAKEN: &str = "scripted:medium-gate-read-taken";
            const UNGIVEN: &str = "scripted:medium-gate-no-buffer";
            let stops = Refused::Stops(WITHIN);
            let env = Environment::detached();
            let arena = arena_on(TestPlatform::heap(4096), 16, 5);
            let free = || arena.report(PoolKind::ReadResponse).free;
            let whole = free();
            // A driver leased from a ready registration, under an attach authority for the fixture's own pair
            // where `withheld`, built in memory, and else with its arena's first read range marked verified.
            let leased = |address: &str, withheld: bool| {
                let mut registration = registration_tests::ready(&env, &arena);
                SCRIPT.take();
                let queue = limits(8);
                let mut disk =
                    SpdkDisk::<Scripted>::scripted_leased(address, queue, &mut registration);
                if withheld {
                    let binding = Binding {
                        instance: "i-0123456789abcdef0".into(),
                        volume: "vol-0123456789abcdef0".into(),
                        attachment: "attach-1".into(),
                    };
                    let pair = own();
                    let exhid = || Some(pair.exhid.bytes());
                    let record = LocalRecord::fresh(binding, pair.key, exhid).unwrap();
                    let entry = crate::bind::mappings_tests::sample(None).nvme.unwrap();
                    disk.set_authority(AttachAuthority::of(record, entry));
                } else {
                    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
                    disk.mark_verified(probe.range(4096).unwrap());
                }
                (registration, disk)
            };
            let (registration, disk) = leased(CLOSED, true);
            let bit = disk.medium_withheld();
            let Ok((registration, disk)) =
                medium_gate_closed((registration, disk), &arena, bit, stops)
            else {
                panic!("a gate that reads closed twice passes");
            };
            assert!(bit && attached().contains(CLOSED) && free() == whole);
            assert!(connect::stop(disk, registration, WITHIN).is_ok());
            let Err(open) = medium_gate_closed(leased(OPEN, true), &arena, false, stops) else {
                panic!("a gate that read open at the attach fails the case");
            };
            let at_the_attach = "the medium gate: the attach left the medium gate open";
            assert_eq!((open.words.as_str(), open.kept), (at_the_attach, false));
            let Err(taken) = medium_gate_closed(leased(TAKEN, false), &arena, true, stops) else {
                panic!("a read the driver took fails the case");
            };
            let read = "the medium gate: the driver took a read before the volume's gate";
            assert_eq!((taken.words.as_str(), taken.kept), (read, false));
            let held = leased(UNGIVEN, true);
            let every = std::iter::from_fn(|| arena.acquire(PoolKind::ReadResponse).ok());
            let every: Vec<_> = every.collect();
            let Err(ungiven) = medium_gate_closed(held, &arena, true, stops) else {
                panic!("a read that is given no buffer fails the case");
            };
            let unmade = "the medium gate: the read before the volume's gate was not made: ";
            assert!(
                ungiven.words.starts_with(unmade) && !ungiven.kept,
                "{}",
                ungiven.words
            );
            drop(every);
            let detached = [OPEN, TAKEN, UNGIVEN]
                .iter()
                .all(|address| !attached().contains(*address));
            assert!(
                detached && free() == whole,
                "each proven stop detached its controller, and each read's buffer is back"
            );
        },
    );
}

/// The variable that tells a child of the case below what became of its refused registration's rollback:
/// `failed` or `taken`. Each child is given one of the two, so neither takes a value from the case's own
/// environment.
const ROLLBACK: &str = "KESTRIKE_FENCE_BRING_UP_ROLLBACK";

/// A case ends on a refused registration by that refusal's own `retained`. Each child's registration is
/// refused over the scripted port, and the child ends as the cases' one registration step ends a case. Where
/// the rollback failed too, the arena stays held and the environment's count raised: the failure is kept, and
/// the child ends by the abort with the failure on its standard error, whole, as its one line of that kind.
/// The control's rollback is taken: its failure kept nothing, and the child ends by its unwind. A step that
/// unwrapped the registration would end both children by an unwind, the first over an arena it left held.
#[test]
fn a_registration_whose_rollback_failed_ends_its_case_by_the_abort() {
    use crate::exact_child::{ExactChild, Outcome, entered, is_child, report};
    let tests = "storage::device::spdk::hardware_tests::fence_premise::tests::bringup";
    let name = "a_registration_whose_rollback_failed_ends_its_case_by_the_abort";
    let id = format!("{tests}::{name}");
    let refused = |retained: bool| {
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        registration_tests::refused(&env, &arena, retained)
    };
    if is_child(&id) {
        crate::exact_child::child_only();
        report(&entered(&id));
        let failed = std::env::var_os(ROLLBACK).as_deref() == Some(OsStr::new("failed"));
        let unready = Unready::unregistered(refused(failed));
        report(&format!("kept {}", unready.kept));
        unready.end("the child's registration failed")
    }
    let ended = |rollback: &str| {
        let child = ExactChild::spawn(&id, &[(ROLLBACK, OsStr::new(rollback))]);
        child
            .expect("the child starts")
            .finish(Instant::now() + DEADLINE)
    };
    let said = |lines: &[String], words: &str| lines.iter().any(|line| line.ends_with(words));
    let failure = |retained: bool| {
        let refused = refused(retained);
        assert_eq!(
            refused.retained, retained,
            "the premise: the script's refusal"
        );
        format!("the child's registration failed: register: {refused:?}")
    };
    let failed = ended("failed");
    let Outcome::Crashed {
        signal,
        stdout,
        stderr,
    } = &failed
    else {
        panic!("a registration that kept the arena ends its case by a signal: {failed:?}");
    };
    assert_eq!(*signal, libc::SIGABRT, "{failed:?}");
    assert!(
        said(stdout, "kept true") && stderr.contains(&failure(true)),
        "{failed:?}"
    );
    let taken = ended("taken");
    let Outcome::Failed { stdout, stderr, .. } = &taken else {
        panic!("a registration that kept nothing ends its case by its unwind: {taken:?}");
    };
    assert!(
        said(stdout, "kept false") && said(stderr, &failure(false)),
        "{taken:?}"
    );
}

/// The variable that tells a child of the case below what its script answers the stop's detach: `refused` or
/// `taken`. Each child is given one of the two, so neither takes a value from the case's own environment.
const DETACH: &str = "KESTRIKE_FENCE_BRING_UP_DETACH";

/// A stop that fails behind its proven disable is a failure of its own kind, and a case ends on it by an abort
/// with no panic ahead of it. Each child brings a writer's table up over the scripted driver on a grant that
/// leaves no write,
/// so the table's refusal hands its driver to the shared proven stop, and then ends as the cases on the bound
/// volume end a failed bring-up. Where the script refuses the stop's detach, the failure is of the kind that
/// may have kept its controller, in the standing words. The child says that failure once, through the bounded
/// line writer, and aborts: it ends by SIGABRT, its standard error holds the failure as one whole line, which
/// is the writer's, and no line of a panic, so the line is no panic hook's. An end that said nothing of its own
/// would leave that line out, and one that panicked ahead of its abort would add the hook's. The control's
/// detach is taken: its failure is not of that kind, and the
/// child ends by the unwind alone, as a failed case does, with the failure in its panic's line. The child's
/// body runs only in a process that was started as a one-case child: it ends in an abort.
#[test]
fn a_bring_up_whose_stop_failed_behind_its_proven_disable_ends_its_case_by_the_guards_abort() {
    use crate::exact_child::{ExactChild, Outcome, entered, is_child, report};
    let tests = "storage::device::spdk::hardware_tests::fence_premise::tests::bringup";
    let name =
        "a_bring_up_whose_stop_failed_behind_its_proven_disable_ends_its_case_by_the_guards_abort";
    let id = format!("{tests}::{name}");
    if is_child(&id) {
        crate::exact_child::child_only();
        const BDF: &str = "0000:ab:15.0";
        report(&entered(&id));
        let env = Environment::detached();
        let arena = arena_on(TestPlatform::heap(4096), 16, 5);
        let mut registration = registration_tests::ready(&env, &arena);
        let disk = scripted(BDF)(&mut registration).unwrap();
        if std::env::var_os(DETACH).as_deref() == Some(OsStr::new("refused")) {
            SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::ENOMEM));
        }
        let held = (registration, disk);
        let Err(unready) = tabled(held, &arena, (2, 2), Refused::Stops(WITHIN)) else {
            panic!("a grant that leaves no write is refused");
        };
        report(&format!("kept {}", unready.kept));
        unready.end("the child's bring-up failed")
    }
    let ended = |detach: &str| {
        let child = ExactChild::spawn(&id, &[(DETACH, OsStr::new(detach))]);
        child
            .expect("the child starts")
            .finish(Instant::now() + DEADLINE)
    };
    let held = |lines: &[String], words: &str| lines.iter().any(|line| line.ends_with(words));
    let failure = "the child's bring-up failed: the table: ReservationReserve";
    let kept = format!("{failure}; behind the proven disable, the controller stayed attached");
    let refused = ended("refused");
    let Outcome::Crashed {
        signal,
        stdout,
        stderr,
    } = &refused
    else {
        panic!("a failure of that kind ends its case by a signal: {refused:?}");
    };
    assert_eq!(*signal, libc::SIGABRT, "{refused:?}");
    assert!(
        held(stdout, "kept true") && stderr.contains(&kept),
        "{refused:?}"
    );
    let panicked = |line: &String| line.contains("panicked");
    assert!(
        !stderr.iter().any(panicked),
        "a kept failure ends with no panic ahead of its abort: {refused:?}"
    );
    let taken = ended("taken");
    let Outcome::Failed { stdout, stderr, .. } = &taken else {
        panic!("a failure with nothing kept ends its case by its unwind: {taken:?}");
    };
    assert!(
        held(stdout, "kept false") && held(stderr, failure),
        "{taken:?}"
    );
}

/// An injection that SPDK refuses ends its table and its registration through the shared proven stop, and the
/// case fails behind it with nothing attached. A scripted table holds no command, as a case's table holds none
/// at its injection's set-up. A set-up that SPDK answered with 0 hands the table and the registration on, with
/// the controller attached. One that SPDK answered with an error is a failure that names the code: the
/// controller is detached behind its proven disable and nothing is kept. Where the stop's detach is refused
/// behind that disable, the failure names both and is kept. A set-up that asserted its answer would unwind
/// with the controller attached.
#[test]
fn an_injection_spdk_refuses_ends_its_table_through_the_proven_stop() {
    in_child(
        "an_injection_spdk_refuses_ends_its_table_through_the_proven_stop",
        || {
            const REFUSED: &str = "0000:ab:16.0";
            const KEPT: &str = "0000:ab:17.0";
            let stops = Refused::Stops(WITHIN);
            let env = Environment::detached();
            let arena = arena_on(TestPlatform::heap(4096), 16, 5);
            let table_at = |bdf: &'static str| {
                let mut registration = registration_tests::ready(&env, &arena);
                let disk = scripted(bdf)(&mut registration).unwrap();
                let Ok((registration, table, _)) =
                    tabled((registration, disk), &arena, (3, 2), stops)
                else {
                    panic!("a grant of three beside two commands is taken");
                };
                (registration, table)
            };
            let Ok(installed) = injection_installed(0, table_at(REFUSED), stops) else {
                panic!("an injection that SPDK installed hands its table on");
            };
            assert!(attached().contains(REFUSED), "the table stays attached");
            let Err(refused) = injection_installed(-libc::ENOMEM, installed, stops) else {
                panic!("an injection that SPDK refused fails its case");
            };
            assert_eq!(
                (refused.words.as_str(), refused.kept),
                ("SPDK refused the injection: -12", false)
            );
            assert!(
                !attached().contains(REFUSED),
                "the proven stop detached the controller"
            );
            let held = table_at(KEPT);
            SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::ENOMEM));
            let Err(kept) = injection_installed(-libc::ENOMEM, held, stops) else {
                panic!("an injection that SPDK refused fails its case");
            };
            let both = "SPDK refused the injection: -12; behind the proven disable, the controller stayed \
                        attached";
            assert_eq!((kept.words.as_str(), kept.kept), (both, true));
        },
    );
}

/// The time the child of the case below has: the bound of one line several times over.
const ABORTS_WITHIN: Duration = Duration::from_secs(30);

/// A failure that kept native state ends its case where standard error takes nothing. The child's standard
/// error is a pipe at its capacity with its reading end open and unread, where a write neither returns nor
/// fails. The end says its line through the bounded writer, which gives the line up at the bound of a line,
/// and then aborts: the child ends by SIGABRT inside [`ABORTS_WITHIN`]. An end that panicked ahead of its
/// abort would stand in the panic hook's write to that pipe, with no bound, until the child's deadline.
#[test]
fn a_kept_failure_aborts_its_case_where_standard_error_takes_no_line() {
    use crate::exact_child::{ExactChild, Outcome, entered, is_child, report};
    use std::os::fd::AsRawFd;
    let tests = "storage::device::spdk::hardware_tests::fence_premise::tests::bringup";
    let name = "a_kept_failure_aborts_its_case_where_standard_error_takes_no_line";
    let id = format!("{tests}::{name}");
    if is_child(&id) {
        crate::exact_child::child_only();
        report(&entered(&id));
        let (reader, writer, _) = pipe_at_capacity();
        // SAFETY: both descriptors are open, and `dup2` only repoints descriptor 2.
        assert_eq!(unsafe { libc::dup2(writer.as_raw_fd(), 2) }, 2);
        // The reading end stays open for the child's life, so a write to the pipe waits and never fails.
        std::mem::forget(reader);
        let unready = Unready {
            words: "a stop failed behind its proven disable".to_owned(),
            kept: true,
        };
        unready.end("the child's case failed")
    }
    let child = ExactChild::spawn(&id, &[]).expect("the child starts");
    let ended = child.finish(Instant::now() + ABORTS_WITHIN);
    let Outcome::Crashed { signal, stdout, .. } = &ended else {
        panic!(
            "a kept failure ends its case by a signal where standard error takes nothing: {ended:?}"
        );
    };
    let entered = stdout.iter().any(|line| line.ends_with(&entered(&id)));
    assert!(entered && *signal == libc::SIGABRT, "{ended:?}");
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
            assert_eq!(reason.words, "the table: ReservationReserve");
            assert!(
                !attached().contains(REFUSED),
                "the proven stop detached the controller"
            );
            let mut registration = registration_tests::ready(&env, &arena);
            let disk = scripted(TAKEN)(&mut registration).unwrap();
            let granted = tabled((registration, disk), &arena, (3, 2), Refused::Stops(WITHIN));
            let (registration, table, in_flight) = match granted {
                Ok(tabled) => tabled,
                Err(reason) => panic!(
                    "a grant of three beside two commands is taken: {}",
                    reason.words
                ),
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
                Err(reason) => panic!(
                    "a grant of six beside four commands is taken: {}",
                    reason.words
                ),
            };
            assert_eq!((table.report().depth, in_flight), (6, 2));
            assert!(connect::stop_table(table, registration, WITHIN).is_ok());
            assert!(!attached().contains(BDF));
        },
    );
}
