use std::cell::Cell;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::bound::{
    Attaching, BoundConfig, CHUNK, OBJECT_RIGHTS, SMOKE_BOUND, SPDK, admit, arena_with, attach,
    attach_and_drive, conclude, core_below, current_cpu, drain, drive, early_exit,
    inspection_arena, recovery, release, shape_admitted, storage, storage_config, storage_indexed,
};
use super::stepped::{Stepped, Trace};
use super::store::session;
use super::store::tests::{remove, state};
use super::{
    Closed, Inconclusive, SMOKE, STEPS_PER_WINDOW, STORE_DIR, Soak, SoakConfig, SoakFailure,
};
use crate::bind::{DeviceKind, NvmeBinding, OwnerLock};
use crate::failover::bounds::Bounds;
use crate::native::{
    ArenaRegistration, Capacity, Environment, Memlock, RegistrationStep, registration_tests,
};
use crate::net::serving::Serving;
use crate::storage::Phase;
use crate::storage::device::connect::HELD;
use crate::storage::device::sim::{
    QuiesceMode, SimConfig, SimControl, SimDisk, media, sim_attached,
};
use crate::storage::device::{
    Call, DeviceAcceptance, Operation, ReservationLimits, SpdkAttachError, calls, cell_cpus_of,
    scripted_attached, scripted_device_commanded, scripted_registers, scripted_silent,
    scripted_silent_over, scripted_writes,
};
use crate::storage::gate_fixture::{self, PickEvent, Reserving, gate_log, reserving};
use crate::storage::owner_fixture::{
    Device, TestPlatform, arena_on, heap_storage_on, last_read, set_clock, storage_over,
    write_tokens,
};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::test_platform::{Fail, Log, Op};
use crate::storage::volume_fixture::{attached, config_for, facts_for};
use crate::storage::{
    AttachShape, BufferArena, CommandToken, CpuSet, Disk, Native, OsCode, PoolKind, Region,
    RegisterError, RetainedMapping, ServingAuthority, SpdkDisk, Storage,
};

const EBS: AttachShape = AttachShape::expected(crate::bind::DeviceKind::Ebs, 8192);

const QUICK_BOUND: BoundConfig = BoundConfig {
    clock_wait: Duration::ZERO,
    ..SMOKE_BOUND
};

const PATIENT: SoakConfig = SoakConfig {
    patience: Duration::from_secs(5),
    ..SMOKE
};

fn gate_commands() -> [usize; 3] {
    let recorded = calls();
    [Call::Register, Call::Acquire, Call::Report]
        .map(|command| recorded.iter().filter(|call| **call == command).count())
}

/// Valid serving bounds for runs that end before the volume attaches.
fn serving() -> Bounds {
    Bounds::new(3, 1, 1000, 10, 100, 0).unwrap()
}

#[test]
fn a_run_whose_gate_never_completes_submits_register_and_ends_never_serving() {
    crate::exact_child::run(
        "soak::bound_tests::a_run_whose_gate_never_completes_submits_register_and_ends_never_serving",
        Duration::from_secs(120),
        never_serving_run,
    );
}

fn never_serving_run() {
    assert_eq!(
        silent_gate_outcome(PATIENT),
        Ok(Some(SoakFailure::NeverServing))
    );
}

/// A SIGTERM closes the run even when its notice cannot be written: with
/// the signal pending before the first step and standard error refusing
/// every write, the run still ends `Interrupted` with the controller stopped
/// and detached and the storage drained. A notice printed with `eprintln!`
/// panics there, before the close.
#[test]
fn a_sigterm_ends_the_run_interrupted_when_standard_error_refuses_the_notice() {
    crate::exact_child::run(
        "soak::bound_tests::a_sigterm_ends_the_run_interrupted_when_standard_error_refuses_the_notice",
        Duration::from_secs(120),
        || {
            let _serving = crate::net::serving::Serving::start(Duration::from_secs(600));
            refuse_standard_error();
            // SAFETY: raises SIGTERM on this thread, whose handler `Serving::start` installed.
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
            assert_eq!(
                silent_gate_outcome(PATIENT),
                Ok(Some(SoakFailure::Interrupted))
            );
        },
    );
}

/// With SIGTERM pending before the first step, the run ends `Interrupted` and writes exactly one line containing
/// `SIGTERM` to standard error. That line starts with `soak: close requested by SIGTERM after `.
#[test]
fn a_sigterm_closes_the_run_behind_one_notice_that_starts_close_requested_by_sigterm_after() {
    crate::exact_child::run(
        "soak::bound_tests::a_sigterm_closes_the_run_behind_one_notice_that_starts_close_requested_by_sigterm_after",
        Duration::from_secs(120),
        || {
            use std::os::fd::AsFd;
            let dir = state("close-notice");
            let log = dir.join("standard-error");
            let file = fs::File::create(&log).unwrap();
            let _serving = crate::net::serving::Serving::start(Duration::from_secs(600));
            // SAFETY: raises SIGTERM on this thread, whose handler `Serving::start` installed.
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
            let outcome = crate::exact_child::on_standard_error(file.as_fd(), || {
                silent_gate_outcome(PATIENT)
            });
            assert_eq!(outcome.ok(), Some(Ok(Some(SoakFailure::Interrupted))));
            let printed = fs::read_to_string(&log).unwrap();
            let notices: Vec<&str> = printed
                .lines()
                .filter(|line| line.contains("SIGTERM"))
                .collect();
            assert!(
                matches!(notices[..], [line] if line.starts_with("soak: close requested by SIGTERM after ")),
                "{printed}"
            );
            fs::remove_file(&log).unwrap();
            remove(&dir);
        },
    );
}

const BANNER: &str = "owner serving until 600s or SIGTERM, SIGINT, SIGHUP\n";

fn terminal_defaults() {
    for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
        crate::exact_child::default_action(signal);
    }
}

fn piped_standard_error() -> (
    std::os::fd::OwnedFd,
    std::io::PipeReader,
    std::io::PipeWriter,
) {
    use std::os::fd::{AsFd, AsRawFd};
    let saved = std::io::stderr().as_fd().try_clone_to_owned().unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    // SAFETY: `writer` keeps the source descriptor open during `dup2`; the redirection affects descriptor 2 in
    // the child process.
    assert_eq!(unsafe { libc::dup2(writer.as_raw_fd(), 2) }, 2);
    (saved, reader, writer)
}

fn filled(writer: &mut std::io::PipeWriter, held: usize) -> usize {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    // SAFETY: `writer` is a live pipe descriptor, and `F_GETPIPE_SZ` reads its capacity.
    let capacity = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETPIPE_SZ) };
    let capacity = usize::try_from(capacity).expect("the pipe states its capacity");
    writer.write_all(&vec![b'.'; capacity - held]).unwrap();
    let mut full = libc::pollfd {
        fd: writer.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    // SAFETY: `full` is one initialized `pollfd`, which `poll` reads and writes.
    let ready = unsafe { libc::poll(&raw mut full, 1, 0) };
    assert_eq!(ready, 0, "premise: the pipe is at its capacity");
    capacity - held
}

fn drained(
    saved: std::os::fd::OwnedFd,
    mut reader: std::io::PipeReader,
    writer: std::io::PipeWriter,
) -> Vec<u8> {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    // SAFETY: `saved` is a live descriptor this function owns, and `dup2` repoints descriptor 2 at it.
    assert_eq!(unsafe { libc::dup2(saved.as_raw_fd(), 2) }, 2);
    drop(writer);
    let mut held = Vec::new();
    reader.read_to_end(&mut held).unwrap();
    held
}

#[test]
fn a_sigterm_closes_the_run_where_standard_error_is_a_pipe_that_filled_behind_the_banner_and_nobody_reads()
 {
    crate::exact_child::run(
        "soak::bound_tests::a_sigterm_closes_the_run_where_standard_error_is_a_pipe_that_filled_behind_the_banner_and_nobody_reads",
        Duration::from_secs(120),
        || {
            terminal_defaults();
            let (saved, reader, mut writer) = piped_standard_error();
            let serving = super::bound::announced(Serving::installed(), Duration::from_secs(600));
            filled(&mut writer, BANNER.len());
            // SAFETY: `raise` targets the calling thread after `announced` installs the process's SIGTERM handler.
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
            let (done, ended) = std::sync::mpsc::channel();
            let run = std::thread::spawn(move || {
                let _ = done.send(silent_gate_outcome(PATIENT));
            });
            let outcome = ended.recv_timeout(Duration::from_secs(30));
            let held = drained(saved, reader, writer);
            assert_eq!(
                outcome,
                Ok(Ok(Some(SoakFailure::Interrupted))),
                "the close notice ends at its bound, and the run records the interrupt, stops its controller \
                 and drains"
            );
            run.join().unwrap();
            let (banner, filler) = held.split_at(BANNER.len());
            assert_eq!(banner, BANNER.as_bytes(), "the banner keeps its bytes");
            assert!(
                filler.iter().all(|byte| *byte == b'.'),
                "the close notice the bound ended left no byte in the pipe"
            );
            drop(serving);
        },
    );
}

#[test]
fn the_environment_s_native_log_ends_at_the_notice_s_bound_where_standard_error_is_a_full_pipe_nobody_reads()
 {
    crate::exact_child::run(
        "soak::bound_tests::the_environment_s_native_log_ends_at_the_notice_s_bound_where_standard_error_is_a_full_pipe_nobody_reads",
        Duration::from_secs(120),
        || {
            let (saved, reader, mut writer) = piped_standard_error();
            filled(&mut writer, 0);
            let (done, started) = std::sync::mpsc::channel();
            let owner = std::thread::spawn(move || {
                let began = std::time::Instant::now();
                let env = super::bound::started(|log| {
                    log.push_str(&"EAL: a line of the native log\n".repeat(4096));
                    Ok(Environment::detached())
                });
                let _ = done.send((env.is_ok(), began.elapsed()));
            });
            let waited = started.recv_timeout(Duration::from_secs(30));
            let filler = drained(saved, reader, writer);
            owner.join().unwrap();
            let (initialized, waited) = waited.expect("the start ends at the notice's bound");
            assert!(
                initialized && waited < Duration::from_secs(10),
                "the start returns its environment behind a log of 122,880 bytes that no reader takes: {waited:?}"
            );
            assert!(
                filler.iter().all(|byte| *byte == b'.'),
                "the notice the bound ended left no byte in the pipe"
            );
        },
    );
}

#[test]
fn the_serving_banner_ends_at_its_bound_where_standard_error_is_a_full_pipe_nobody_reads() {
    crate::exact_child::run(
        "soak::bound_tests::the_serving_banner_ends_at_its_bound_where_standard_error_is_a_full_pipe_nobody_reads",
        Duration::from_secs(120),
        || {
            let (saved, reader, mut writer) = piped_standard_error();
            filled(&mut writer, 0);
            let (done, announced) = std::sync::mpsc::channel();
            let (release, held) = std::sync::mpsc::channel::<()>();
            let owner = std::thread::spawn(move || {
                let began = std::time::Instant::now();
                let serving =
                    super::bound::announced(Serving::installed(), Duration::from_secs(600));
                let _ = done.send(began.elapsed());
                let _ = held.recv();
                drop(serving);
            });
            let waited = announced.recv_timeout(Duration::from_secs(30));
            let filler = drained(saved, reader, writer);
            let waited = waited.expect("the banner's write ends at its bound");
            assert!(
                waited >= Duration::from_secs(1),
                "the banner had its one second: {waited:?}"
            );
            assert!(
                filler.iter().all(|byte| *byte == b'.'),
                "the banner the bound ended left no byte in the pipe"
            );
            drop(release);
            owner.join().unwrap();
        },
    );
}

const GATE_ADDRESS: &str = "scripted:soak-authority";

/// Drives a 50 ms run under `config` whose controller samples enabled and
/// ready and whose device never answers the gate, and returns its outcome,
/// having checked the controller stopped and detached and the storage drained.
fn silent_gate_outcome(config: SoakConfig) -> Result<Option<SoakFailure>, String> {
    const ADDRESS: &str = GATE_ADDRESS;
    let env = Environment::detached();
    let arena = serving_arena();
    let mut storage = smoke_storage();
    let mut registration = registration_tests::registered(&env, &arena);
    let mut disk = granting(ADDRESS, &mut registration);
    disk.set_authority(crate::bind::authority_tests::prepared());
    serve(&mut disk);
    scripted_registers(false);
    let bound = BoundConfig {
        run: Duration::from_millis(50),
        ..QUICK_BOUND
    };
    let registers = usize::from(!Serving::requested());
    let (outcome, _watchdog) = drive(
        &mut storage,
        &arena,
        registration,
        disk,
        config,
        (serving(), crate::storage::next_session()),
        &bound,
        Vec::new(),
    )
    .expect("the controller stopped, so the run hands its outcome and watchdog back");
    assert_eq!(
        gate_commands(),
        [registers, 0, 0],
        "the gate's one Register reached the device unless a stop stood ahead of the run, and no Acquire or Report followed it"
    );
    assert!(!scripted_attached(ADDRESS));
    assert_eq!(storage.phase(), Phase::Drained);
    outcome
}

/// A controller that reads enabled and ready with a fatal status is refused at the run's sample, ahead of the
/// map, the verify and the reservation enable. The run ends with the controller's error and no reservation
/// command reached the device: a run that took the unsampled controller on would attach its volume, whose gate
/// sends a Register. The teardown still proves the stop, detaches the controller and drains the storage. The
/// run reads the process-wide close request and parks its thread when a stop stays unproven, so the case runs
/// in a child process of its own.
#[test]
fn a_controller_that_reports_a_fatal_status_ends_the_run_ahead_of_its_first_reservation_command() {
    crate::exact_child::run(
        "soak::bound_tests::a_controller_that_reports_a_fatal_status_ends_the_run_ahead_of_its_first_reservation_command",
        Duration::from_secs(120),
        || {
            const ADDRESS: &str = "scripted:soak-fatal-status";
            let (env, arena) = (Environment::detached(), serving_arena());
            let mut storage = smoke_storage();
            let mut registration = registration_tests::registered(&env, &arena);
            let mut disk = granting(ADDRESS, &mut registration);
            disk.set_authority(crate::bind::authority_tests::prepared());
            serve(&mut disk);
            scripted_registers(true);
            let bound = BoundConfig {
                run: Duration::from_millis(50),
                ..QUICK_BOUND
            };
            let (outcome, _watchdog) = drive(
                &mut storage,
                &arena,
                registration,
                disk,
                PATIENT,
                (serving(), crate::storage::next_session()),
                &bound,
                Vec::new(),
            )
            .expect("the controller stopped, so the run hands its outcome and watchdog back");
            let error = outcome.expect_err("the sample refused the controller");
            assert!(error.starts_with("controller: "), "{error}");
            assert!(
                !scripted_device_commanded(),
                "no reservation command reached the device"
            );
            assert!(
                !scripted_attached(ADDRESS),
                "the proven teardown detached the controller"
            );
            assert_eq!(storage.phase(), Phase::Drained);
        },
    );
}

/// A patience no stop can meet: the first quiesce only starts the disable,
/// so the stop is unproven when the patience has passed.
const IMPATIENT: SoakConfig = SoakConfig {
    patience: Duration::from_nanos(1),
    ..SMOKE
};

const PARKED_FOR: Duration = Duration::from_secs(3);

/// Points this process's standard error at `/dev/full`, where every write
/// fails with `ENOSPC`.
fn refuse_standard_error() {
    use std::os::fd::AsRawFd;
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    // SAFETY: both descriptors are open, and `dup2` only repoints descriptor 2.
    assert_eq!(unsafe { libc::dup2(full.as_raw_fd(), 2) }, 2);
}

/// A stop that stays unproven parks the run with the controller attached
/// even when the hold notice cannot be written: the child's standard error
/// refuses every write, its run's volume close stays unproven within the
/// patience, and [`PARKED_FOR`] later the run has not ended and its
/// controller is still attached. A notice printed with `eprintln!` panics
/// there, and the run unwinds instead of parking.
#[test]
fn a_stop_that_stays_unproven_parks_the_run_when_standard_error_cannot_be_written() {
    crate::exact_child::run(
        "soak::bound_tests::a_stop_that_stays_unproven_parks_the_run_when_standard_error_cannot_be_written",
        Duration::from_secs(120),
        || {
            refuse_standard_error();
            let (parked, park) = std::sync::mpsc::channel();
            let run = std::thread::spawn(move || {
                HELD.set(Some(Box::new(move |why: &str| {
                    let _ = parked.send((why.to_owned(), gate_commands()));
                })));
                silent_gate_outcome(IMPATIENT)
            });
            assert_eq!(
                park.recv_timeout(Duration::from_secs(60)),
                Ok(("the volume's stop stayed unproven".to_owned(), [1, 0, 0])),
                "the run parks at its volume's close, behind the gate's Register"
            );
            std::thread::sleep(PARKED_FOR);
            assert!(!run.is_finished(), "the run ended instead of parking");
            assert!(
                scripted_attached(GATE_ADDRESS),
                "the parked run keeps its controller attached"
            );
        },
    );
}

const PARK_ACT: &str = "kestrike-soak: remedy: this process is parked and still holds the device's commands: send it no signal, start no run, release, bind or zeroing on this host, keep the receipt as it stands, and escalate with these lines and the receipt";

fn park_words() -> &'static str {
    PARK_ACT.strip_prefix("kestrike-soak: remedy: ").unwrap()
}

#[test]
fn a_park_of_the_driver_prints_the_failure_its_run_recorded_and_the_park_s_act_ahead_of_its_notice()
{
    crate::exact_child::run(
        "soak::bound_tests::a_park_of_the_driver_prints_the_failure_its_run_recorded_and_the_park_s_act_ahead_of_its_notice",
        Duration::from_secs(120),
        || {
            use crate::storage::device::connect::{ahead_of_a_park, hold};
            use std::os::fd::{AsFd, AsRawFd};
            const NOTICES: [&str; 4] = [
                "the controller's stop stayed unproven",
                "the controller gave no stop proof",
                "attach: refused\nkestrike: the refused attach kept the controller attached",
                "the teardown watchdog expired",
            ];
            let dir = state("driver-park-lines");
            let saved = std::io::stderr().as_fd().try_clone_to_owned().unwrap();
            let outcome = silent_gate_outcome(PATIENT);
            assert_eq!(
                (outcome, ahead_of_a_park(None)),
                (
                    Ok(Some(SoakFailure::NeverServing)),
                    Some(format!(
                        "kestrike-soak: NeverServing\n\
                         kestrike-soak: cause: the serving authority never reached Serving, so the volume admitted no fill and no read\n\
                         {PARK_ACT}"
                    ))
                ),
                "(the run's outcome, the lines it set ahead of its controller's stop)"
            );
            for (at, why) in NOTICES.into_iter().enumerate() {
                let log = dir.join(format!("standard-error-{at}"));
                let file = fs::File::create(&log).unwrap();
                // SAFETY: `file` keeps the source descriptor open during `dup2`; the redirection affects
                // descriptor 2 in the child process.
                assert_eq!(unsafe { libc::dup2(file.as_raw_fd(), 2) }, 2);
                let (parked, park) = std::sync::mpsc::channel();
                let _parked = std::thread::spawn(move || {
                    HELD.set(Some(Box::new(move |why: &str| {
                        let _ = parked.send(why.to_owned());
                    })));
                    let failed = Err("volume: a refused attach".to_owned());
                    super::bound::parks_behind(&failed, true, park_words());
                    hold(why)
                });
                let held = park.recv_timeout(Duration::from_secs(60));
                // SAFETY: `saved` is a live descriptor this case owns, and `dup2` repoints descriptor 2 at it.
                assert_eq!(unsafe { libc::dup2(saved.as_raw_fd(), 2) }, 2);
                assert_eq!(held, Ok(why.to_owned()), "premise: the thread parked");
                assert_eq!(
                    fs::read_to_string(&log).unwrap(),
                    format!(
                        "kestrike-soak: volume: a refused attach\n\
                         {PARK_ACT}\n\
                         kestrike: {why}; custody stays held until the host is contained\n\
                         kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n"
                    ),
                    "the run's error and the park's act, then the park's notice"
                );
                fs::remove_file(&log).unwrap();
            }
            remove(&dir);
        },
    );
}

#[test]
fn a_parked_run_prints_the_failure_it_recorded_with_its_cause_and_the_park_s_act_ahead_of_the_park_s_notice()
 {
    crate::exact_child::run(
        "soak::bound_tests::a_parked_run_prints_the_failure_it_recorded_with_its_cause_and_the_park_s_act_ahead_of_the_park_s_notice",
        Duration::from_secs(120),
        || {
            use std::os::fd::{AsFd, AsRawFd};
            let dir = state("park-lines");
            let log = dir.join("standard-error");
            let file = fs::File::create(&log).unwrap();
            let saved = std::io::stderr().as_fd().try_clone_to_owned().unwrap();
            // SAFETY: `file` keeps the source descriptor open during `dup2`; the redirection affects descriptor 2
            // in the child process.
            assert_eq!(unsafe { libc::dup2(file.as_raw_fd(), 2) }, 2);
            let (parked, park) = std::sync::mpsc::channel();
            let run = std::thread::spawn(move || {
                HELD.set(Some(Box::new(move |why: &str| {
                    let _ = parked.send(why.to_owned());
                })));
                silent_gate_outcome(IMPATIENT)
            });
            let held = park.recv_timeout(Duration::from_secs(60));
            // SAFETY: `saved` is a live descriptor this case owns, and `dup2` repoints descriptor 2 at it.
            assert_eq!(unsafe { libc::dup2(saved.as_raw_fd(), 2) }, 2);
            assert_eq!(
                held,
                Ok("the volume's stop stayed unproven".to_owned()),
                "premise: the run parks at its volume's close"
            );
            assert!(!run.is_finished(), "premise: the run parked");
            let printed = fs::read_to_string(&log).unwrap();
            remove(&dir);
            let expected = format!(
                "kestrike-soak: NeverServing\n\
                 kestrike-soak: cause: the serving authority never reached Serving, so the volume admitted no fill and no read\n\
                 {PARK_ACT}\n\
                 kestrike: the volume's stop stayed unproven; custody stays held until the host is contained\n\
                 kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n"
            );
            assert!(
                printed.ends_with(&expected),
                "the failure, its cause and the park's act, then the park's notice: {printed}"
            );
            assert!(
                !printed.contains("run the soak again") && !printed.contains("run again"),
                "a parked run prints no act that says to run again: {printed}"
            );
        },
    );
}

#[test]
fn a_park_s_lines_hold_the_park_s_act_behind_a_failure_of_any_act_and_behind_no_recorded_failure() {
    use super::bound::park_lines;
    use crate::storage::MetadataOutcome;
    assert_eq!(
        park_lines(None, park_words()),
        format!("kestrike-soak: the soak recorded no failure ahead of this park\n{PARK_ACT}")
    );
    let zeroing = SoakFailure::Metadata {
        outcome: MetadataOutcome::FormatMismatch,
    };
    let restore = SoakFailure::Metadata {
        outcome: MetadataOutcome::StaleSession,
    };
    let rerun = SoakFailure::Interrupted;
    for failure in [rerun, zeroing, restore, no_space(), SoakFailure::Untracked] {
        assert_eq!(
            park_lines(Some(failure), park_words()),
            format!("kestrike-soak: {failure:?}\nkestrike-soak: cause: {failure}\n{PARK_ACT}")
        );
    }
}

#[test]
fn a_run_parks_where_standard_error_is_a_pipe_whose_reader_closed_under_the_default_action_of_sigpipe()
 {
    crate::exact_child::run(
        "soak::bound_tests::a_run_parks_where_standard_error_is_a_pipe_whose_reader_closed_under_the_default_action_of_sigpipe",
        Duration::from_secs(120),
        || {
            use std::os::fd::AsRawFd;
            // SAFETY: `SIG_DFL` selects the kernel's default action, and the call changes the disposition of
            // `SIGPIPE` alone.
            let earlier = unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
            assert_ne!(earlier, libc::SIG_ERR, "SIGPIPE takes its default action");
            assert_eq!(
                signal_state(libc::SIGPIPE),
                (libc::SIG_DFL, false),
                "premise: SIGPIPE has its default action and is open on this thread, whose mask the run's \
                 thread and its output thread inherit"
            );
            let (saved, reader, writer) = piped_standard_error();
            drop(reader);
            let (parked, park) = std::sync::mpsc::channel();
            let run = std::thread::spawn(move || {
                HELD.set(Some(Box::new(move |why: &str| {
                    let _ = parked.send(why.to_owned());
                })));
                silent_gate_outcome(IMPATIENT)
            });
            let held = park.recv_timeout(Duration::from_secs(60));
            // SAFETY: `saved` is a live descriptor this case owns, and `dup2` repoints descriptor 2 at it.
            assert_eq!(unsafe { libc::dup2(saved.as_raw_fd(), 2) }, 2);
            drop(writer);
            assert_eq!(
                held,
                Ok("the volume's stop stayed unproven".to_owned()),
                "the run reaches its park behind the lines the closed pipe refused"
            );
            assert!(!run.is_finished(), "the run ended instead of parking");
            assert!(
                scripted_attached(GATE_ADDRESS),
                "the parked run keeps its controller attached"
            );
        },
    );
}

#[test]
fn a_drained_soak_s_storage_drains_to_finalized() {
    let mut storage = heap_storage_on(512 << 10, 64 << 10);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    {
        let Device { volume, control } = Device::new(&storage, &arena);
        let reader = storage.register().unwrap();
        let config = SoakConfig {
            body_cap: 40_000,
            capacity: 8,
            pressure: 2,
            cut_every: 8,
            ..PATIENT
        };
        let mut soak = Soak::new(&storage, volume, reader, config, Vec::new());
        soak.device = Some(control);
        soak.clock = Some(Stepped::by(0, SOAK_STEP));
        for _ in 0..500 {
            let _ = soak.step();
        }
        assert_eq!(soak.failure(), None);
        let ended = soak.close();
        assert!(matches!(ended.closed, Closed::Drained(_)));
    }
    assert_eq!(drain(&mut storage), Ok(()));
    assert_eq!(storage.phase(), Phase::Drained);
}

/// A reader that stays registered blocks the close: `drain` returns the close service's blockers and every
/// storage mapping stays mapped.
#[test]
fn a_storage_whose_reader_stays_registered_ends_its_drain_at_the_close_service_s_blockers() {
    let (mut storage, log) = logged_storage(None);
    std::mem::forget(storage.register().unwrap());
    let drained = drain(&mut storage);
    assert!(
        drained.as_ref().is_err_and(
            |blocked| blocked.starts_with("close service: CloseBlockers { registrations: 1, ")
        ),
        "{drained:?}"
    );
    assert!(
        log.calls(Op::Unmap).is_empty(),
        "a drain that ends at the close service unmaps nothing: {:?}",
        log.calls(Op::Unmap)
    );
    assert_ne!(storage.phase(), Phase::Drained);
}

/// A heap platform and its log, with `fail` armed on it when given.
fn logged_platform(fail: Option<Fail>) -> (TestPlatform, Log) {
    let platform = TestPlatform::heap(4096);
    let log = platform.log();
    if let Some(fail) = fail {
        platform.fail_at(fail);
    }
    (platform, log)
}

/// A storage over a logged heap platform, with `fail` armed before
/// initialization when given.
fn logged_storage(fail: Option<Fail>) -> (Storage<TestPlatform>, Log) {
    let (platform, log) = logged_platform(fail);
    let storage = storage_over(platform, 512 << 10, 64 << 10);
    assert_eq!(
        storage.phase(),
        Phase::Live,
        "premise: the storage initialized"
    );
    assert!(
        !log.mapped().is_empty() && log.calls(Op::Unmap).is_empty(),
        "premise: the storage holds every mapping it made: {:?}",
        log.all()
    );
    (storage, log)
}

/// An arena over a logged heap platform, with `fail` armed when given.
fn logged_arena(fail: Option<Fail>) -> (BufferArena<TestPlatform>, Log) {
    let (platform, log) = logged_platform(fail);
    let arena = arena_on(platform, 16, 8);
    assert!(
        !log.mapped().is_empty() && log.calls(Op::Unmap).is_empty(),
        "premise: the arena holds every mapping it made: {:?}",
        log.all()
    );
    (arena, log)
}

/// The first unmap of a platform, refused with `EBUSY`.
pub(super) const REFUSED_UNMAP: Fail = Fail {
    op: Op::Unmap,
    ordinal: 1,
    code: OsCode(libc::EBUSY),
    region: None,
};

/// Asserts that `log` holds at least one mapping and records one unmap
/// attempt per mapping its platform made, at its original base and extent,
/// in reverse order of acquisition.
fn assert_unmapped_in_reverse(log: &Log) {
    let mut expected = log.mapped();
    expected.reverse();
    assert!(!expected.is_empty(), "{:?}", log.all());
    assert_eq!(log.ranges(Op::Unmap), expected);
}

/// The parts of a cleanup message, the initiating error first.
fn parts(message: &str) -> Vec<&str> {
    message.split("; ").collect()
}

/// An arena-creation failure after the storage initialized finalizes the
/// storage: every storage mapping unmaps once at its original extent in
/// reverse order, the storage drains, and the message is the arena failure.
#[test]
fn an_arena_failure_after_storage_initialized_finalizes_the_storage() {
    let (mut storage, log) = logged_storage(None);
    let message = early_exit("arena: refused".to_owned(), &mut storage, None);
    assert_eq!(message, "arena: refused");
    assert_unmapped_in_reverse(&log);
    assert_eq!(storage.phase(), Phase::Drained);
}

/// An environment failure releases the acquired arena once and finalizes the
/// storage: both platforms unmap every mapping once, in reverse order, and
/// the message is the environment failure.
#[test]
fn an_environment_failure_releases_the_arena_and_finalizes_the_storage() {
    let (mut storage, storage_log) = logged_storage(None);
    let (arena, arena_log) = logged_arena(None);
    let message = early_exit("environment: refused".to_owned(), &mut storage, Some(arena));
    assert_eq!(message, "environment: refused");
    assert_unmapped_in_reverse(&arena_log);
    assert_unmapped_in_reverse(&storage_log);
    assert_eq!(storage.phase(), Phase::Drained);
}

/// A storage unmap the platform refuses stays retained: finalization still
/// attempts every unmap at its original extent in reverse order, the storage
/// stops short of `Drained`, and the message names the initiating failure
/// first and the retained report after it.
#[test]
fn a_refused_storage_unmap_keeps_the_initiating_error_first_and_reports_it_retained() {
    let (mut storage, log) = logged_storage(Some(REFUSED_UNMAP));
    let message = early_exit("arena: refused".to_owned(), &mut storage, None);
    let parts = parts(&message);
    assert_eq!(parts.len(), 2, "{message}");
    assert_eq!(parts[0], "arena: refused");
    assert!(parts[1].starts_with("finalize: "), "{message}");
    assert!(parts[1].contains("retained: 1"), "{message}");
    assert_ne!(storage.phase(), Phase::Drained);
    assert_unmapped_in_reverse(&log);
}

/// An arena release that keeps its backing mapped is reported after the
/// initiating failure, and the storage still drains.
#[test]
fn a_retained_arena_release_is_reported_and_the_storage_still_drains() {
    let (mut storage, storage_log) = logged_storage(None);
    let (arena, arena_log) = logged_arena(Some(REFUSED_UNMAP));
    let message = early_exit("environment: refused".to_owned(), &mut storage, Some(arena));
    let parts = parts(&message);
    assert_eq!(parts.len(), 2, "{message}");
    assert_eq!(parts[0], "environment: refused");
    assert!(parts[1].starts_with("arena release retained "), "{message}");
    assert_eq!(arena_log.calls(Op::Unmap).len(), 1);
    assert_unmapped_in_reverse(&storage_log);
    assert_eq!(storage.phase(), Phase::Drained);
}

#[test]
fn an_arena_whose_registration_stands_is_reported_held_and_keeps_every_mapping() {
    crate::exact_child::run(
        "soak::bound_tests::an_arena_whose_registration_stands_is_reported_held_and_keeps_every_mapping",
        Duration::from_secs(120),
        || {
            let env = Environment::detached();
            let (arena, log) = logged_arena(None);
            std::mem::forget(registration_tests::registered(&env, &arena));
            let released = release(arena);
            assert!(
                released.as_ref().is_err_and(
                    |held| held.starts_with("the arena stayed held: registrations 1, buffers ")
                ),
                "{released:?}"
            );
            assert!(
                log.calls(Op::Unmap).is_empty(),
                "a held arena keeps every mapping: {:?}",
                log.calls(Op::Unmap)
            );
            std::mem::forget(env);
        },
    );
}

/// With both cleanups failing, the message holds the initiating failure,
/// then the arena's retained report, then the storage's.
#[test]
fn both_cleanup_failures_follow_the_initiating_error_arena_first() {
    let (mut storage, storage_log) = logged_storage(Some(REFUSED_UNMAP));
    let (arena, _) = logged_arena(Some(REFUSED_UNMAP));
    let message = early_exit("environment: refused".to_owned(), &mut storage, Some(arena));
    let parts = parts(&message);
    assert_eq!(parts.len(), 3, "{message}");
    assert_eq!(parts[0], "environment: refused");
    assert!(parts[1].starts_with("arena release retained "), "{message}");
    assert!(parts[2].starts_with("finalize: "), "{message}");
    assert!(parts[2].contains("retained: 1"), "{message}");
    assert_unmapped_in_reverse(&storage_log);
    assert_ne!(storage.phase(), Phase::Drained);
}

/// `early_exit` completes all arena unmap attempts before the first storage
/// unmap, even when the platform refuses an arena unmap.
#[test]
fn an_environment_failure_releases_the_arena_before_the_storage_s_first_unmap() {
    for fail in [None, Some(REFUSED_UNMAP)] {
        let (arena, arena_log) = logged_arena(fail);
        let (platform, storage_log) = logged_platform(None);
        let seen = Arc::new(Mutex::new(Vec::new()));
        platform.before_unmap({
            let (arena_log, seen) = (arena_log.clone(), Arc::clone(&seen));
            move || seen.lock().unwrap().push(arena_log.calls(Op::Unmap).len())
        });
        let mut storage = storage_over(platform, 512 << 10, 64 << 10);
        early_exit("environment: refused".to_owned(), &mut storage, Some(arena));
        assert_unmapped_in_reverse(&storage_log);
        let attempts = arena_log.calls(Op::Unmap).len();
        assert!(attempts > 0, "the arena's release attempted an unmap");
        assert_eq!(
            *seen.lock().unwrap(),
            vec![attempts; storage_log.mapped().len()],
            "the arena unmap attempts each storage unmap found already made"
        );
    }
}

fn refused_arena(
    reservations: Option<ReservationLimits>,
    kind: DeviceKind,
    shape: &AttachShape,
) -> String {
    let (platform, arena_log) = logged_platform(Some(Fail {
        op: Op::MapHuge(crate::storage::HugepageSize::TwoMiB),
        ordinal: 1,
        code: OsCode(libc::ENOMEM),
        region: None,
    }));
    let error = arena_with(
        platform,
        reservations,
        shape.maintenance_pool(kind),
        shape,
        None,
    )
    .expect_err("the platform refuses the arena's map");
    assert_eq!(
        arena_log
            .calls(Op::MapHuge(crate::storage::HugepageSize::TwoMiB))
            .len(),
        1
    );
    error
}

#[test]
fn a_soak_arena_refused_its_hugepages_names_six_pages_of_2_mib_on_node_0_and_the_act() {
    assert_eq!(
        refused_arena(Some(reservation_limits()), DeviceKind::Ebs, &EBS),
        format!(
            "arena: the Map of 6 hugepages of 2 MiB on node 0 failed: {}, as it does where the pages run short \
             there or this process's hugetlb control group is at its reservation limit (hugetlb.2MB.rsvd.max); \
             reserve 6 free 2 MiB pages on node 0 beyond the native environment's draw from the same pool, or \
             raise that limit, and run again",
            std::io::Error::from_raw_os_error(libc::ENOMEM)
        )
    );
}

#[test]
fn an_arena_with_no_reservation_pool_asks_for_three_pages_of_2_mib_on_nvme_and_eleven_on_hdd() {
    for (kind, pages) in [(DeviceKind::Nvme, 3), (DeviceKind::Hdd, 11)] {
        let shape = AttachShape::expected(kind, CHUNK);
        assert_eq!(
            refused_arena(None, kind, &shape),
            format!(
                "arena: the Map of {pages} hugepages of 2 MiB on node 0 failed: {}, as it does where the pages run \
                 short there or this process's hugetlb control group is at its reservation limit \
                 (hugetlb.2MB.rsvd.max); reserve {pages} free 2 MiB pages on node 0 beyond the native \
                 environment's draw from the same pool, or raise that limit, and run again",
                std::io::Error::from_raw_os_error(libc::ENOMEM)
            ),
            "{kind:?}"
        );
    }
}

/// If `Op::Populate` fails and the platform refuses the rollback unmap, the
/// arena error identifies the retained mapping. `early_exit` reports that
/// error before the storage finalization error.
#[test]
fn a_retained_arena_rollback_is_in_the_initiating_error_ahead_of_the_storage_report() {
    let (mut storage, storage_log) = logged_storage(Some(REFUSED_UNMAP));
    let (platform, arena_log) = logged_platform(Some(Fail {
        op: Op::Populate,
        ordinal: 1,
        code: OsCode(libc::EIO),
        region: None,
    }));
    platform.fail_at(REFUSED_UNMAP);
    let error = arena_with(
        platform,
        Some(reservation_limits()),
        EBS.maintenance_pool(DeviceKind::Ebs),
        &EBS,
        None,
    )
    .expect_err("the platform refuses the arena's populate");
    let [(base, len)] = arena_log.mapped()[..] else {
        panic!("premise: the arena made one mapping: {:?}", arena_log.all());
    };
    assert_eq!(arena_log.ranges(Op::Unmap), [(base, len)]);
    let retained = RetainedMapping {
        region: Region::Buffers,
        base,
        len,
        code: REFUSED_UNMAP.code,
    };
    assert_eq!(
        error,
        format!(
            "arena: the Populate of Buffers failed: {}; arena rollback retained {retained:?}",
            std::io::Error::from_raw_os_error(libc::EIO)
        )
    );
    let message = early_exit(error.clone(), &mut storage, None);
    let report = message
        .strip_prefix(error.as_str())
        .and_then(|rest| rest.strip_prefix("; "));
    assert!(
        report.is_some_and(
            |report| report.starts_with("finalize: ") && report.contains("retained: 1")
        ),
        "{message}"
    );
    assert_unmapped_in_reverse(&storage_log);
    assert_ne!(storage.phase(), Phase::Drained);
}

#[test]
fn a_recorded_soak_failure_outranks_a_drain_error() {
    crate::exact_child::run(
        "soak::bound_tests::a_recorded_soak_failure_outranks_a_drain_error",
        Duration::from_secs(120),
        || {
            use std::os::fd::AsFd;
            let failure = Some(SoakFailure::Inconclusive);
            let blocked = "finalize: Blocked".to_owned();
            let earlier = "verify: Unmapped".to_owned();
            let dir = state("teardown-notice");
            let log = dir.join("standard-error");
            let file = fs::File::create(&log).unwrap();
            let concluded = crate::exact_child::on_standard_error(file.as_fd(), || {
                [
                    conclude(Ok(failure), Err(blocked.clone())),
                    conclude(Ok(None), Err(blocked.clone())),
                    conclude(Ok(None), Ok(())),
                    conclude(Err(earlier.clone()), Err(blocked.clone())),
                ]
            });
            let printed = fs::read_to_string(&log).unwrap();
            fs::remove_file(&log).unwrap();
            remove(&dir);
            let [recorded, clean, drained, refused] = concluded.expect("no call panics");
            assert_eq!(recorded, Ok(failure), "the recorded failure is the result");
            assert_eq!(clean, Err(blocked), "a clean soak reports the drain error");
            assert_eq!(drained, Ok(None));
            assert_eq!(refused, Err(earlier), "the earlier error is the result");
            assert_eq!(
                printed, "soak: finalize: Blocked\n",
                "the teardown error behind the recorded failure is the one notice of the four calls"
            );
        },
    );
}

#[test]
fn a_run_that_ended_on_an_error_also_names_the_teardown_that_failed_behind_it() {
    use super::bound::closed;
    let ran = || Err("clock: Unread".to_owned());
    let finished = || Err("environment finish: Busy".to_owned());
    assert_eq!(
        [
            closed(ran(), finished()),
            closed(ran(), Ok(())),
            closed(Ok(None), finished()),
            closed(Ok(None), Ok(())),
        ],
        [
            Err("clock: Unread; environment finish: Busy".to_owned()),
            ran(),
            Err("environment finish: Busy".to_owned()),
            Ok(None),
        ],
        "the run's error stands first. An end that gives it alone tells no one that the environment stayed up"
    );
    let source = include_str!("bound.rs");
    let text = &source[source.find("\npub(super) fn bound_run<").unwrap()..];
    let body = crate::oracle::guard_tests::tokens(&text[..text.find("\n}\n").unwrap()]).concat();
    assert!(
        body.ends_with("||release(arena));closed(outcome,finished)})"),
        "the run's last act joins its outcome and its teardown: {body}"
    );
}

#[test]
fn a_body_cap_near_the_address_space_is_a_configuration_error() {
    let config = SoakConfig {
        body_cap: usize::MAX,
        ..SMOKE
    };
    let error = storage(&config, &QUICK_BOUND, crate::storage::test_recovery(), &EBS)
        .err()
        .expect("the storage refuses the cap");
    assert!(error.contains("body cap"), "{error}");
}

#[test]
fn a_capacity_past_half_the_address_space_is_a_configuration_error() {
    // Enough slots for `admit` to accept the capacity, so the doubling is
    // what refuses it.
    let bound = BoundConfig {
        slots: (usize::MAX - EBS.read_ops as usize) / OBJECT_RIGHTS,
        ..QUICK_BOUND
    };
    let config = SoakConfig {
        capacity: usize::MAX / 2 + 1,
        ..SMOKE
    };
    assert_eq!(admit(&config, &bound), Ok(()));
    let error = storage_config(&config, &bound, crate::storage::test_recovery(), &EBS)
        .expect_err("the storage refuses the capacity");
    assert!(error.contains("past half the address space"), "{error}");
}

#[test]
fn the_smoke_soak_s_watermark_is_the_structural_floor_of_one_promise() {
    let validated = storage_config(&SMOKE, &QUICK_BOUND, crate::storage::test_recovery(), &EBS)
        .expect("the smoke configuration");
    let marks = validated.volume().maintenance.expect("watermarks");
    assert_eq!(validated.largest_geometry().total_units(), 49);
    assert_eq!(
        (marks.retired_units, marks.low_units),
        (99, 149),
        "the allowance is 2 * 49 + 1 = 99 units, and the floor is the reserve, one promise and the allowance: 1 + 49 + 99 = 149"
    );
    assert_eq!(validated.structural_floor(1), Ok(149));
}

#[test]
fn every_composition_holds_the_chunk_length_and_the_header_version_its_volumes_were_written_with() {
    const PLANNED: &str = "a change of this value makes every cached object of every volume unreadable: it is a \
                           planned cold open of each volume, and the row RECORD-FORMAT of \
                           docs/storage-assumptions.md states what such a change takes";
    assert_eq!(
        crate::storage::RECORD_HEADER_VERSION,
        3,
        "the record header version that the build writes and reads: {PLANNED}"
    );
    let soak = storage_config(&SMOKE, &QUICK_BOUND, crate::storage::test_recovery(), &EBS)
        .expect("the smoke configuration");
    let fixture = crate::storage::test_volume_with(1 << 20, 64, 4);
    let chunks = [
        ("the soak's composition", soak.volume().record.chunk_len),
        ("the fixture volume", fixture.record.chunk_len),
    ];
    for (composition, chunk_len) in chunks {
        assert_eq!(
            chunk_len, 8192,
            "the chunk length of {composition}: {PLANNED}"
        );
    }
}

#[test]
fn the_soak_s_composition_gives_each_index_shard_room_for_every_pool_slot() {
    const ROOM: &str = "a shard whose visible limit is below the pool's slot count can refuse the warm load of a \
                        checkpoint that states no index key pair: the row SHARD-ROOM of \
                        docs/storage-assumptions.md states the bound";
    let storage = storage(&SMOKE, &QUICK_BOUND, crate::storage::test_recovery(), &EBS)
        .expect("the smoke storage");
    let slots = storage
        .pool_report()
        .expect("a live pool")
        .descriptor
        .slot_count;
    let geometry = storage.index_geometry().expect("an indexed storage");
    assert!(!geometry.enabled().is_empty(), "an enabled shard");
    for enabled in geometry.enabled() {
        let visible = geometry.shards()[enabled.shard.0].visible;
        assert!(
            visible >= slots,
            "shard {} holds {visible} keys of {slots} slots: {ROOM}",
            enabled.shard.0
        );
    }
}

#[test]
fn a_capacity_the_volume_can_never_fill_is_a_configuration_error() {
    let config = SoakConfig {
        capacity: usize::MAX / 2,
        ..SMOKE
    };
    let error = storage(&config, &QUICK_BOUND, crate::storage::test_recovery(), &EBS)
        .err()
        .expect("the storage refuses the capacity");
    assert!(error.contains("capacity"), "{error}");
}

#[test]
fn a_zero_run_is_a_configuration_error_before_native_setup() {
    let bound = BoundConfig {
        run: Duration::ZERO,
        ..QUICK_BOUND
    };
    let error = admit(&SMOKE, &bound).expect_err("a zero run is refused");
    assert!(error.contains("run"), "{error}");
    assert_eq!(admit(&SMOKE, &QUICK_BOUND), Ok(()));
}

#[test]
fn a_zero_patience_is_a_configuration_error_before_native_setup() {
    let config = SoakConfig {
        patience: Duration::ZERO,
        ..SMOKE
    };
    let error = admit(&config, &QUICK_BOUND).expect_err("a zero patience is refused");
    assert!(error.contains("patience"), "{error}");
}

#[test]
fn a_pressure_at_or_past_the_capacity_is_a_configuration_error() {
    let pressure = SMOKE.pressure;
    for capacity in [pressure, pressure - 1] {
        let config = SoakConfig {
            pressure,
            capacity,
            ..SMOKE
        };
        assert_eq!(
            admit(&config, &QUICK_BOUND),
            Err(format!(
                "pressure: {pressure} at or past the ledger capacity {capacity}"
            ))
        );
    }
}

#[test]
fn a_ledger_capacity_the_workload_s_held_entries_fill_is_a_configuration_error() {
    let held = SMOKE.pressure + EBS.read_ops as usize + 1;
    let filled = SoakConfig {
        capacity: held,
        ..SMOKE
    };
    let error = admit(&filled, &QUICK_BOUND).expect_err("a capacity the held entries fill");
    assert_eq!(
        error,
        format!(
            "capacity: {held} at or below the {held} entries that {} leases, the attach shape's {} read operations and one fill hold at once",
            SMOKE.pressure, EBS.read_ops
        )
    );
    assert!(SMOKE.capacity > held, "the smoke ledger holds the shape");
    for (pressure, capacities) in [(3, [11, 12, 13]), (4, [12, 13, 14])] {
        let held = pressure + 9;
        for capacity in capacities {
            let config = SoakConfig {
                pressure,
                capacity,
                ..SMOKE
            };
            let refused = admit(&config, &QUICK_BOUND).err().map(|error| {
                error.starts_with(&format!(
                    "capacity: {capacity} at or below the {held} entries"
                ))
            });
            assert_eq!(
                refused,
                (capacity <= held).then_some(true),
                "pressure {pressure}, capacity {capacity}"
            );
        }
    }
    let wide = SoakConfig {
        pressure: usize::MAX - 1,
        capacity: usize::MAX,
        ..SMOKE
    };
    assert_eq!(
        admit(&wide, &QUICK_BOUND),
        Err("pressure: past the address space".to_owned())
    );
}

#[test]
fn a_ledger_capacity_past_the_volume_s_leases_and_reads_is_a_configuration_error() {
    let reachable = QUICK_BOUND.slots * OBJECT_RIGHTS;
    assert_eq!(reachable, 64 * 13, "64 slots of 13 rights");
    let at = SoakConfig {
        capacity: reachable,
        ..SMOKE
    };
    assert_eq!(admit(&at, &QUICK_BOUND), Ok(()));
    for capacity in [reachable + 1, reachable + EBS.read_ops as usize] {
        let past = SoakConfig { capacity, ..SMOKE };
        assert_eq!(
            admit(&past, &QUICK_BOUND),
            Err(format!(
                "capacity: {capacity} past the {reachable} leases and reads the volume can hold"
            ))
        );
    }
    let slots = BoundConfig {
        slots: usize::MAX,
        ..QUICK_BOUND
    };
    assert_eq!(
        admit(&SMOKE, &slots),
        Err("slots: past the address space".to_owned())
    );
}

type Reserved<'s, 'a> = Soak<'s, 'a, TestPlatform, Reserving, Vec<u8>>;

const SOAK_STEP: u64 = 50;

fn sim_device() -> (SimDisk, SimControl) {
    attached(SimConfig {
        capacity: QUICK_BOUND.raw_bytes as u64,
        queue_depth: u32::from(EBS.table_depth),
        max_transfer: EBS.buffer_bytes,
        ..config_for(7)
    })
}

fn st1_device() -> (SimDisk, SimControl) {
    let config = SimConfig {
        capacity: QUICK_BOUND.raw_bytes as u64,
        queue_depth: u32::from(EBS.table_depth),
        max_transfer: EBS.buffer_bytes,
        ..config_for(7)
    };
    let stated = facts_for(config.capacity, config.max_transfer);
    let (kind, pci) = (DeviceKind::Hdd, (0x1d0f, 0x8061));
    let (facts, _) =
        DeviceAcceptance::form_over(kind, String::new(), String::new(), pci, stated, true);
    sim_attached(config, media(config.capacity), facts)
}

fn sim_arena() -> BufferArena<TestPlatform> {
    arena_with(
        TestPlatform::heap(4096),
        Some(gate_fixture::limits()),
        EBS.maintenance_pool(DeviceKind::Ebs),
        &EBS,
        None,
    )
    .expect("the soak's arena")
}

fn reserved_soak<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    config: SoakConfig,
) -> (Reserved<'s, 'a>, SimControl, gate_fixture::Control) {
    reserved_soak_over(storage, arena, config, sim_device())
}

fn reserved_soak_over<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    config: SoakConfig,
    (disk, control): (SimDisk, SimControl),
) -> (Reserved<'s, 'a>, SimControl, gate_fixture::Control) {
    let (disk, registry) = reserving(disk);
    let volume = attach(
        storage,
        arena,
        disk,
        ScriptedClock::trusted(),
        ServingAuthority::fixture(),
        EBS.table_depth,
    )
    .map_err(|(error, _)| error)
    .expect("the soak's attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(storage, volume, reader, config, Vec::new());
    soak.device = Some(control.clone());
    soak.clock = Some(Stepped::by(0, SOAK_STEP));
    for _ in 0..200 {
        if soak.live {
            break;
        }
        soak.poll();
    }
    assert!(
        soak.live && soak.failure().is_none(),
        "premise: the soak's volume is live: {:?}",
        soak.failure()
    );
    (soak, control, registry)
}

fn publish<D: Disk>(soak: &mut Soak<'_, '_, TestPlatform, D, Vec<u8>>, n: u8) {
    assert_eq!(soak.fill(n), Ok(()));
    for _ in 0..100 {
        if soak.published[usize::from(n)].is_some() {
            break;
        }
        soak.poll();
    }
    assert!(
        soak.published[usize::from(n)].is_some(),
        "premise: key {n} is published: {:?}",
        soak.failure()
    );
}

fn held_reads(
    soak: &mut Reserved<'_, '_>,
    control: &SimControl,
    n: u8,
    count: u32,
) -> Vec<CommandToken> {
    (0..count)
        .map(|_| {
            let last = last_read(control);
            assert_eq!(soak.read(n), Ok(()));
            let token = last_read(control)
                .filter(|token| Some(*token) != last)
                .expect("premise: the read reached the device");
            control.hold(token);
            token
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
struct Saturated {
    held: usize,
    read: Result<(), Inconclusive>,
    queue_full: bool,
    ledger_kept: bool,
    submits: usize,
    failure: Option<SoakFailure>,
    closed_with: Option<SoakFailure>,
}

fn saturated(capacity: usize) -> Saturated {
    let storage = smoke_storage();
    let arena = sim_arena();
    let config = SoakConfig {
        capacity,
        ..PATIENT
    };
    let (mut soak, control, registry) = reserved_soak(&storage, &arena, config);
    for key in [0, 1] {
        publish(&mut soak, key);
    }
    let tokens = held_reads(&mut soak, &control, 1, EBS.read_ops);
    for _ in 0..config.pressure {
        assert_eq!(soak.acquire(0), Ok(()));
    }
    assert_eq!(soak.fill(2), Ok(()));
    assert_eq!(
        (soak.reads.len(), soak.leases.len(), soak.filling.is_some()),
        (EBS.read_ops as usize, config.pressure, true),
        "premise: the ledger holds a read on every read operation, every lease and the open fill"
    );
    let ledger = |soak: &Reserved<'_, '_>| {
        let mut identities = soak.unresolved();
        identities.sort_unstable();
        identities
    };
    let submits = || registry.borrow().medium;
    let (before, issued) = (ledger(&soak), submits());
    let read = soak.read(0);
    let after = submits();
    let (held, queue_full, failure) = (soak.unsettled(), soak.witnesses.queue_full, soak.failure());
    let ledger_kept = ledger(&soak) == before;
    for token in tokens {
        control.release(token);
    }
    let ended = soak.close();
    assert!(
        matches!(ended.closed, Closed::Drained(_)),
        "the released reads drain at the close"
    );
    Saturated {
        held,
        read,
        queue_full,
        ledger_kept,
        submits: after - issued,
        failure,
        closed_with: ended.failure,
    }
}

#[test]
fn the_smoke_ledger_leaves_a_read_past_every_held_entry_to_the_volume_s_own_refusal() {
    let held = SMOKE.pressure + EBS.read_ops as usize + 1;
    assert_eq!(
        saturated(SMOKE.capacity),
        Saturated {
            held,
            read: Ok(()),
            queue_full: true,
            ledger_kept: true,
            submits: 0,
            failure: None,
            closed_with: None,
        }
    );
    assert_eq!(
        saturated(held),
        Saturated {
            held,
            read: Err(Inconclusive::Ledger),
            queue_full: false,
            ledger_kept: true,
            submits: 0,
            failure: None,
            closed_with: None,
        },
        "the capacity `admit` refuses is one the ledger refuses a read at"
    );
}

#[test]
fn a_pressure_burst_on_one_key_reaches_the_volume_s_refusal_with_a_read_on_every_read_operation() {
    let floor = OBJECT_RIGHTS - EBS.read_ops as usize;
    assert_eq!(
        (SMOKE.pressure, floor),
        (4, 5),
        "premise: the smoke's pressure is the largest below the floor"
    );
    for pressure in [SMOKE.pressure, floor] {
        let reaches = pressure < floor;
        let config = SoakConfig {
            pressure,
            ..PATIENT
        };
        let admitted = admit(&config, &SMOKE_BOUND);
        if reaches {
            assert_eq!(admitted, Ok(()), "pressure {pressure}");
        } else {
            assert_eq!(
                admitted,
                Err(format!(
                    "pressure: {pressure} leases and the attach shape's 8 read operations on one key leave none of its 13 rights for the read the volume refuses"
                ))
            );
        }
        let mut storage = smoke_storage();
        let arena = sim_arena();
        {
            let (mut soak, _control, _registry) = reserved_soak(&storage, &arena, config);
            publish(&mut soak, 0);
            assert_eq!(
                (soak.unsettled(), soak.witnesses().queue_full),
                (0, false),
                "pressure {pressure}: premise: an empty ledger and no refusal yet"
            );
            assert_eq!(soak.pressure(0), Ok(()));
            assert_eq!(
                (soak.reads.len(), soak.leases.len()),
                (EBS.read_ops as usize, 0),
                "pressure {pressure}: the burst holds a read on every read operation and has released its leases"
            );
            assert_eq!(
                soak.witnesses().queue_full,
                reaches,
                "pressure {pressure}: whether the read past every read operation reached the volume"
            );
            assert_eq!(soak.failure(), None, "pressure {pressure}");
            let ended = soak.close();
            assert_eq!(ended.failure, None, "pressure {pressure}");
            assert!(matches!(ended.closed, Closed::Drained(_)));
        }
        assert_eq!(drain(&mut storage), Ok(()), "pressure {pressure}");
    }
}

#[test]
fn a_close_whose_commands_never_end_stops_at_its_patience_on_the_soak_s_clock() {
    const PATIENCE: Duration = Duration::from_secs(60);
    const STEP: u64 = 10_000;
    const READS: u64 = 16_000;
    let storage = smoke_storage();
    let arena = sim_arena();
    let config = SoakConfig {
        patience: PATIENCE,
        ..SMOKE
    };
    let (mut soak, control, _registry) = reserved_soak(&storage, &arena, config);
    publish(&mut soak, 0);
    let read = held_reads(&mut soak, &control, 0, 1)[0];
    let written = write_tokens(&control).len();
    assert_eq!(soak.fill(1), Ok(()));
    soak.poll();
    let write = *write_tokens(&control)
        .get(written)
        .expect("premise: the open fill submitted a write");
    assert_eq!(
        control.try_hold(write),
        Ok(()),
        "premise: the write is pending"
    );
    assert_eq!(
        (soak.reads.len(), soak.filling.is_some(), soak.failure()),
        (1, true, None),
        "premise: a live read and an open fill, each with a command the device holds"
    );
    let at = soak.now();
    assert_eq!(
        super::ABORTED.get(),
        None,
        "premise: no fill was aborted ahead of the close"
    );
    let taken = || {
        super::ABORTED
            .get()
            .is_some_and(|aborted| aborted.site == super::AbortSite::FinalTake)
    };
    let trace = Trace::of(taken);
    soak.clock = Some(Stepped::by(at, STEP).within(READS).traced(&trace));
    let ended = soak.close();
    assert_eq!(
        ended.failure,
        Some(SoakFailure::Fill {
            key: 1,
            cause: super::FillCause::Overdue
        }),
        "the drain ran to its patience over the open fill's outstanding write"
    );
    assert!(
        matches!(ended.closed, Closed::Retained(_)),
        "the quiesce ran to its patience over the commands the device holds"
    );
    let quiesce = trace
        .marked()
        .expect("the close took the open fill behind its drain");
    let patience = u64::try_from(PATIENCE.as_micros()).unwrap();
    assert_eq!(
        (quiesce - at >= patience, trace.last() - quiesce > patience),
        (true, true),
        "the drain and the quiesce each waited its whole patience: the close began at {at}, its quiesce at {quiesce} and its last reading is {}",
        trace.last()
    );
    let receipt = String::from_utf8(ended.receipt).expect("the receipt is text");
    let last = receipt.lines().last().expect("the receipt holds a line");
    for field in [
        "\"lifecycle\": \"retained\"",
        "\"reads\": 0, \"commands_pending\": 1, \"commands_abandoned\": 1",
        "\"failure\": \"Some(Fill { key: 1, cause: Overdue })\"",
        "\"stalled\": 0",
    ] {
        assert!(last.contains(field), "{field}: {last}");
    }
    control.release(read);
    control.release(write);
}

#[test]
fn a_patience_below_one_microsecond_ends_the_close_at_its_first_unproven_quiesce() {
    let storage = smoke_storage();
    let arena = sim_arena();
    let (mut soak, control, _registry) = reserved_soak(&storage, &arena, SMOKE);
    publish(&mut soak, 0);
    let read = held_reads(&mut soak, &control, 0, 1)[0];
    soak.config.patience = Duration::from_nanos(1);
    let at = soak.now();
    soak.clock = Some(Stepped::still(at).within(64));
    let ended = soak.close();
    assert!(
        matches!(ended.closed, Closed::Retained(_)),
        "the close ended with the held read's command still owned by the volume"
    );
    control.release(read);
}

fn held_following<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
) -> (Reserved<'s, 'a>, SimControl, CommandToken) {
    let (mut soak, control, _) = reserved_soak_over(storage, arena, SMALL_BODIES, st1_device());
    let following = held_behind_a_read(&mut soak, &control);
    (soak, control, following)
}

/// Publishes key 0, reads it to its end and holds the following read that the volume sent behind it.
fn held_behind_a_read<D: Disk>(
    soak: &mut Soak<'_, '_, TestPlatform, D, Vec<u8>>,
    control: &SimControl,
) -> CommandToken {
    publish(soak, 0);
    assert_eq!(soak.read(0), Ok(()));
    let mut following = None;
    for _ in 0..200 {
        if following.is_some() && soak.reads.is_empty() {
            break;
        }
        soak.poll();
        if following.is_none() {
            let long = |held: &crate::storage::device::sim::HeldCommand| {
                held.operation == Operation::Read && held.len >= 196_608 && !held.posted
            };
            following = control.held().into_iter().find(long).map(|held| held.token);
            if let Some(token) = following {
                control.hold(token);
            }
        }
    }
    assert_eq!(
        (
            soak.reads.len(),
            soak.volume.report().following_sent,
            soak.failure()
        ),
        (0, 1, None),
        "premise: the GET ended, and one following read went out behind it"
    );
    following.expect("premise: the device holds the following read")
}

/// The soak of an `st1` volume under the authority its shipped run takes: the driver states
/// [`Reach::Attached`](crate::failover::records::Reach::Attached), no reservation command goes out, and the
/// shard's record opens the serving window. `run` takes the soak with its following read held.
fn recorded_following<R>(
    storage: &Storage<TestPlatform>,
    arena: &BufferArena<TestPlatform>,
    lock: &mut OwnerLock,
    run: impl FnOnce(Soak<'_, '_, TestPlatform, SimDisk, Vec<u8>>, SimControl, CommandToken) -> R,
) -> R {
    use crate::storage::gate_fixture::{OwnerClock, Strategy, bounds_with, limits, own};
    let _gated = crate::storage::gated();
    let serial = crate::bind::serial_of("vol-0a").unwrap();
    let hdd = binding(DeviceKind::Hdd, 0x8061, &serial);
    let super::store::Opened {
        session,
        mut client,
        read,
        ..
    } = super::store::open_shared(lock, &hdd).unwrap();
    let (disk, control) = st1_device();
    control.state_single_reach(own(), crate::failover::records::Reach::Attached);
    let mut records = crate::host::renewal::Renewal::new(&mut client);
    records.enroll(Some(read));
    let clock = OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::default(),
    };
    let bounds = bounds_with(limits(), 1 << 40, 0);
    let authority = super::bound::tenure(bounds, session, own(), Box::new(clock), Some(&records));
    let clock = ScriptedClock::trusted();
    let volume = attach(storage, arena, disk, clock, authority, EBS.table_depth)
        .map_err(|(error, _)| error)
        .expect("the soak's attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(storage, volume, reader, SMALL_BODIES, Vec::new());
    soak.device = Some(control.clone());
    soak.clock = Some(Stepped::by(0, SOAK_STEP));
    for _ in 0..400 {
        if soak.live && soak.witnesses.served {
            break;
        }
        let _ = soak.renew(&mut records);
        soak.poll_with(Some(&mut records));
    }
    assert_eq!(
        (
            soak.live,
            soak.witnesses.served,
            soak.volume.window_basis(),
            soak.failure()
        ),
        (true, true, Some(crate::storage::Basis::Record), None),
        "premise: a live volume that serves under the window its shard's record opened"
    );
    let following = held_behind_a_read(&mut soak, &control);
    run(soak, control, following)
}

/// The close of an `st1` run under its shipped authority, over a following read that the device never ends. The
/// wait for it ends, and the close asks the driver's stop. While the stop stays pending the close keeps the
/// volume, and the read's buffer stays out of its pool, since the device can still write it. Once the stop is
/// proven the close drains, and the buffer is back.
#[test]
fn a_close_over_a_held_following_read_of_a_recorded_tenure_frees_its_buffer_behind_a_proven_stop_alone()
 {
    const PATIENCE: Duration = Duration::from_millis(100);
    const STEP: u64 = 10_000;
    let rows = [
        ("pending", QuiesceMode::Unproven, false),
        ("proven", QuiesceMode::Reset, true),
    ];
    for (stop, mode, proven) in rows {
        let state = state(&format!("recorded-following-{stop}"));
        let mut lock = OwnerLock::acquire(&state).unwrap();
        let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
        let maintenance = EBS.maintenance_pool(DeviceKind::Hdd);
        let arena = arena_with(TestPlatform::heap(4096), None, maintenance, &EBS, None).unwrap();
        recorded_following(
            &storage,
            &arena,
            &mut lock,
            |mut soak, control, following| {
                let free = arena.report(PoolKind::ReadResponse).free;
                set_clock(&storage, &[Some(1), Some(1 + 250_000_000)]);
                control.set_quiesce(mode);
                soak.config.patience = PATIENCE;
                let at = soak.now();
                soak.clock = Some(Stepped::by(at, STEP).within(4_096));
                let ended = soak.close();
                assert_eq!(ended.failure, None, "{stop}");
                assert_eq!(
                    matches!(ended.closed, Closed::Drained(_)),
                    proven,
                    "{stop}: a close drains behind the proven stop alone"
                );
                let pool = arena.report(PoolKind::ReadResponse);
                assert_eq!(
                    (pool.free, pool.quarantined),
                    (free + u32::from(proven), 0),
                    "{stop}: the following read's buffer"
                );
                let held = control.held();
                assert_eq!(
                    held.iter().any(|held| held.token == following),
                    !proven,
                    "{stop}: the device holds the following read"
                );
                if !proven {
                    control.release(following);
                }
            },
        );
        drop((storage, arena, lock));
        remove(&state);
    }
}

type Turns = Rc<Cell<Option<(u64, u32)>>>;

#[test]
fn a_close_whose_patience_ends_inside_the_wait_for_a_following_read_asks_the_driver_s_stop() {
    const PATIENCE: Duration = Duration::from_millis(100);
    const STEP: u64 = 10_000;
    const STANDS: Option<u64> = Some(1);
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let (mut soak, control, _following) = held_following(&storage, &arena);
    let held = arena.report(PoolKind::ReadResponse).free;
    set_clock(&storage, &[STANDS]);
    control.set_quiesce(QuiesceMode::Reset);
    soak.config.patience = PATIENCE;
    let at = soak.now();
    let trace = Trace::of(|| false);
    soak.clock = Some(Stepped::by(at, STEP).within(4_096).traced(&trace));
    let turns: Turns = Rc::default();
    let (counted, read) = (Rc::clone(&turns), Rc::clone(&trace));
    super::AT_QUIESCE.set(Some(Box::new(move || {
        let (first, turns) = counted.get().unwrap_or((read.last(), 0));
        counted.set(Some((first, turns + 1)));
    })));
    let ended = soak.close();
    super::AT_QUIESCE.take();
    let (first, turns) = turns.get().expect("premise: the close reached its quiesce");
    assert!(
        turns >= 3,
        "premise: the close waited for the following read ahead of the stop, in {turns} turns"
    );
    assert_eq!(ended.failure, None);
    assert!(
        matches!(ended.closed, Closed::Drained(_)),
        "the held read never returns, so the close drains only behind the driver's proven stop"
    );
    let patience = u64::try_from(PATIENCE.as_micros()).unwrap();
    assert!(
        trace.last() - first <= patience + 8 * STEP,
        "the stop is asked a few readings behind the patience: the wait began at {first} and the last reading is {}",
        trace.last()
    );
    let receipt = String::from_utf8(ended.receipt).expect("the receipt is text");
    let last = receipt.lines().last().expect("the receipt holds a line");
    for field in [
        "\"lifecycle\": \"drained\"",
        "\"commands_pending\": 0, \"commands_abandoned\": 0",
    ] {
        assert!(last.contains(field), "{field}: {last}");
    }
    let pool = arena.report(PoolKind::ReadResponse);
    assert_eq!(
        (pool.free, pool.quarantined),
        (held + 1, 0),
        "behind the proven stop the following read's buffer is back in its pool"
    );
}

#[test]
fn a_close_that_ends_its_wait_for_a_following_read_gives_the_stop_a_patience_of_its_own() {
    const PATIENCE: Duration = Duration::from_secs(1);
    const STEP: u64 = 10_000;
    const STANDS: Option<u64> = Some(1);
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let (mut soak, control, _following) = held_following(&storage, &arena);
    let held = arena.report(PoolKind::ReadResponse).free;
    set_clock(&storage, &[STANDS]);
    control.set_quiesce(QuiesceMode::AllReturned);
    soak.config.patience = PATIENCE;
    let patience = u64::try_from(PATIENCE.as_micros()).unwrap();
    let at = soak.now();
    let trace = Trace::of(|| false);
    soak.clock = Some(Stepped::by(at, STEP).traced(&trace));
    let turns: Turns = Rc::default();
    let proven_at = Rc::new(Cell::new(None));
    let (counted, read) = (Rc::clone(&turns), Rc::clone(&trace));
    let (proves, device) = (Rc::clone(&proven_at), control.clone());
    super::AT_QUIESCE.set(Some(Box::new(move || {
        let (first, turns) = counted.get().unwrap_or((read.last(), 0));
        let turns = turns + 1;
        counted.set(Some((first, turns)));
        if proves.get().is_none() && read.last() - first > patience {
            proves.set(Some(turns + 3));
        }
        if proves.get() == Some(turns) {
            device.set_quiesce(QuiesceMode::Reset);
        }
    })));
    let ended = soak.close();
    super::AT_QUIESCE.take();
    let (first, turns) = turns.get().expect("premise: the close reached its quiesce");
    assert_eq!(
        proven_at.get(),
        Some(turns),
        "the stop answered Pending behind the wait's end and was asked again inside its own patience, in {turns} turns"
    );
    assert_eq!(ended.failure, None);
    assert!(
        matches!(ended.closed, Closed::Drained(_)),
        "the stop proven at its later ask drains the close"
    );
    assert!(
        trace.last() - first > patience && trace.last() - first <= patience + 16 * STEP,
        "a patience in the wait and a few readings of the stop: the wait began at {first} and the last reading is {}",
        trace.last()
    );
    let pool = arena.report(PoolKind::ReadResponse);
    assert_eq!(
        (pool.free, pool.quarantined),
        (held + 1, 0),
        "behind the proven stop the following read's buffer is back in its pool"
    );
}

#[test]
fn a_close_counts_the_stop_s_patience_from_the_end_of_its_wait_for_a_following_read() {
    const STEP: u64 = 10_000;
    const WAITING: usize = 64;
    let platform = TestPlatform::heap(4096);
    let samples = platform.sample_counter();
    let storage = soak_storage(&SMALL_BODIES, platform);
    let arena = sim_arena();
    let (mut soak, control, following) = held_following(&storage, &arena);
    let held = arena.report(PoolKind::ReadResponse).free;
    let mut script = vec![Some(1); WAITING];
    script.push(Some(1 + 250_000_000));
    set_clock(&storage, &script);
    let scripted = samples.load(Ordering::SeqCst);
    control.set_quiesce(QuiesceMode::Unproven);
    assert_eq!(soak.config.patience, Duration::from_secs(30));
    let at = soak.now();
    let trace = Trace::of(|| false);
    soak.clock = Some(Stepped::by(at, STEP).traced(&trace));
    let ended_at = Rc::new(Cell::new(None));
    let (wait_end, read) = (Rc::clone(&ended_at), Rc::clone(&trace));
    let (closes, before) = (Cell::new(0_u32), Cell::new(at));
    super::AT_QUIESCE.set(Some(Box::new(move || {
        closes.set(closes.get() + 1);
        let late = samples.load(Ordering::SeqCst) - scripted > WAITING;
        if late && wait_end.get().is_none() {
            wait_end.set(Some((closes.get(), before.get())));
        }
        before.set(read.last());
    })));
    let ended = soak.close();
    super::AT_QUIESCE.take();
    let (closes, ended_at) = ended_at
        .get()
        .expect("premise: a close read the platform's clock 250 ms behind the first");
    assert!(
        closes > 2 && ended_at > at,
        "premise: closes waited for the following read ahead of close {closes}"
    );
    assert!(
        matches!(ended.closed, Closed::Retained(_)),
        "the driver's stop stays unproven, so the close keeps the volume"
    );
    let patience = u64::try_from(SMALL_BODIES.patience.as_micros()).unwrap();
    let ran = trace.last() - ended_at;
    assert!(
        ran > patience && ran <= patience + 16 * STEP,
        "the stop had one patience behind the wait: the close began at {at}, the close ahead of the wait's end at {ended_at} and its last reading is {}",
        trace.last()
    );
    let pool = arena.report(PoolKind::ReadResponse);
    assert_eq!(
        (pool.free, pool.quarantined),
        (held, 0),
        "the device can still write the following read's buffer, so the kept volume holds it out of its pool"
    );
    control.release(following);
}

/// The call that ends the wait for a following read is the one that first asks the driver's stop, and that call
/// can take longer than the patience by itself. The time inside it counts, so a stop that is pending behind it
/// gets no second patience: the close ends at once and keeps the volume.
#[test]
fn a_first_stop_that_outlasts_the_patience_inside_its_call_gets_no_second_patience() {
    const PATIENCE: Duration = Duration::from_millis(400);
    const WAITS: u32 = 3;
    let storage = Rc::new(soak_storage(&SMALL_BODIES, TestPlatform::heap(4096)));
    let (arena, stepped) = (sim_arena(), Rc::clone(&storage));
    let (mut soak, control, following) = held_following(&storage, &arena);
    set_clock(&storage, &[Some(1)]);
    control.set_quiesce(QuiesceMode::Unproven);
    (soak.config.patience, soak.clock) = (PATIENCE, None);
    let closes = Rc::new(Cell::new(0_u32));
    let (counted, waiting) = (Rc::clone(&closes), Rc::new(Cell::new(0_u32)));
    let (waited, device) = (Rc::clone(&waiting), control.clone());
    super::AT_QUIESCE.set(Some(Box::new(move || {
        counted.set(counted.get() + 1);
        if counted.get() <= WAITS {
            waited.set(waited.get() + u32::from(!device.halted()));
        } else if counted.get() == WAITS + 1 {
            // The close that follows reads the platform's clock behind the wait's bound and then asks the stop.
            set_clock(&stepped, &[Some(1 + 250_000_000)]);
            crate::storage::test_platform::IN_SAMPLE
                .set(Some(Box::new(|| std::thread::sleep(PATIENCE * 2))));
        }
    })));
    let ended = soak.close();
    super::AT_QUIESCE.take();
    assert_eq!(
        (waiting.get(), control.halted()),
        (WAITS, true),
        "premise: the closes ahead of the stop waited for the following read, and the stop was asked"
    );
    assert_eq!(
        closes.get(),
        WAITS + 1,
        "the close asks no further stop behind the one that outlasted the patience"
    );
    assert!(
        matches!(ended.closed, Closed::Retained(_)),
        "the stop stays unproven, so the close keeps the volume"
    );
    control.release(following);
}

#[test]
fn a_run_whose_thread_pauses_past_its_patience_keeps_its_read_and_its_fill() {
    const PATIENCE: Duration = Duration::from_millis(100);
    let mut storage = smoke_storage();
    let arena = sim_arena();
    {
        let config = SoakConfig {
            patience: PATIENCE,
            ..SMOKE
        };
        let (mut soak, control, _registry) = reserved_soak(&storage, &arena, config);
        publish(&mut soak, 0);
        let token = held_reads(&mut soak, &control, 0, 1)[0];
        assert_eq!(soak.fill(1), Ok(()));
        assert!(soak.filling.is_some(), "premise: an open fill");
        std::thread::sleep(3 * PATIENCE);
        soak.poll();
        assert_eq!(
            (soak.reads.len(), soak.stalled, soak.failure()),
            (1, 0, None),
            "a poll behind the pause finds the held read inside its deadline and the fill inside its patience"
        );
        control.release(token);
        for _ in 0..100 {
            if soak.reads.is_empty() && soak.published[1].is_some() {
                break;
            }
            soak.poll();
        }
        assert_eq!(
            (
                soak.reads.len(),
                soak.published[1].is_some(),
                soak.stalled,
                soak.failure()
            ),
            (0, true, 0, None),
            "the read and the fill outlast a pause of three patiences"
        );
        let ended = soak.close();
        assert_eq!(ended.failure, None);
        assert!(matches!(ended.closed, Closed::Drained(_)));
    }
    assert_eq!(drain(&mut storage), Ok(()));
}

#[test]
fn one_poll_retires_a_read_on_every_read_operation_of_the_shape() {
    let mut storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    {
        let config = SoakConfig {
            patience: PATIENT.patience,
            ..SMALL_BODIES
        };
        let (mut soak, control, _registry) = reserved_soak(&storage, &arena, config);
        publish(&mut soak, 0);
        let tokens = held_reads(&mut soak, &control, 0, EBS.read_ops);
        soak.poll();
        assert_eq!(
            soak.reads.len(),
            EBS.read_ops as usize,
            "premise: the device holds every read"
        );
        for token in tokens {
            control.release(token);
        }
        soak.poll();
        assert_eq!(
            (soak.reads.len(), soak.failure()),
            (0, None),
            "one poll delivers the chunk and the outcome of all eight reads"
        );
        let ended = soak.close();
        assert_eq!(ended.failure, None);
        assert!(matches!(ended.closed, Closed::Drained(_)));
    }
    assert_eq!(drain(&mut storage), Ok(()));
}

/// What a close records whose read-back reads eight keys back while the device holds every read, one on each
/// read operation of the shape the soak attaches with. Eight keys are published, and the read-back issues one
/// single-command read for each. The device holds all eight; as the read-back's patience passes at a pass's
/// head, it releases the first `released` of them and keeps the rest, and from there on each pick of the driver
/// hands over one completion, as a driver may. Returns the close's failure, whether it drained, and the reads
/// its cancels met, in their order: each read's identity, its key and whether it stood Stalled at its cancel.
fn closed_over_eight_held_read_back_reads(
    released: usize,
) -> (Option<SoakFailure>, bool, Vec<(u64, u8, bool)>) {
    const KEYS: u8 = 8;
    let _uncapped = Uncapped;
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let patience = Duration::from_millis(200);
    let config = SoakConfig {
        patience,
        ..SMALL_BODIES
    };
    let (mut soak, control, _registry) = reserved_soak(&storage, &arena, config);
    for key in 0..KEYS {
        publish(&mut soak, key);
    }
    assert!(
        soak.witnesses.served,
        "premise: the volume served, so the close reads its keys back"
    );
    let held = Rc::new(std::cell::RefCell::new(Vec::new()));
    let (holds, device) = (Rc::clone(&held), control.clone());
    super::AT_READ_BACK.set(Some(Box::new(move || {
        for command in device.held() {
            let read = command.operation == Operation::Read && !command.posted;
            if read
                && !holds.borrow().contains(&command.token)
                && device.try_hold(command.token).is_ok()
            {
                holds.borrow_mut().push(command.token);
            }
        }
    })));
    let passed = Rc::new(Cell::new(false));
    let (holds, passes, device) = (Rc::clone(&held), Rc::clone(&passed), control.clone());
    super::AT_EXPIRY.set(Some(Box::new(move |head| {
        if head && !passes.get() && holds.borrow().len() == usize::from(KEYS) {
            for token in holds.borrow().iter().take(released) {
                device.release(*token);
            }
            gate_fixture::PICK_CAP.set(Some(1));
            std::thread::sleep(patience);
            passes.set(true);
        }
    })));
    CANCELLED.take();
    soak.observe_cancel = Some(note_cancelled);
    let ended = soak.close();
    super::AT_READ_BACK.take();
    super::AT_EXPIRY.take();
    assert!(
        passed.get(),
        "premise: the device held eight read-back reads, and the patience passed at a pass's head"
    );
    (
        ended.failure,
        matches!(ended.closed, Closed::Drained(_)),
        CANCELLED.take(),
    )
}

thread_local! {
    /// The reads a close's cancels met since the last take, in their order: each read's identity, its key and
    /// whether it stood Stalled at its cancel.
    static CANCELLED: std::cell::RefCell<Vec<(u64, u8, bool)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn note_cancelled(read: &super::Read) {
    CANCELLED.with_borrow_mut(|met| met.push((read.id, read.key, read.stalled)));
}

/// Lifts the cap on the reserving double's picks where a case ends, by its return or by a failed assertion.
struct Uncapped;

impl Drop for Uncapped {
    fn drop(&mut self) {
        gate_fixture::PICK_CAP.set(None);
    }
}

/// The read-back's deadline credits every read whose completion stands ready at the device. The device releases
/// eight read-back reads as the patience passes, one on each read operation of the shape, and each pick of the
/// driver hands over one completion, so seven completions stand ready behind the pick of the deadline's poll.
/// The close ends with no failure and drains. A read-back that sweeps its deadline behind one poll marks the
/// seven reads behind its pick Stalled.
#[test]
fn eight_reads_whose_completions_stand_ready_at_the_read_back_s_deadline_are_each_credited_by_picks_of_one()
 {
    assert_eq!(
        closed_over_eight_held_read_back_reads(8),
        (None, true, Vec::new())
    );
}

/// The read-back's deadline waits for no completion that has not come. The device releases seven of eight
/// read-back reads as the patience passes and keeps the eighth, whose completion never stands ready, and each
/// pick of the driver hands over one completion. The close ends Stalled with that read: the one read its cancels
/// meet is the read of the eighth key, it stands Stalled at its cancel, and the failure carries its identity. A
/// read-back that polls until its ledger holds no read never ends here, one that credits every read of its
/// ledger at the deadline ends with no failure, one that sweeps behind one poll leaves its cancels seven reads,
/// and one that marks a read it had credited names another identity.
#[test]
fn a_read_the_device_keeps_beside_seven_ready_ones_at_the_read_back_s_deadline_ends_the_close_stalled()
 {
    let (failure, _drained, cancelled) = closed_over_eight_held_read_back_reads(7);
    let [(kept, key, stalled)] = cancelled[..] else {
        panic!("the close cancels the one read the device kept: {cancelled:?}");
    };
    assert_eq!(
        (key, stalled),
        (7, true),
        "the read of the eighth key stands Stalled at its cancel"
    );
    assert!(
        matches!(failure, Some(SoakFailure::Stalled { id, .. }) if id == kept),
        "{failure:?} names read {kept}"
    );
}

/// A completion that first stands ready behind the poll at a read's deadline earns no credit. One read is out
/// and the device leaves it unrung: the doorbell rings at the pick of the poll that reads the clock at the read's
/// deadline, that pick hands over nothing, and the device posts the completion at its next tick. The poll ends
/// with the read Stalled, as a soak that sweeps behind one poll of the volume ends it. A soak that polls the
/// volume again ahead of its sweep ticks the device, takes the completion and credits a read that was not ready
/// at its deadline.
#[test]
fn a_read_whose_completion_first_stands_ready_behind_the_poll_at_its_deadline_ends_stalled() {
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let config = SoakConfig {
        patience: PATIENT.patience,
        ..SMALL_BODIES
    };
    let (mut soak, control, registry) = reserved_soak(&storage, &arena, config);
    publish(&mut soak, 0);
    registry.borrow_mut().unrung = true;
    assert_eq!(soak.read(0), Ok(()));
    registry.borrow_mut().unrung = false;
    let token = last_read(&control).expect("premise: the read reached the device");
    assert_eq!(
        control.unrung(),
        [token],
        "premise: the device holds the one read unrung"
    );
    let read = &soak.reads[0];
    let stalled = SoakFailure::Stalled {
        run: read.run,
        id: read.id,
        op: read.op,
        deadline: read.deadline,
    };
    soak.clock = Some(Stepped::by(read.deadline, SOAK_STEP));
    soak.poll();
    assert_eq!(
        (control.unrung(), control.deliverable()),
        (Vec::new(), 0),
        "premise: the poll's pick rang the doorbell, and no completion stands posted behind it"
    );
    assert_eq!(
        (soak.reads.len(), soak.stalled, soak.failure()),
        (1, 1, Some(stalled)),
        "the read's completion did not stand ready at the poll that read the clock at its deadline"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, Some(stalled));
}

/// The pair of the case above: a read whose completion stands posted ahead of the poll that reads the clock at
/// its deadline is credited by that poll.
#[test]
fn a_read_whose_completion_stands_posted_ahead_of_the_poll_at_its_deadline_is_credited() {
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let config = SoakConfig {
        patience: PATIENT.patience,
        ..SMALL_BODIES
    };
    let (mut soak, control, _registry) = reserved_soak(&storage, &arena, config);
    publish(&mut soak, 0);
    let token = held_reads(&mut soak, &control, 0, 1)[0];
    control.release(token);
    control.post(token);
    let due = soak.reads[0].deadline;
    soak.clock = Some(Stepped::by(due, SOAK_STEP));
    soak.poll();
    assert_eq!(
        (soak.reads.len(), soak.stalled, soak.failure()),
        (0, 0, None),
        "the completion stood posted at the poll that read the clock at the read's deadline"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, None);
}

/// Control: a deadline's takes reach their bound at a pick of one. A read stands posted on each of the shape's
/// eight read commands as the clock reaches their deadlines, and each pick of the driver hands over one
/// completion. The poll that reads the clock there credits all eight behind eight picks, one for each
/// completion; the ledger then holds no read, which ends the taking. A soak that sweeps its deadlines behind one
/// poll of the volume ends the seven reads behind that poll's pick Stalled, and so does one whose takes number
/// fewer than the command slots the table holds occupied, for the reads behind its last take.
#[test]
fn a_read_posted_on_every_read_command_is_credited_at_its_deadline_by_picks_of_one_completion() {
    let _uncapped = Uncapped;
    let mut storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    {
        let config = SoakConfig {
            patience: PATIENT.patience,
            ..SMALL_BODIES
        };
        let (mut soak, control, _registry) = reserved_soak(&storage, &arena, config);
        publish(&mut soak, 0);
        let tokens = held_reads(&mut soak, &control, 0, EBS.read_commands);
        soak.poll();
        assert_eq!(
            (soak.reads.len(), soak.failure()),
            (EBS.read_commands as usize, None),
            "premise: the device holds every read"
        );
        let due = (soak.reads.iter().map(|read| read.deadline).max())
            .expect("a read on every read command");
        for token in tokens {
            control.release(token);
            control.post(token);
        }
        soak.clock = Some(Stepped::by(due, SOAK_STEP));
        gate_fixture::PICK_CAP.set(Some(1));
        let ((), events) = gate_fixture::traced(|| soak.poll());
        gate_fixture::PICK_CAP.set(None);
        let picks = |event: &&PickEvent| matches!(event, PickEvent::Pick { .. });
        assert_eq!(
            (
                soak.reads.len(),
                soak.stalled,
                soak.failure(),
                events.iter().filter(picks).count()
            ),
            (0, 0, None, EBS.read_commands as usize),
            "each completion that stood posted on a read command as the deadlines came is credited: {events:?}"
        );
        let ended = soak.close();
        assert_eq!(ended.failure, None);
        assert!(matches!(ended.closed, Closed::Drained(_)));
    }
    assert_eq!(drain(&mut storage), Ok(()));
}

/// Control: a command written ahead of a deadline's poll is released by that poll's own pick and by no take. A
/// read stands on each of the shape's eight read commands: seven completions are posted, and the last read's
/// command was written and stands unrung, as a submit behind the pick of the poll before leaves it. The device
/// finishes what a ring releases before the next pick. The first ring of the poll that reads the clock at the
/// deadline, its own pick's, releases that one command and is the one ring of that poll, and the take behind it
/// credits the eighth read, so all eight end credited. A soak whose first pick reaped as a take does keeps the
/// command unrung and ends its read Stalled. A soak whose take polled through the ordinary pick, or that polled
/// the volume once more behind its takes, credits every read as well and rings twice, the second ring
/// releasing zero commands: the count of the rings tells that soak apart. The case counts the rings of the
/// poll's picks and, at the simulated device, the rings the poll made past a pick, which stay at zero.
#[test]
fn a_command_written_ahead_of_a_deadline_s_poll_is_released_by_that_poll_s_pick_alone() {
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let config = SoakConfig {
        patience: PATIENT.patience,
        ..SMALL_BODIES
    };
    let (mut soak, control, registry) = reserved_soak(&storage, &arena, config);
    publish(&mut soak, 0);
    let tokens = held_reads(&mut soak, &control, 0, EBS.read_commands - 1);
    soak.poll();
    for token in tokens {
        control.release(token);
        control.post(token);
    }
    registry.borrow_mut().unrung = true;
    assert_eq!(soak.read(0), Ok(()));
    registry.borrow_mut().unrung = false;
    assert_eq!(
        (soak.reads.len(), control.unrung().len(), soak.failure()),
        (EBS.read_commands as usize, 1, None),
        "premise: a read is out on every read command, and the last one's command stands unrung at the device"
    );
    let due =
        (soak.reads.iter().map(|read| read.deadline).max()).expect("a read on every read command");
    soak.clock = Some(Stepped::by(due, SOAK_STEP));
    registry.borrow_mut().completes_rung = true;
    let picks = registry.borrow().rung.len();
    let direct = control.rung().len();
    soak.poll();
    registry.borrow_mut().completes_rung = false;
    let rung = registry.borrow().rung[picks..].to_vec();
    assert_eq!(
        (
            rung.as_slice(),
            control.rung().len() - direct,
            soak.reads.len(),
            soak.stalled,
            soak.failure()
        ),
        (&[1][..], 0, 0, 0, None),
        "(the commands each ring of the poll's picks released, one entry a ring, the rings the poll made past \
         a pick, the reads the ledger holds, the reads marked Stalled, the failure)"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, None);
}

/// Control: the first take that finds the device with nothing to hand over ends the taking. One read is due and
/// the device keeps its command. The poll that reads the clock at the deadline makes two picks, its own and one
/// take's, and ends the read Stalled. A soak that went on taking until its bound makes a third pick, and one
/// that made no take makes one.
#[test]
fn a_due_read_the_device_keeps_ends_stalled_behind_the_poll_s_pick_and_one_take() {
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let config = SoakConfig {
        patience: PATIENT.patience,
        ..SMALL_BODIES
    };
    let (mut soak, control, _registry) = reserved_soak(&storage, &arena, config);
    publish(&mut soak, 0);
    let _kept = held_reads(&mut soak, &control, 0, 1);
    let read = &soak.reads[0];
    let stalled = SoakFailure::Stalled {
        run: read.run,
        id: read.id,
        op: read.op,
        deadline: read.deadline,
    };
    soak.clock = Some(Stepped::by(read.deadline, SOAK_STEP));
    let ((), events) = gate_fixture::traced(|| soak.poll());
    let picks = |event: &&PickEvent| matches!(event, PickEvent::Pick { .. });
    assert_eq!(
        (
            events.iter().filter(picks).count(),
            soak.reads.len(),
            soak.stalled,
            soak.failure()
        ),
        (2, 1, 1, Some(stalled)),
        "(the picks of the poll, the reads the ledger holds, the reads marked Stalled, the failure): {events:?}"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, Some(stalled));
}

/// A take whose reap took an entry from the device's queue is no idle take, though it handed nothing over. Two
/// due reads stand posted with a completion between them that matches no command, and each pick hands over one
/// completion. The poll's own pick takes the first read's; the first take's reap takes the unmatched completion,
/// which is no terminal and no read's bytes; the second take, the last the bound allows, takes the second
/// read's, and the poll ends with no read left and no failure. A soak that ends its taking at a take with
/// nothing to hand over stops at the unmatched completion and ends the second read Stalled with its completion
/// at the device.
#[test]
fn a_take_whose_reap_took_a_completion_of_no_command_does_not_end_the_taking() {
    use crate::storage::device::sim::Injection;
    use crate::storage::device::{Completion, DeviceStatus};
    let _uncapped = Uncapped;
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let config = SoakConfig {
        patience: PATIENT.patience,
        ..SMALL_BODIES
    };
    let (mut soak, control, _registry) = reserved_soak(&storage, &arena, config);
    publish(&mut soak, 0);
    let tokens = held_reads(&mut soak, &control, 0, 2);
    soak.poll();
    assert_eq!(
        (soak.reads.len(), soak.failure()),
        (2, None),
        "premise: the device holds both reads"
    );
    let due = (soak.reads.iter().map(|read| read.deadline).max()).expect("two reads");
    let stale = soak.volume.report().stale;
    control.release(tokens[0]);
    control.post(tokens[0]);
    // A later generation of the second read's slot, which no command holds.
    control.inject(
        Completion {
            token: CommandToken::from_raw(tokens[1].raw() + (1 << 16)),
            status: DeviceStatus::Kernel(4096),
        },
        Injection::Foreign,
    );
    control.release(tokens[1]);
    control.post(tokens[1]);
    soak.clock = Some(Stepped::by(due, SOAK_STEP));
    gate_fixture::PICK_CAP.set(Some(1));
    soak.poll();
    gate_fixture::PICK_CAP.set(None);
    assert_eq!(
        (
            soak.reads.len(),
            soak.stalled,
            soak.failure(),
            soak.volume.report().stale - stale
        ),
        (0, 0, None, 1),
        "(the reads the ledger holds, the reads marked Stalled, the failure, the completions that matched no \
         command)"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, None);
}

/// A stated limit, and not the wanted verdict: the taking can end at its bound while a due read's completion
/// stands posted. Two due reads stand posted with two completions between them that match no command, and each
/// pick hands over one completion. The poll's own pick takes the first read's. The table then holds one
/// command, the second read's, so the soak makes at most two takes. Each take's reap takes one unmatched
/// completion, which ends no command and spends that take, and neither take is idle. The taking ends at its
/// bound, behind three picks, and the judgment ends the second read Stalled with its completion still at the
/// device. A soak that took until an idle take, or under a wider bound, makes a fourth pick and credits the
/// read, and one that ended its taking at a take with nothing to hand over makes two picks.
/// The poll's one ring, its own pick's, releases zero commands: every command the device holds stood rung. Both
/// takes reap, the take that spends the last place of the bound among them. A soak whose take at the bound
/// polled through the ordinary pick makes the same three picks, ends the same read Stalled and rings twice.
/// The case counts the rings of the poll's picks and, at the simulated device, the rings the poll made past a
/// pick, which stay at zero.
#[test]
fn two_completions_of_no_command_spend_both_takes_and_the_posted_read_behind_them_ends_stalled() {
    use crate::storage::device::sim::Injection;
    use crate::storage::device::{Completion, DeviceStatus};
    let _uncapped = Uncapped;
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let config = SoakConfig {
        patience: PATIENT.patience,
        ..SMALL_BODIES
    };
    let (mut soak, control, registry) = reserved_soak(&storage, &arena, config);
    publish(&mut soak, 0);
    let tokens = held_reads(&mut soak, &control, 0, 2);
    soak.poll();
    assert_eq!(
        (soak.reads.len(), soak.failure()),
        (2, None),
        "premise: the device holds both reads"
    );
    let due = (soak.reads.iter().map(|read| read.deadline).max()).expect("two reads");
    let second = &soak.reads[1];
    let stalled = SoakFailure::Stalled {
        run: second.run,
        id: second.id,
        op: second.op,
        deadline: second.deadline,
    };
    let stale = soak.volume.report().stale;
    control.release(tokens[0]);
    control.post(tokens[0]);
    // Two later generations of the second read's slot, which no command holds.
    for generation in [1, 2] {
        control.inject(
            Completion {
                token: CommandToken::from_raw(tokens[1].raw() + (generation << 16)),
                status: DeviceStatus::Kernel(4096),
            },
            Injection::Foreign,
        );
    }
    control.release(tokens[1]);
    control.post(tokens[1]);
    soak.clock = Some(Stepped::by(due, SOAK_STEP));
    gate_fixture::PICK_CAP.set(Some(1));
    let rings = registry.borrow().rung.len();
    let direct = control.rung().len();
    let ((), events) = gate_fixture::traced(|| soak.poll());
    gate_fixture::PICK_CAP.set(None);
    let rung = registry.borrow().rung[rings..].to_vec();
    let picks = |event: &&PickEvent| matches!(event, PickEvent::Pick { .. });
    let posted: Vec<CommandToken> = (control.held().iter())
        .filter(|command| command.posted)
        .map(|command| command.token)
        .collect();
    assert_eq!(
        (
            events.iter().filter(picks).count(),
            rung.as_slice(),
            control.rung().len() - direct,
            soak.volume.report().stale - stale,
            soak.reads.len(),
            soak.stalled,
            soak.failure(),
            posted.as_slice()
        ),
        (3, &[0][..], 0, 2, 1, 1, Some(stalled), &tokens[1..]),
        "(the picks of the poll, the commands each ring of the poll's picks released, one entry a ring, the \
         rings the poll made past a pick, the completions that matched no command, the reads the ledger \
         holds, the reads marked Stalled, the failure, the commands whose completion stands posted at the \
         device): {events:?}"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, Some(stalled));
}

thread_local! {
    /// `CANCELLED_BEHIND` records `(read.id, read.stalled, traced_picks())` each time a close cancels a read.
    static CANCELLED_BEHIND: std::cell::RefCell<Vec<(u64, bool, usize)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// `traced_picks` counts the reserving double's picks since the active `traced` call began.
fn traced_picks() -> usize {
    gate_fixture::PICK_EVENTS.with_borrow(|events| {
        (events.iter().flatten())
            .filter(|event| matches!(event, PickEvent::Pick { .. }))
            .count()
    })
}

fn note_cancelled_behind(read: &super::Read) {
    CANCELLED_BEHIND.with_borrow_mut(|met| met.push((read.id, read.stalled, traced_picks())));
}

/// With one command left behind the poll of its gather, the close takes twice, then cancels the read whose
/// completion remains posted. The close compares zero bytes of that read.
/// Two workload reads stay held through the read-back.
/// At the second head of the read-back's loop that finds both reads held and unposted, the device posts four
/// completions, and from there it returns one per pick.
/// The device returns the first read's completion, two injected completions for later generations of the second
/// read's slot, then the second read's completion.
/// The second read's deadline falls after its cancel.
/// The test increments the second read's expected content generation.
/// Comparing the second read's bytes against the incremented generation would produce a `Bytes` failure.
/// The pick that completes the first read belongs to the gather ahead of the cancels, the poll and the takes
/// the close makes behind its read-back, and leaves one command in the table; the close's later polls drain.
/// The bound then allows two takes, and each take reaps one injected completion.
/// Three picks after the device posts the completions, the close cancels only the second read.
/// At its cancel, the second read's `stalled` flag is `false`, and the volume ends one read more `Cancelled`.
/// Because the soak requested the cancellation, the close reports its failure as `None`.
/// The volume counts both injected completions as stale.
/// The two-take bound leaves the second read's posted completion pending at its cancel.
/// The case runs under a patience of thirty seconds, read on the host's clock, and rests on none of it
/// expiring inside the read-back.
#[test]
fn two_completions_of_no_command_spend_both_takes_of_the_close_and_the_read_behind_them_is_cancelled_uncompared()
 {
    use crate::storage::device::sim::Injection;
    use crate::storage::device::{Completion, DeviceStatus};
    let _uncapped = Uncapped;
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let config = SoakConfig {
        patience: Duration::from_secs(30),
        ..SMALL_BODIES
    };
    let (mut soak, control, _registry) = reserved_soak(&storage, &arena, config);
    publish(&mut soak, 0);
    assert!(
        soak.witnesses.served,
        "premise: the volume served, so the close reads its key back"
    );
    let tokens = held_reads(&mut soak, &control, 0, 2);
    soak.poll();
    assert_eq!(
        (soak.reads.len(), soak.failure()),
        (2, None),
        "premise: the device holds both reads"
    );
    let last = soak.reads.last_mut().expect("two reads");
    last.generation += 1;
    let kept = last.id;
    let (stale, ended_cancelled) = {
        let report = soak.volume.report();
        (report.stale, report.cancelled)
    };
    let passes = Rc::new(Cell::new(0_u32));
    let posted_behind = Rc::new(Cell::new(0_usize));
    let (heads, picked, device) = (
        Rc::clone(&passes),
        Rc::clone(&posted_behind),
        control.clone(),
    );
    super::AT_EXPIRY.set(Some(Box::new(move |head| {
        let reads = |command: &crate::storage::device::sim::HeldCommand| {
            command.operation == Operation::Read && !command.posted
        };
        if head && heads.get() < 2 && device.held().iter().filter(|held| reads(held)).count() == 2 {
            heads.set(heads.get() + 1);
            if heads.get() == 2 {
                device.release(tokens[0]);
                device.post(tokens[0]);
                // Both injected completions name later generations of the second read's slot, so the volume
                // counts them as stale.
                for generation in [1, 2] {
                    device.inject(
                        Completion {
                            token: CommandToken::from_raw(tokens[1].raw() + (generation << 16)),
                            status: DeviceStatus::Kernel(4096),
                        },
                        Injection::Foreign,
                    );
                }
                device.release(tokens[1]);
                device.post(tokens[1]);
                gate_fixture::PICK_CAP.set(Some(1));
                picked.set(traced_picks());
            }
        }
    })));
    CANCELLED_BEHIND.take();
    soak.observe_cancel = Some(note_cancelled_behind);
    let (ended, _events) = gate_fixture::traced(|| soak.close());
    super::AT_EXPIRY.take();
    assert_eq!(
        passes.get(),
        2,
        "premise: the device posted its four completions at the second head of the read-back that found both \
         reads held and unposted"
    );
    let cancelled: Vec<(u64, bool, usize)> = (CANCELLED_BEHIND.take().into_iter())
        .map(|(id, stalled, picks)| (id, stalled, picks - posted_behind.get()))
        .collect();
    let (Closed::Drained(volume) | Closed::Retained(volume)) = ended.closed;
    let report = volume.report();
    assert_eq!(
        (
            cancelled.as_slice(),
            report.cancelled - ended_cancelled,
            report.stale - stale,
            ended.failure
        ),
        (&[(kept, false, 3)][..], 1, 2, None),
        "(the reads whose cancel the close requested, each by its identity, its Stalled mark and the picks \
         between the posting and the request, the reads the volume ended Cancelled, the completions the volume \
         counted as stale, the close's failure)"
    );
}

/// A take whose reaping pick took the ends of parts is busy though it ended no read, so the taking goes on to
/// the take that ends the reads. The soak runs over the shipped driver of the kind `hdd` on its scripted native
/// layer. Five reads of one command each are due, the most that leave in parts beside one another: the driver
/// cuts a read in parts of 32,768 bytes, eight for a body above seven parts, and sends a read whole where it
/// finds five reads at the device. So the driver sent 40 requests. The script orders them by address, the five
/// first parts ahead of the five second parts and so on to the five eighth parts, and lets each completion
/// poll find eight finished, the most one pick of the soak's volume takes. A read ends behind its eighth part,
/// and the eighth parts are entries 36 to 40. The ordinary pick of the deadline's poll takes entries 1 to 8 and
/// ends no command, so the table holds five commands behind the poll and the bound is six takes. The first
/// three takes reap entries 9 to 16, 17 to 24 and 25 to 32, and none ends a read; the fourth reaps entries 33
/// to 40, which end all five: one ordinary poll, four reaping polls, every read credited. A soak that ends its
/// taking at a take that ended no read stops behind the first take and ends all five reads Stalled.
#[test]
fn five_due_reads_that_the_hdd_driver_splits_in_eight_parts_are_credited_behind_takes_that_end_no_read()
 {
    use crate::failover::evidence::Registrant;
    use crate::storage::device::{
        scripted_finishes_by_address, scripted_hdd_over, scripted_medium, scripted_registrants,
    };
    const ADDRESS: &str = "scripted:soak-hdd-parts";
    const READS: usize = 5;
    const PARTS: usize = 8;
    let hdd = AttachShape::expected(DeviceKind::Hdd, 8192);
    let part = AttachShape::read_part_bytes(DeviceKind::Hdd).expect("the kind hdd reads in parts");
    assert_eq!(
        (
            hdd.buffer_bytes,
            hdd.read_commands,
            part,
            AttachShape::whole_beside(DeviceKind::Hdd)
        ),
        (262_144, 8, 32_768, Some(8)),
        "premise: a command of the kind hdd moves 262,144 bytes, its shape holds eight read commands, a read \
         leaves in parts of 32,768 bytes, and a read that finds fewer than eight reads at the device leaves in them"
    );
    let config = SoakConfig {
        patience: PATIENT.patience,
        body_cap: (hdd.buffer_bytes - 4096) as usize,
        ..SMOKE
    };
    let validated = storage_config(&config, &QUICK_BOUND, crate::storage::test_recovery(), &hdd)
        .expect("the soak's storage configuration");
    let storage = storage_indexed(&validated, &QUICK_BOUND, TestPlatform::heap(4096))
        .expect("the soak's storage");
    set_clock(&storage, &[Some(1)]);
    let arena = arena_with(
        TestPlatform::heap(4096),
        Some(gate_fixture::limits()),
        hdd.maintenance_pool(DeviceKind::Hdd),
        &hdd,
        None,
    )
    .expect("the soak's arena");
    let grant = (SPDK.queue_depth, QUEUE_ENTRIES, hdd.buffer_bytes);
    let mut disk = scripted_hdd_over(ADDRESS, grant);
    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(probe.range(4096).unwrap());
    drop(probe);
    disk.set_reservation_limits(gate_fixture::limits());
    disk.set_facts_as(DeviceKind::Hdd, facts_for(1 << 30, hdd.buffer_bytes));
    scripted_medium();
    let holder = Registrant {
        cntlid: 1,
        holder: true,
        pair: gate_fixture::own(),
    };
    scripted_registrants(None, gate_fixture::encode_report(2, &[holder]));
    let volume = attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        ServingAuthority::fixture(),
        hdd.table_depth,
    )
    .map_err(|(error, _)| error)
    .expect("the soak's attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, config, Vec::new());
    soak.clock = Some(Stepped::by(0, SOAK_STEP));
    for _ in 0..200 {
        if soak.live {
            break;
        }
        soak.poll();
    }
    assert!(
        soak.live && soak.failure().is_none(),
        "premise: the soak's volume is live: {:?}",
        soak.failure()
    );
    assert_eq!(soak.fill(0), Ok(()));
    for _ in 0..100 {
        if soak.published[0].is_some() {
            break;
        }
        soak.poll();
    }
    let body = soak.published[0].as_ref().map(|held| held.len);
    assert!(
        body.is_some_and(|len| len > (PARTS - 1) * part as usize),
        "premise: key 0 is published with a body above seven parts: {body:?}, {:?}",
        soak.failure()
    );
    let submits = |calls: &[Call]| calls.iter().filter(|call| **call == Call::Submit).count();
    let before = submits(&calls());
    for _ in 0..READS {
        assert_eq!(soak.read(0), Ok(()));
    }
    let table = soak.volume.table_report();
    assert_eq!(
        (
            soak.reads.len(),
            submits(&calls()) - before,
            table.pending + table.abandoned,
            soak.failure()
        ),
        (READS, READS * PARTS, READS as u32, None),
        "premise: five reads are out, each one command that the driver sent as eight requests, forty in all, \
         and the table holds their five commands"
    );
    let due = (soak.reads.iter().map(|read| read.deadline).max()).expect("five reads");
    scripted_finishes_by_address(&[8; 5]);
    soak.clock = Some(Stepped::by(due, SOAK_STEP));
    let ahead = calls().len();
    soak.poll();
    let polled = calls().split_off(ahead);
    let made = |poll: Call| polled.iter().filter(|call| **call == poll).count();
    assert_eq!(
        (
            made(Call::Poll),
            made(Call::Reap),
            soak.reads.len(),
            soak.stalled,
            soak.failure()
        ),
        (1, 4, 0, 0, None),
        "(the ordinary completion polls of the deadline's poll, its reaping polls, one for each take, the \
         reads the ledger holds, the reads marked Stalled, the failure): {polled:?}"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, None);
}

/// A take reaches a due read's completion that the full pick of the deadline's poll left at the device. A read
/// stands on each of the shape's eight read commands, and the open fill holds one write at the device. As the
/// clock reaches the reads' deadlines nine completions stand posted, one more than a pick takes: seven reads',
/// the write's and then the eighth read's. The pick of the poll that reads the clock there comes back filled to
/// its limit of eight and leaves the eighth read's completion at the device. One take hands that completion
/// over, the ledger then holds no read, and the poll ends behind two picks with every read credited. A soak
/// that sweeps its deadlines behind one poll of the volume ends the eighth read Stalled. So does one that ends
/// its taking where the poll's pick came back full, reading a full pick as a drained device, and each case of
/// picks of one completion passes that soak, since no pick of theirs comes back full.
#[test]
fn a_due_read_that_the_full_pick_of_the_deadline_s_poll_left_at_the_device_is_credited_by_one_take()
{
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let config = SoakConfig {
        patience: PATIENT.patience,
        ..SMALL_BODIES
    };
    let (mut soak, control, _registry) = reserved_soak(&storage, &arena, config);
    publish(&mut soak, 0);
    let reads = held_reads(&mut soak, &control, 0, EBS.read_commands);
    let written = write_tokens(&control).len();
    assert_eq!(soak.fill(1), Ok(()));
    soak.poll();
    let write = *write_tokens(&control)
        .get(written)
        .expect("premise: the open fill submitted a write");
    assert_eq!(
        control.try_hold(write),
        Ok(()),
        "premise: the write is pending"
    );
    assert_eq!(
        (
            soak.reads.len(),
            soak.filling.is_some(),
            control.held().len(),
            soak.failure()
        ),
        (EBS.read_commands as usize, true, 9, None),
        "premise: a read on every read command and the open fill's one write, each with a command the device \
         holds, and no other command there"
    );
    let due =
        (soak.reads.iter().map(|read| read.deadline).max()).expect("a read on every read command");
    let (last, ahead) = reads.split_last().expect("eight reads");
    for token in ahead.iter().chain([&write, last]) {
        control.release(*token);
        control.post(*token);
    }
    assert_eq!(
        (control.deliverable(), control.pending()),
        (9, 0),
        "premise: nine completions stand posted, the eighth read's behind the write's, and the device holds \
         no other command"
    );
    soak.clock = Some(Stepped::by(due, SOAK_STEP));
    let ((), events) = gate_fixture::traced(|| soak.poll());
    let picks: Vec<(usize, usize)> = (events.iter())
        .filter_map(|event| match event {
            PickEvent::Pick { limit, raw } => Some((*limit, *raw)),
            PickEvent::Drained(_) => None,
        })
        .collect();
    assert_eq!(
        (
            picks.as_slice(),
            soak.reads.len(),
            soak.stalled,
            soak.failure()
        ),
        (&[(8, 8), (8, 1)][..], 0, 0, None),
        "(each pick of the poll by its limit and the completions it handed over, the reads the ledger holds, \
         the reads marked Stalled, the failure)"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, None);
}

/// The close compares the last of seven posted workload reads where each pick of the driver hands over one
/// completion of the device. Seven reads are held through the read-back, whose one read takes the shape's eighth
/// read operation, and posted in the order of their submits as it ends, and from there on a pick takes one. The
/// soak expects another generation of the last read, so its bytes fail the compare, and the close ends with that
/// key's `Bytes` failure. A close that polls once ahead of its cancels takes one completion, cancels the last
/// read with its bytes unread, and ends with no failure.
#[test]
fn the_close_compares_the_seventh_posted_workload_read_under_picks_of_one_completion() {
    let _uncapped = Uncapped;
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let config = SoakConfig {
        patience: PATIENT.patience,
        ..SMALL_BODIES
    };
    let (mut soak, control, _registry) = reserved_soak(&storage, &arena, config);
    publish(&mut soak, 0);
    assert!(
        soak.witnesses.served,
        "premise: the volume served, so the close reads its key back"
    );
    let tokens = held_reads(&mut soak, &control, 0, 7);
    soak.poll();
    assert_eq!(
        (soak.reads.len(), soak.failure()),
        (7, None),
        "premise: the device holds every read"
    );
    let last = soak.reads.last_mut().expect("seven reads");
    last.generation += 1;
    let misread = SoakFailure::Bytes {
        key: 0,
        generation: last.generation,
    };
    let passes = Rc::new(Cell::new(0_u32));
    let (heads, device) = (Rc::clone(&passes), control.clone());
    super::AT_EXPIRY.set(Some(Box::new(move |head| {
        let reads = |command: &crate::storage::device::sim::HeldCommand| {
            command.operation == Operation::Read && !command.posted
        };
        // The second pass's head stands behind the read-back's one read, which no hold kept at the device.
        if head && heads.get() < 2 && device.held().iter().filter(|held| reads(held)).count() == 7 {
            heads.set(heads.get() + 1);
            if heads.get() == 2 {
                for token in &tokens {
                    device.release(*token);
                    device.post(*token);
                }
                gate_fixture::PICK_CAP.set(Some(1));
            }
        }
    })));
    let ended = soak.close();
    super::AT_EXPIRY.take();
    assert_eq!(
        passes.get(),
        2,
        "premise: the device posted the seven reads at the head of the read-back's last pass"
    );
    assert_eq!(ended.failure, Some(misread));
}

/// The terminal of a cancelled command takes a place of a pick, so the commands the soak abandoned count among
/// what a deadline's taking must get through. Eight reads of one key are out, one on each read command of the
/// shape, and the soak cancels the first seven, whose commands the table keeps abandoned. The device posts those
/// seven completions and then the last read's, each pick of the driver hands over one completion, and the poll
/// that reads the clock at that read's deadline credits it. A soak that sweeps behind one poll of the volume
/// ends the read Stalled behind one abandoned terminal, and so does one that counts its takes from the commands
/// the table holds attached, one here, behind two.
#[test]
fn a_posted_read_behind_the_terminals_of_seven_cancelled_reads_is_credited_at_its_deadline() {
    const ABANDONED: usize = 7;
    let _uncapped = Uncapped;
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let config = SoakConfig {
        patience: PATIENT.patience,
        ..SMALL_BODIES
    };
    let (mut soak, control, _registry) = reserved_soak(&storage, &arena, config);
    publish(&mut soak, 0);
    let tokens = held_reads(&mut soak, &control, 0, ABANDONED as u32 + 1);
    for at in 0..ABANDONED {
        soak.cancel(at);
    }
    soak.poll();
    let table = soak.volume.table_report();
    assert_eq!(
        (soak.reads.len(), table.abandoned, soak.failure()),
        (1, ABANDONED as u32, None),
        "premise: the ledger holds the last read, and the table keeps the cancelled reads' commands abandoned"
    );
    // Posted in the order of their submits, the abandoned commands' completions stand ahead of the last read's.
    for token in tokens {
        control.release(token);
        control.post(token);
    }
    let due = soak.reads[0].deadline;
    soak.clock = Some(Stepped::by(due, SOAK_STEP));
    gate_fixture::PICK_CAP.set(Some(1));
    soak.poll();
    gate_fixture::PICK_CAP.set(None);
    assert_eq!(
        (soak.reads.len(), soak.stalled, soak.failure()),
        (0, 0, None),
        "the read's completion stood posted at the poll that read the clock at its deadline"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, None);
    assert!(matches!(ended.closed, Closed::Drained(_)));
}

/// A poll at which no read's deadline has come picks the device's completions once: a further take belongs to a
/// deadline alone. Eight reads stand posted, one on each read command of the shape, none is due, and each pick
/// of the driver hands over one completion: the one pick takes one, and the seven behind it wait for the next
/// polls.
#[test]
fn a_poll_at_which_no_read_is_due_picks_the_device_s_completions_once() {
    let _uncapped = Uncapped;
    let storage = soak_storage(&SMALL_BODIES, TestPlatform::heap(4096));
    let arena = sim_arena();
    let config = SoakConfig {
        patience: PATIENT.patience,
        ..SMALL_BODIES
    };
    let (mut soak, control, _registry) = reserved_soak(&storage, &arena, config);
    publish(&mut soak, 0);
    let tokens = held_reads(&mut soak, &control, 0, 8);
    for token in tokens {
        control.release(token);
        control.post(token);
    }
    gate_fixture::PICK_CAP.set(Some(1));
    let ((), events) = gate_fixture::traced(|| soak.poll());
    gate_fixture::PICK_CAP.set(None);
    let picks = |event: &&PickEvent| matches!(event, PickEvent::Pick { .. });
    assert_eq!(
        (
            events.iter().filter(picks).count(),
            soak.reads.len(),
            soak.failure()
        ),
        (1, 7, None),
        "one pick, which takes one of the eight completions: {events:?}"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, None);
}

#[test]
fn the_soak_s_attach_inputs_equal_the_ebs_shape_member_by_member() {
    let validated = storage_config(&SMOKE, &QUICK_BOUND, crate::storage::test_recovery(), &EBS)
        .expect("the smoke configuration");
    let volume = validated.volume();
    assert_eq!(
        (
            volume.read_ops,
            volume.read_commands,
            volume.read_ahead,
            volume.metadata_commands
        ),
        (
            EBS.read_ops,
            EBS.read_commands,
            EBS.read_ahead,
            EBS.metadata_commands
        )
    );
    assert_eq!(SPDK.queue_depth, u32::from(EBS.table_depth));
    for arena in [serving_arena(), sim_arena()] {
        let pools = arena.config();
        for kind in [PoolKind::ReadResponse, PoolKind::ReceiveWrite] {
            assert_eq!(pools.pool(kind).buffer_len, EBS.buffer_bytes, "{kind:?}");
        }
        let maintenance = pools.pool(PoolKind::Maintenance);
        assert_eq!(
            (maintenance.count, maintenance.buffer_len),
            (16, 262_144),
            "a buffer of the shape's command length for each of the 16 reads a warm load keeps outstanding"
        );
        assert_eq!(
            (
                pools.pool(PoolKind::Reservation).buffer_len,
                pools.backing_len()
            ),
            (4096, 12_582_912),
            "with two reservation buffers of 4 KiB the soak's arena maps six 2 MiB hugepages"
        );
    }

    let (storage, arena) = (smoke_storage(), sim_arena());
    let (disk, _control) = sim_device();
    let (disk, _registry) = reserving(disk);
    assert_eq!(shape_admitted(&storage, &arena, &disk, &EBS), Ok(()));
    let volume = attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        ServingAuthority::fixture(),
        EBS.table_depth,
    )
    .map_err(|(error, _)| error)
    .expect("the soak's attach over a device that grants the shape");
    assert_eq!(volume.table_report().depth, EBS.table_depth);
    let read = volume.read_shape();
    assert_eq!(
        (read.read_ops, read.read_ahead, read.response_buffer_len),
        (EBS.read_ops, EBS.read_ahead, EBS.buffer_bytes)
    );
    assert_eq!(volume.segment_len(), EBS.buffer_bytes as usize);
    assert_eq!(
        read.read_windows * read.chunk_len,
        EBS.buffer_bytes,
        "one read command spans a whole buffer"
    );
    assert_eq!(
        volume.write_share(),
        5,
        "behind 8 read commands, 1 metadata command and the driver's 2 reservation commands, fills' writes take 5 of the table's 16 slots"
    );
}

#[test]
fn the_soak_s_arena_maps_six_hugepages_at_every_registrant_count_the_input_check_admits() {
    let env = Environment::detached();
    for (registrants, report, buffer) in [
        (1, 192, 4096),
        (62, 4096, 4096),
        (63, 4160, 8192),
        (2046, 131_072, 131_072),
        (2047, 131_136, 262_144),
        (4094, 262_144, 262_144),
    ] {
        let limits = ReservationLimits::new(registrants, 2, 10, 20).unwrap();
        assert_eq!(
            limits.report_bytes(),
            report,
            "{registrants}: premise: the Report's bytes"
        );
        let arena = arena_with(
            TestPlatform::heap(4096),
            Some(limits),
            EBS.maintenance_pool(DeviceKind::Ebs),
            &EBS,
            None,
        )
        .expect("the soak's arena");
        let pools = arena.config();
        assert_eq!(
            (
                pools.pool(PoolKind::Reservation).buffer_len,
                pools.backing_len()
            ),
            (buffer, 12_582_912),
            "{registrants} registrants"
        );
        let registered = registration_tests::registered_within(&env, &arena, 12 << 20)
            .expect("the arena registers under a memlock limit of 12 MiB");
        let _ = registration_tests::undone(registered);
        assert_eq!(release(arena), Ok(()), "{registrants} registrants");
    }
}

#[test]
fn a_warm_open_over_the_soak_s_arena_keeps_each_of_its_eight_reads_outstanding_at_once() {
    use crate::storage::warm_read::{Table, held_open, wide, wide_tenure};
    let arena = arena_with(
        TestPlatform::heap(4096),
        None,
        EBS.maintenance_pool(DeviceKind::Ebs),
        &EBS,
        None,
    )
    .expect("the soak's arena");
    let (store, named, suffix, _) = wide_tenure();
    let storage = wide(|limits| {
        limits.input_bytes = 16 * 16_384;
        limits.output_bytes = 24 * limits.input_bytes;
    });
    let table = Table {
        depth: EBS.table_depth,
        reserving: false,
        staggered: false,
    };
    let open = held_open(storage, (&store, named, suffix), &arena, table);
    assert_eq!(
        (open.held, open.peak),
        (8, 8),
        "the checkpoint's 11 units take 3 reads and the suffix's 18 blocks 5, each of at most 16,384 bytes, the \
         device's transfer, and the arena's 16 maintenance buffers hold all 8 at the device at once"
    );
}

#[test]
fn the_device_acceptance_mode_s_arena_maps_one_hugepage_and_registers_under_a_memlock_limit_the_soak_run_s_arena_is_refused_at()
 {
    let limits = super::acceptance::limits().expect("the mode's reservation limits");
    let arena =
        inspection_arena(TestPlatform::heap(4096), limits, None).expect("the inspection arena");
    let pools = arena.config();
    assert_eq!(pools.backing_len(), 2_097_152);
    let counts = PoolKind::ALL.map(|kind| (kind, pools.pool(kind).count));
    assert_eq!(
        counts
            .iter()
            .filter(|(_, count)| *count > 0)
            .collect::<Vec<_>>(),
        [&(PoolKind::Reservation, 2)],
        "the arena holds the mode's two reservation buffers alone"
    );
    assert_eq!(pools.pool(PoolKind::Reservation).buffer_len, 4096);
    let env = Environment::detached();
    let registered = registration_tests::registered_within(&env, &arena, 4 << 20)
        .expect("the mode's arena registers under a memlock limit of 4 MiB");
    let _ = registration_tests::undone(registered);
    assert_eq!(release(arena), Ok(()));
    let serving = serving_arena();
    assert_eq!(
        registration_tests::registered_within(&env, &serving, 4 << 20).err(),
        Some(RegistrationStep::Capacity(Capacity::Memlock(Memlock {
            limit: 4 << 20,
            extent: 12 << 20,
        }))),
        "the soak run's arena of 12 MiB is refused under that limit"
    );
    let registered = registration_tests::registered_within(&env, &serving, 12 << 20)
        .expect("the soak run's arena registers under a memlock limit of 12 MiB");
    let _ = registration_tests::undone(registered);
    assert_eq!(release(serving), Ok(()));
}

#[test]
fn the_smoke_workload_over_a_reserving_driver_reaches_the_smoke_profile_s_witnesses_and_closes_with_no_failure()
 {
    let mut storage = smoke_storage();
    let arena = sim_arena();
    {
        let (mut soak, control, registry) = reserved_soak(&storage, &arena, SMOKE);
        assert_eq!(
            soak.volume.write_share(),
            5,
            "the driver's two reservation commands leave fills' writes five slots"
        );
        assert_eq!(
            registry.borrow().log.get(..3),
            Some(&gate_log()[..]),
            "the gate registered, acquired and read its Report"
        );
        let (mut healed_at, mut held_at, mut quiet_at) = (None, None, None);
        for step in 0..2_000 {
            let (before, cuts) = (soak.witnesses(), soak.windows());
            let _ = soak.step();
            let after = soak.witnesses();
            let (cut, live) = (soak.windows() > cuts, soak.reads.len());
            if cut && live == 0 && !before.held_read {
                assert!(
                    !after.held_read,
                    "step {step}: a cut with no read live leaves the witness unset"
                );
                quiet_at = quiet_at.or(Some(step));
            }
            if after.healed && !before.healed {
                let read = soak.heal.expect("a heal read was issued");
                assert!(
                    !soak.unresolved().contains(&read) && soak.failure().is_none(),
                    "step {step}: the heal read {read} completed with its exact bytes: {:?}",
                    soak.failure()
                );
                healed_at = Some(step);
            }
            if after.held_read && !before.held_read {
                assert!(
                    cut && live > 0,
                    "step {step}: the cut of this step found a read live: a cut {cut}, {live} reads"
                );
                held_at = Some(step);
            }
        }
        assert!(
            matches!((quiet_at, held_at), (Some(quiet), Some(held)) if quiet < held),
            "premise: a cut with no read live, at step {quiet_at:?}, ran ahead of the first cut over a live read, at step {held_at:?}"
        );
        assert_eq!(soak.failure(), None);
        let reached = soak.witnesses();
        assert!(
            reached.served && reached.queue_full && healed_at.is_some() && held_at.is_some(),
            "the workload served, met the volume's refusal for its read operations, healed at step {healed_at:?} and cut over a live read at step {held_at:?}: {reached:?}"
        );
        let held = (0..10_000)
            .find_map(|_| {
                let last = last_read(&control);
                let _ = soak.step();
                last_read(&control)
                    .filter(|token| Some(*token) != last && control.try_hold(*token).is_ok())
            })
            .expect("the workload issued a read the device holds");
        for _ in 0..2_000 {
            if soak.reads.len() == 1 {
                break;
            }
            soak.poll();
        }
        assert_eq!(soak.reads.len(), 1, "every read but the held one settled");
        let (id, cuts) = (soak.reads[0].id, soak.windows());
        for _ in 0..=STEPS_PER_WINDOW {
            if soak.windows() > cuts {
                break;
            }
            let _ = soak.step();
        }
        assert!(
            soak.windows() > cuts && soak.unresolved().contains(&id),
            "a cut ran with the held read live"
        );
        let written = String::from_utf8(soak.receipt.clone()).expect("the receipt is text");
        let cut = written
            .lines()
            .rev()
            .find(|line| line.contains("\"cut\""))
            .expect("the receipt holds a cut line");
        let unresolved = cut
            .split("\"unresolved\": [")
            .nth(1)
            .and_then(|rest| rest.split(']').next())
            .expect("the cut line lists its unresolved identities");
        assert!(
            unresolved
                .split(", ")
                .any(|listed| listed == id.to_string()),
            "the last cut lists the held read {id} as unresolved: {cut}"
        );
        control.release(held);
        for _ in 0..200 {
            let _ = soak.step();
        }
        assert_eq!(soak.failure(), None);
        let ended = soak.close();
        assert_eq!(ended.failure, None);
        assert!(matches!(ended.closed, Closed::Drained(_)));
        let receipt = String::from_utf8(ended.receipt).expect("the receipt is text");
        let lifecycles: Vec<&str> = receipt
            .lines()
            .filter(|line| line.contains("\"lifecycle\""))
            .collect();
        let last = receipt.lines().last().expect("the receipt holds a line");
        assert_eq!(
            lifecycles,
            [last],
            "the receipt ends on its one lifecycle line"
        );
        for field in [
            "\"lifecycle\": \"drained\"",
            "\"unsettled\": 0, \"reads\": 0, \"commands_pending\": 0, \"commands_abandoned\": 0",
            "\"failure\": \"None\"",
            "\"cancelled\": 0, \"stalled\": 0, \"missing\": 0",
            "queue_full: true",
            "held_read: true",
            "healed: true",
            "served: true",
        ] {
            assert!(last.contains(field), "{field}: {last}");
        }
    }
    assert_eq!(drain(&mut storage), Ok(()));
    assert_eq!(storage.phase(), Phase::Drained);
}

#[test]
fn a_soak_refused_at_its_gate_prints_each_other_registrant_of_the_authority_s_last_report_once() {
    crate::exact_child::run(
        "soak::bound_tests::a_soak_refused_at_its_gate_prints_each_other_registrant_of_the_authority_s_last_report_once",
        Duration::from_secs(120),
        || {
            use std::os::fd::AsFd;

            use crate::failover::evidence::{Pair, Registrant};
            use crate::failover::identity::{Epoch, Exhid, Incarnation, Key};
            use crate::storage::{GateRefusal, GateStep, MetadataOutcome};
            let dir = state("gate-foreign");
            let row = |cntlid, holder, pair| Registrant {
                cntlid,
                holder,
                pair,
            };
            let other = Pair {
                exhid: Exhid::new(
                    *b"\x01\x23\x45\x67\x89\xab\xcd\xef\xfe\xdc\xba\x98\x76\x54\x32\x10",
                )
                .unwrap(),
                key: Key::new(Epoch::new(3).unwrap(), Incarnation::new(9).unwrap()),
            };
            let foreign = gate_fixture::foreign();
            let registrant = GateRefusal::ForeignRegistrant;
            let acquire = GateRefusal::CommandFailed(GateStep::Acquire);
            let two = vec![
                row(20, false, foreign),
                row(21, false, foreign),
                row(22, false, other),
            ];
            let mut unread = vec![row(20, true, foreign)];
            unread.extend((0..8).map(|at| {
                let pair = Pair {
                    exhid: Exhid::new([0x30 + at; 16]).unwrap(),
                    key: Key::new(
                        Epoch::new(4 + u32::from(at)).unwrap(),
                        Incarnation::new(1).unwrap(),
                    ),
                };
                row(30 + u16::from(at), false, pair)
            }));
            let mut cases = vec![
                ("registrant", two.clone(), 0, registrant, false, 0),
                ("interrupted", two, 0, registrant, true, 0),
                ("unread", unread, 2, acquire, false, 0),
            ];
            cases.extend((0..4).map(|spent| {
                (
                    "acquire",
                    vec![row(20, true, foreign)],
                    2,
                    acquire,
                    false,
                    spent,
                )
            }));
            for (case, rows, rtype, refusal, interrupted, spent) in cases {
                let log = dir.join(format!("{case}-{spent}"));
                let file = fs::File::create(&log).unwrap();
                let storage = smoke_storage();
                let arena = sim_arena();
                let (disk, control) = sim_device();
                let (disk, registry) = reserving(disk);
                registry.borrow_mut().entries.extend(rows);
                registry.borrow_mut().rtype = rtype;
                let volume = attach(
                    &storage,
                    &arena,
                    disk,
                    ScriptedClock::trusted(),
                    ServingAuthority::fixture(),
                    EBS.table_depth,
                )
                .map_err(|(error, _)| error)
                .expect("the soak's attach");
                let reader = storage.register().unwrap();
                let mut soak = Soak::new(&storage, volume, reader, SMOKE, Vec::new());
                soak.device = Some(control);
                let ended = crate::exact_child::on_standard_error(file.as_fd(), || {
                    for _ in 0..200 {
                        if interrupted && registry.borrow().log.len() == 3 {
                            soak.interrupt();
                        }
                        if soak.failure().is_some() {
                            break;
                        }
                        soak.poll();
                    }
                    gate_fixture::SPENT_PICKS.set(spent);
                    let failure = soak.close().failure;
                    gate_fixture::SPENT_PICKS.set(0);
                    failure
                });
                let line = |host: &str, key: &str| {
                    format!(
                        "kestrike-soak: the serving authority's last Report beside {refusal:?} lists another registrant: host ID {host}, key {key}\n"
                    )
                };
                let first = line("02020202020202020202020202020202", "0x0000000200000001");
                let second = line("0123456789abcdeffedcba9876543210", "0x0000000300000009");
                let replaced = "kestrike-soak: replaced: Interrupted: a SIGTERM, SIGINT or SIGHUP ended the run before its duration. The run ends with the failure below, whose act is the one to follow\n";
                let lines = match case {
                    "acquire" => first,
                    "unread" => String::new(),
                    "interrupted" => first + &second + replaced,
                    _ => first + &second,
                };
                assert_eq!(
                    fs::read_to_string(&log).unwrap(),
                    lines,
                    "{case} behind {spent} empty picks"
                );
                let recorded = SoakFailure::Metadata {
                    outcome: MetadataOutcome::Unfenced(refusal),
                };
                assert_eq!(ended.ok().flatten(), Some(recorded), "{case}");
            }
            remove(&dir);
        },
    );
}

/// `Soak::poll` records `GateRefusal::ForeignRegistrant` while the standard error pipe is full, and the
/// registrant line arrives after the reader drains the fill.
#[test]
fn a_gate_refusal_s_registrant_lines_arrive_where_standard_error_took_nothing_in_the_refusal_s_turn()
 {
    crate::exact_child::run(
        "soak::bound_tests::a_gate_refusal_s_registrant_lines_arrive_where_standard_error_took_nothing_in_the_refusal_s_turn",
        Duration::from_secs(120),
        || {
            use std::io::Read;

            use crate::failover::evidence::{Pair, Registrant};
            use crate::failover::identity::{Epoch, Exhid, Incarnation, Key};
            use crate::storage::{GateRefusal, MetadataOutcome};
            let other = Pair {
                exhid: Exhid::new([0x41; 16]).unwrap(),
                key: Key::new(Epoch::new(3).unwrap(), Incarnation::new(9).unwrap()),
            };
            let storage = smoke_storage();
            let arena = sim_arena();
            let (disk, control) = sim_device();
            let (disk, registry) = reserving(disk);
            registry.borrow_mut().entries.push(Registrant {
                cntlid: 22,
                holder: false,
                pair: other,
            });
            let volume = attach(
                &storage,
                &arena,
                disk,
                ScriptedClock::trusted(),
                ServingAuthority::fixture(),
                EBS.table_depth,
            )
            .map_err(|(error, _)| error)
            .expect("the soak's attach");
            let reader = storage.register().unwrap();
            let mut soak = Soak::new(&storage, volume, reader, SMOKE, Vec::new());
            soak.device = Some(control);
            let (saved, mut reader, mut writer) = piped_standard_error();
            let fill = filled(&mut writer, 0);
            for _ in 0..200 {
                if soak.failure().is_some() {
                    break;
                }
                soak.poll();
            }
            let recorded = SoakFailure::Metadata {
                outcome: MetadataOutcome::Unfenced(GateRefusal::ForeignRegistrant),
            };
            assert_eq!(soak.failure(), Some(recorded), "premise: the gate refused");
            let mut taken = vec![0; fill];
            reader.read_exact(&mut taken).unwrap();
            assert!(taken.iter().all(|byte| *byte == b'.'), "the pipe's fill");
            let failure = soak.close().failure;
            let held = drained(saved, reader, writer);
            assert_eq!(
                String::from_utf8(held).unwrap(),
                "kestrike-soak: the serving authority's last Report beside ForeignRegistrant lists another registrant: host ID 41414141414141414141414141414141, key 0x0000000300000009\n"
            );
            assert_eq!(failure, Some(recorded));
        },
    );
}

fn refused_before_the_attach(
    address: &'static str,
    (entries, max_transfer): (u32, u32),
    closed: bool,
    words: &str,
) {
    let (env, arena) = (Environment::detached(), serving_arena());
    let (mut storage, log) = logged_soak_storage();
    if closed {
        storage.close();
        assert_eq!(
            storage.register().err(),
            Some(RegisterError::Closed),
            "premise: the storage refuses a reader"
        );
    }
    let mut registration = registration_tests::registered(&env, &arena);
    let grant = (SPDK.queue_depth, entries, max_transfer);
    let mut disk = scripted_silent_over(address, &mut registration, 1 << 22, grant);
    serve(&mut disk);
    let seen = watch(&mut disk, address, &log);
    let outcome = driven(&mut storage, &arena, registration, disk)
        .expect("the controller stopped, so the run hands its outcome back");
    assert_eq!(
        outcome,
        Err(format!("attach shape: {words} of {EBS:?}; {ACT}")),
        "closed: {closed}"
    );
    assert!(
        !scripted_device_commanded(),
        "a refused shape reaches the device with no command"
    );
    assert_drained_after_the_proven_stop(address, &seen, &storage, &log);
}

#[test]
fn a_grant_whose_buffer_is_below_the_record_chunk_ends_the_run_with_the_shape_s_refusal() {
    for (address, closed, entries) in [
        ("scripted:soak-shape-header-fit", false, QUEUE_ENTRIES),
        ("scripted:soak-shape-header-fit-closed", true, QUEUE_ENTRIES),
        ("scripted:soak-shape-header-fit-and-table", false, 16),
    ] {
        refused_before_the_attach(
            address,
            (entries, 4096),
            closed,
            "the driver's largest usable transfer of 4096 bytes selects a buffer below the record chunk of 8192 bytes; \
             HeaderFit { granted: 4096, chunk: 8192 }",
        );
    }
}

#[test]
fn a_device_whose_queue_grants_fewer_commands_than_the_table_ends_the_run_with_the_shape_s_refusal()
{
    for (address, closed) in [
        ("scripted:soak-shape-table", false),
        ("scripted:soak-shape-table-closed", true),
    ] {
        refused_before_the_attach(
            address,
            (16, 262_144),
            closed,
            "the driver's effective queue takes 12 commands, fewer than the shape's 16; \
             Table(DepthExceedsDevice { depth: 16, queue_depth: 12 })",
        );
    }
}

#[test]
fn the_soak_s_recovery_helpers_run_on_every_allowed_cpu_but_the_owner_core() {
    let allowed = CpuSet::current().unwrap();
    let core = allowed.cpus().next().expect("an allowed CPU");
    let limits = recovery(core as u32).unwrap();
    let mut expected = allowed;
    expected.remove(core);
    assert_eq!(limits.cpus, expected);
}

fn on_the_higher_of_two_cpus<T: Send>(
    named: impl Fn(u32, u32) -> T + Send,
) -> Option<(u32, u32, T)> {
    let ran = move || {
        let allowed = CpuSet::current().unwrap();
        let (low, high) = (
            allowed.cpus().next().unwrap(),
            allowed.cpus().last().unwrap(),
        );
        if low == high {
            crate::bind::fixture::not_run("the case needs two CPUs its thread may use");
            return None;
        }
        let bind = |cpus: &[usize]| CpuSet::from_cpus(cpus).unwrap().apply_current().unwrap();
        let (lower, higher) = (u32::try_from(low).unwrap(), u32::try_from(high).unwrap());
        let named = (0..1000).find_map(|_| {
            bind(&[high]);
            bind(&[low, high]);
            let ahead = current_cpu();
            let named = named(lower, higher);
            let rebound = CpuSet::current().unwrap() != CpuSet::from_cpus(&[low, high]).unwrap();
            (ahead == Some(higher) && (rebound || current_cpu() == Some(higher))).then_some(named)
        });
        let named = named.unwrap_or_else(|| {
            panic!("premise: a thread bound to CPU {high} and then to CPUs {low} and {high} runs on CPU {high}")
        });
        Some((lower, higher, named))
    };
    std::thread::scope(|scope| scope.spawn(ran).join().unwrap())
}

#[test]
fn a_run_on_a_cpu_at_the_environment_s_limit_names_an_allowed_core_below_it() {
    let named = |low, high| (core_below(high), recovery(low).map(|limits| limits.cpus));
    let Some((low, high, named)) = on_the_higher_of_two_cpus(named) else {
        return;
    };
    let other = CpuSet::from_cpus(&[high as usize]).unwrap();
    assert_eq!(
        named,
        (Ok(low), Ok(other)),
        "the limit is CPU {high}, where the thread runs, and the recovery CPUs behind the named core are the thread's other CPU"
    );
}

#[test]
fn a_run_on_a_cpu_below_the_environment_s_limit_names_the_cpu_it_runs_on() {
    let Some((_, high, named)) = on_the_higher_of_two_cpus(|_, high| core_below(high + 1)) else {
        return;
    };
    assert_eq!(named, Ok(high));
}

#[test]
fn a_run_allowed_no_cpu_below_the_environment_s_limit_is_refused_with_the_limit_and_the_act() {
    let alone = |_, high: u32| {
        let lone = CpuSet::from_cpus(&[high as usize]).unwrap();
        lone.apply_current().unwrap();
        core_below(high)
    };
    let Some((_, high, named)) = on_the_higher_of_two_cpus(alone) else {
        return;
    };
    assert_eq!(
        named,
        Err(format!(
            "environment core: this thread runs on CPU {high} and may use no CPU below {high}, the native \
             environment's limit on a core's number; allow the run a CPU below {high} and one CPU more, and run \
             again"
        ))
    );
}

#[test]
fn the_soak_s_recovery_cpus_equal_the_cell_rig_s_for_one_mask() {
    let rules = |mask: CpuSet, owner: usize| {
        let core = u32::try_from(owner).unwrap();
        let soak = recovery(core).map(|limits| limits.cpus).ok();
        let rig = cell_cpus_of(Ok(mask), Ok(core))
            .map(|pair| pair.recovery())
            .ok();
        (soak, rig)
    };
    let compared = || {
        let mask = CpuSet::current().unwrap();
        let first = mask.cpus().next().expect("the thread may use a CPU");
        let last = mask.cpus().last().unwrap();
        let outside = (0..).find(|&cpu| !mask.contains(cpu)).unwrap();
        for owner in [first, last, outside] {
            let rest: Vec<usize> = mask.cpus().filter(|&cpu| cpu != owner).collect();
            let held = (!rest.is_empty()).then(|| CpuSet::from_cpus(&rest).unwrap());
            assert_eq!(
                rules(mask, owner),
                (held, held),
                "the soak's set and the rig's, each against the CPUs of {mask:?} other than the owner's {owner}"
            );
        }
        mask
    };
    compared();
    let lowest = CpuSet::current().unwrap().cpus().next().unwrap();
    let lone = CpuSet::from_cpus(&[lowest]).unwrap();
    let alone = || {
        lone.apply_current().unwrap();
        (compared(), rules(lone, lowest))
    };
    let (one, refused) = std::thread::scope(|scope| scope.spawn(alone).join().unwrap());
    assert_eq!(
        one, lone,
        "the comparison's thread may use CPU {lowest} alone"
    );
    assert_eq!(
        refused,
        (None, None),
        "the soak's rule and the rig's each refuse a mask of the owner's CPU {lowest} alone"
    );
}

/// What the scripted driver's quiesce saw just before it read the registers
/// that prove its stop: the count of the storage's `Unmap` calls so far, and
/// whether the controller was attached.
type Seen = Rc<Cell<Option<(usize, bool)>>>;

/// Arms `disk`, the scripted driver at `address`, so that its quiesce stores
/// in the returned cell the count of `Unmap` calls in `log` and whether the
/// controller is attached, just before it reads the registers that prove the
/// stop.
fn watch<N: Native>(disk: &mut SpdkDisk<'_, N>, address: &'static str, log: &Log) -> Seen {
    let seen = Seen::default();
    let (log, cell) = (log.clone(), Rc::clone(&seen));
    disk.stall_before_proof(move || {
        cell.set(Some((
            log.calls(Op::Unmap).len(),
            scripted_attached(address),
        )));
    });
    seen
}

/// Runs `drive` over `storage` under [`PATIENT`] and [`QUICK_BOUND`], with
/// the scripted controller's registers reading enabled and ready at the
/// run's sample, and returns the run's outcome, concluded with the drain's
/// result, when the stop succeeded, the stop's error otherwise.
fn driven<N: Native>(
    storage: &mut Storage<TestPlatform>,
    arena: &BufferArena<TestPlatform>,
    registration: ArenaRegistration<'_>,
    disk: SpdkDisk<'_, N>,
) -> Result<Result<Option<SoakFailure>, String>, String> {
    scripted_registers(false);
    drive(
        storage,
        arena,
        registration,
        disk,
        PATIENT,
        (serving(), crate::storage::next_session()),
        &QUICK_BOUND,
        Vec::new(),
    )
    .map(|(outcome, _watchdog)| outcome)
}

/// Asserts that a run whose stop succeeded drained its storage after the
/// controller proved its stop: the quiesce that proved the stop saw the
/// controller attached and every storage mapping still mapped, and after
/// the run the controller is detached, every storage mapping is unmapped
/// once in reverse order of acquisition, and the storage is `Drained`.
fn assert_drained_after_the_proven_stop(
    address: &str,
    seen: &Seen,
    storage: &Storage<TestPlatform>,
    log: &Log,
) {
    assert_eq!(
        seen.get(),
        Some((0, true)),
        "no storage mapping is unmapped before the attached controller proved its stop"
    );
    assert!(
        !scripted_attached(address),
        "the controller detached before the run ended"
    );
    assert_unmapped_in_reverse(log);
    assert_eq!(storage.phase(), Phase::Drained);
}

/// Asserts that a run whose stop failed left the storage unfinalized: the
/// quiesce that proved the stop saw the controller attached and every
/// storage mapping still mapped, and after the error every storage mapping
/// is still mapped and the storage is short of `Drained`.
fn assert_undrained_after_the_failed_stop(seen: &Seen, storage: &Storage<TestPlatform>, log: &Log) {
    assert_eq!(seen.get(), Some((0, true)));
    assert!(
        log.calls(Op::Unmap).is_empty(),
        "a failed stop leaves every storage mapping mapped: {:?}",
        log.calls(Op::Unmap)
    );
    assert_ne!(storage.phase(), Phase::Drained);
}

/// A run that fails verification drains its storage only after the
/// controller proved its stop. The driver's quiesce counts the storage's
/// `Unmap` calls just before it reads the registers that prove the stop, so
/// a drain that ran ahead of the stop shows as a nonzero count there. After
/// the run the controller is detached and every storage mapping is unmapped
/// once, in reverse order of acquisition.
#[test]
fn a_verify_failure_unmaps_the_storage_only_after_the_controller_proved_its_stop() {
    const ADDRESS: &str = "scripted:soak-order-verify";
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 8),
    );
    let (mut storage, log) = logged_storage(None);
    let mut registration = registration_tests::mistranslated(&env, &arena);
    let mut disk = scripted_silent(ADDRESS, &mut registration, 1 << 22);
    let seen = watch(&mut disk, ADDRESS, &log);
    let outcome = driven(&mut storage, &arena, registration, disk)
        .expect("the controller stopped, so the run hands its outcome back");
    let error = outcome.expect_err("the verify failed the run");
    assert!(error.starts_with("verify: "), "{error}");
    assert_drained_after_the_proven_stop(ADDRESS, &seen, &storage, &log);
}

fn serving_arena() -> BufferArena<TestPlatform> {
    arena_with(
        TestPlatform::heap(4096),
        Some(reservation_limits()),
        EBS.maintenance_pool(DeviceKind::Ebs),
        &EBS,
        None,
    )
    .expect("the soak's arena")
}

pub(super) fn smoke_storage() -> Storage<TestPlatform> {
    soak_storage(&SMOKE, TestPlatform::heap(4096))
}

pub(super) fn soak_storage(config: &SoakConfig, platform: TestPlatform) -> Storage<TestPlatform> {
    let validated = storage_config(config, &QUICK_BOUND, crate::storage::test_recovery(), &EBS)
        .expect("the soak's storage configuration");
    let storage = storage_indexed(&validated, &QUICK_BOUND, platform).expect("the soak's storage");
    set_clock(&storage, &[Some(1)]);
    storage
}

/// When a fill larger than 64 KiB reaches `decide_admission`, the soak records `SoakFailure::Fill`.
const SMALL_BODIES: SoakConfig = SoakConfig {
    body_cap: 64 << 10,
    ..SMOKE
};

fn logged_soak_storage() -> (Storage<TestPlatform>, Log) {
    let (platform, log) = logged_platform(None);
    let storage = soak_storage(&SMALL_BODIES, platform);
    assert!(
        !log.mapped().is_empty() && log.calls(Op::Unmap).is_empty(),
        "premise: the storage holds every mapping it made: {:?}",
        log.all()
    );
    (storage, log)
}

/// The scripted namespace advertises `QUEUE_ENTRIES` as its maximum I/O queue size.
const QUEUE_ENTRIES: u32 = 256;

/// A scripted driver at `address` that asks for the soak's queue depth of a namespace advertising `QUEUE_ENTRIES`
/// entries and the EBS shape's buffer size as its largest transfer. The driver holds `address` in the process's
/// set of attached addresses from here to its detach, and `address` is the case's own to the process's end, as
/// `take_address` of the storage's attach tests states.
fn granting(
    address: &str,
    registration: &mut ArenaRegistration<'_>,
) -> SpdkDisk<'static, crate::storage::device::Scripted> {
    let grant = (SPDK.queue_depth, QUEUE_ENTRIES, EBS.buffer_bytes);
    scripted_silent_over(address, registration, 1 << 22, grant)
}

/// The reservation bounds of the runs' scripted drivers, which `serving_arena`
/// also sizes its reservation pool for. The attach gate ends a Register left
/// outstanding for more than the preempt timeout, which it counts in
/// microseconds of the serving clock, and `drive` reads that clock from the
/// host's boot time. No two readings differ by more than `u64::MAX`, so the
/// deadline never ends the Register of a device that does not answer the
/// gate, however long the host takes over a step of the run.
fn reservation_limits() -> ReservationLimits {
    ReservationLimits::new(3, 2, 10, u64::MAX).unwrap()
}

/// Installs on the scripted driver the reservation limits and the attach
/// facts the volume attach reads: a device of 1 GiB that takes commands of
/// up to `EBS.buffer_bytes`.
fn serve<N: Native>(disk: &mut SpdkDisk<'_, N>) {
    disk.set_reservation_limits(reservation_limits());
    disk.set_facts(facts_for(1 << 30, EBS.buffer_bytes));
}

/// A run past verification ends with the controller detached and every
/// storage mapping unmapped once, in reverse order of acquisition: the
/// registration verifies, the volume attaches, the soak steps its seeded
/// workload until a fill fails and closes `NeverServing`, and the storage
/// ends `Drained`. The silent device leaves every command pending, so the
/// volume closes with a command outstanding and its own close takes the
/// quiesce hook: the hook shows the workload ended with the controller
/// attached and every storage mapping still mapped.
/// `a_stop_refused_at_unregistration_after_a_run_returns_its_error_with_the_storage_mapped`
/// shows that the drain waits for the stop's unregistration on this path.
/// The run reads the process-wide close request and parks its thread when a
/// stop stays unproven, so the test runs in a child process of its own,
/// which a parked run fails at the child's deadline.
#[test]
fn a_run_past_verification_ends_with_the_controller_detached_and_every_storage_mapping_unmapped_in_reverse()
 {
    crate::exact_child::run(
        "soak::bound_tests::a_run_past_verification_ends_with_the_controller_detached_and_every_storage_mapping_unmapped_in_reverse",
        Duration::from_secs(120),
        || {
            const ADDRESS: &str = "scripted:soak-order-run";
            let (env, arena) = (Environment::detached(), serving_arena());
            let (mut storage, log) = logged_soak_storage();
            let mut registration = registration_tests::registered(&env, &arena);
            let mut disk = granting(ADDRESS, &mut registration);
            serve(&mut disk);
            let seen = watch(&mut disk, ADDRESS, &log);
            let outcome = driven(&mut storage, &arena, registration, disk)
                .expect("the controller stopped, so the run hands its outcome back");
            assert_eq!(
                outcome,
                Ok(Some(SoakFailure::NeverServing)),
                "the soak ran its workload and closed its volume"
            );
            assert_drained_after_the_proven_stop(ADDRESS, &seen, &storage, &log);
        },
    );
}

/// A stop refused at unregistration after a run past verification returns
/// its error with every storage mapping still mapped. A second device lease
/// of the registration stays outstanding: the controller proves its stop and
/// the registration records it, the unregistration refuses, and the
/// controller stays attached. The run reads the process-wide close request
/// and parks its thread when a stop stays unproven, so the test runs in a
/// child process of its own, which a parked run fails at the child's
/// deadline.
#[test]
fn a_stop_refused_at_unregistration_after_a_run_returns_its_error_with_the_storage_mapped() {
    crate::exact_child::run(
        "soak::bound_tests::a_stop_refused_at_unregistration_after_a_run_returns_its_error_with_the_storage_mapped",
        Duration::from_secs(120),
        || {
            const ADDRESS: &str = "scripted:soak-order-run-unregister";
            let (env, arena) = (Environment::detached(), serving_arena());
            let (mut storage, log) = logged_soak_storage();
            let mut registration = registration_tests::registered(&env, &arena);
            let mut disk = granting(ADDRESS, &mut registration);
            serve(&mut disk);
            let _live = registration.device_attached();
            let seen = watch(&mut disk, ADDRESS, &log);
            let error = driven(&mut storage, &arena, registration, disk)
                .expect_err("the registration keeps a device that proved no stop");
            assert!(error.starts_with("unregister: "), "{error}");
            assert!(
                calls().contains(&Call::Register),
                "the run attached its volume, whose gate's Register reached the device"
            );
            assert!(scripted_attached(ADDRESS));
            assert_undrained_after_the_failed_stop(&seen, &storage, &log);
        },
    );
}

#[test]
fn a_stop_refused_behind_a_recorded_failure_names_the_failure_in_its_error_and_in_the_receipt() {
    crate::exact_child::run(
        "soak::bound_tests::a_stop_refused_behind_a_recorded_failure_names_the_failure_in_its_error_and_in_the_receipt",
        Duration::from_secs(120),
        || {
            use super::bound::{Begun, guarded};
            const ADDRESS: &str = "scripted:soak-stop-behind-failure";
            let (env, arena) = (Environment::detached(), serving_arena());
            let (mut storage, _log) = logged_soak_storage();
            let mut registration = registration_tests::registered(&env, &arena);
            let mut disk = granting(ADDRESS, &mut registration);
            serve(&mut disk);
            let _live = registration.device_attached();
            scripted_registers(false);
            let bound = BoundConfig {
                run: Duration::from_millis(50),
                ..QUICK_BOUND
            };
            let mut written = Vec::new();
            let receipt = Begun {
                receipt: &mut written,
                begun: false,
            };
            let outcome = guarded(receipt, PATIENT.patience, |_, receipt| {
                let limits = (serving(), crate::storage::next_session());
                let driven = drive(
                    &mut storage,
                    &arena,
                    registration,
                    disk,
                    PATIENT,
                    limits,
                    &bound,
                    receipt,
                );
                driven.and_then(|(outcome, _watchdog)| outcome)
            });
            let error = outcome.expect_err("the registration keeps a device that proved no stop");
            assert!(
                error.starts_with("unregister: ") && error.contains("the failure NeverServing"),
                "the stop's error names the failure the run recorded: {error}"
            );
            let text = String::from_utf8(written).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            let [.., lifecycle, last] = lines.as_slice() else {
                panic!("the receipt holds a lifecycle line and a last line: {text}");
            };
            assert!(
                lifecycle.contains("\"failure\": \"Some(NeverServing)\""),
                "{lifecycle}"
            );
            assert!(
                last.contains("\"concluded\": \"error\"") && last.contains("NeverServing"),
                "the receipt's last line names the failure beside the stop's error: {last}"
            );
        },
    );
}

type Register = for<'a> fn(&'a Environment, &'a BufferArena<TestPlatform>) -> ArenaRegistration<'a>;

/// A driver leased from another registration supplies the mismatched stop
/// proof that triggers the refusal.
fn assert_a_stop_refused_at_the_record_leaves_the_storage_mapped(
    address: &'static str,
    register: Register,
) {
    let (env, arena, other) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 8),
        arena_on(TestPlatform::heap(4096), 16, 8),
    );
    let (mut storage, log) = logged_storage(None);
    let registration = register(&env, &arena);
    let mut leasing = registration_tests::registered(&env, &other);
    let mut disk = scripted_silent(address, &mut leasing, 1 << 22);
    let seen = watch(&mut disk, address, &log);
    let error = driven(&mut storage, &arena, registration, disk)
        .expect_err("the registration refuses another registration's stop proof");
    assert!(error.starts_with("device stopped: "), "{error}");
    assert_undrained_after_the_failed_stop(&seen, &storage, &log);
}

/// A stop refused at the device-stopped record returns its error with every
/// storage mapping still mapped: the registration refuses a stop proof that
/// another registration's lease produced, before any unregistration.
#[test]
fn a_stop_refused_at_the_device_stopped_record_returns_its_error_with_the_storage_mapped() {
    assert_a_stop_refused_at_the_record_leaves_the_storage_mapped(
        "scripted:soak-order-record",
        registration_tests::registered,
    );
}

#[test]
fn a_stop_refused_at_the_device_stopped_record_after_a_verify_failure_returns_its_error_with_the_storage_mapped()
 {
    assert_a_stop_refused_at_the_record_leaves_the_storage_mapped(
        "scripted:soak-order-record-verify",
        registration_tests::mistranslated,
    );
}

/// A stop refused at unregistration after a verification failure returns its
/// error with every storage mapping still mapped, and the stopped controller
/// stays attached under the registration the refused unregistration left in
/// place.
#[test]
fn a_stop_refused_at_unregistration_after_a_verify_failure_returns_its_error_with_the_storage_mapped()
 {
    const ADDRESS: &str = "scripted:soak-order-unregister";
    let (env, arena) = (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 8),
    );
    let (mut storage, log) = logged_storage(None);
    let mut registration = registration_tests::mistranslated(&env, &arena);
    let mut disk = scripted_silent(ADDRESS, &mut registration, 1 << 22);
    // A second device lease of the registration stays outstanding, so the
    // unregistration refuses.
    let _live = registration.device_attached();
    let seen = watch(&mut disk, ADDRESS, &log);
    let error = driven(&mut storage, &arena, registration, disk)
        .expect_err("the registration keeps a device that proved no stop");
    assert!(error.starts_with("unregister: "), "{error}");
    assert!(
        scripted_attached(ADDRESS),
        "the stopped controller stays attached under the kept registration"
    );
    assert_undrained_after_the_failed_stop(&seen, &storage, &log);
}

/// Whether `env` counts exactly `live` registrations. The count is a private
/// field; the environment's `Debug` form shows it through a shared
/// reference, so the read works while a registration borrows the
/// environment.
fn counts_registrations(env: &Environment, live: u32) -> bool {
    format!("{env:?}").contains(&format!(
        "registrations: Registrations(Mutex {{ data: {live},"
    ))
}

/// Within the stop, the controller proves its stop before the registration
/// is undone. When the driver's quiesce is about to read the registers that
/// prove the stop, the environment still counts the run's registration and
/// the controller is attached; once the run returned, the environment counts
/// no registration, the controller is detached and the storage is `Drained`.
#[test]
fn the_registration_is_still_held_when_the_controller_proves_its_stop() {
    const ADDRESS: &str = "scripted:soak-order-registration-held";
    // The quiesce hook is `'static`, so the environment it reads is leaked
    // and lives for the process.
    let env: &'static Environment = Box::leak(Box::new(Environment::detached()));
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let (mut storage, _) = logged_storage(None);
    assert!(counts_registrations(env, 0), "{env:?}");
    let mut registration = registration_tests::mistranslated(env, &arena);
    assert!(counts_registrations(env, 1), "{env:?}");
    let mut disk = scripted_silent(ADDRESS, &mut registration, 1 << 22);
    let held = Rc::new(Cell::new(None));
    let cell = Rc::clone(&held);
    disk.stall_before_proof(move || {
        cell.set(Some((
            counts_registrations(env, 1),
            scripted_attached(ADDRESS),
        )));
    });
    let outcome = driven(&mut storage, &arena, registration, disk)
        .expect("the controller stopped, so the run hands its outcome back");
    outcome.expect_err("the verify failed the run");
    assert_eq!(
        held.get(),
        Some((true, true)),
        "the registration is held and the controller attached when the stop is proved"
    );
    assert!(
        counts_registrations(env, 0),
        "the stop unregistered once the controller proved it: {env:?}"
    );
    assert!(!scripted_attached(ADDRESS));
    assert_eq!(storage.phase(), Phase::Drained);
}

pub(super) fn binding(kind: DeviceKind, device: u16, serial: &str) -> NvmeBinding {
    NvmeBinding {
        volume: "vol-0a".into(),
        bdf: "0000:00:1f.0".into(),
        nsid: 1,
        sector_size: 4096,
        capacity: 1 << 30,
        original_driver: "nvme".into(),
        original_override: None,
        kind,
        serial: serial.into(),
        pci: (0x1d0f, device),
    }
}

pub(in crate::soak) fn store_opened(
    host: &crate::bind::Host,
    lock: &mut OwnerLock,
) -> Result<
    (
        NvmeBinding,
        crate::failover::records::Reach,
        super::store::Opened,
        Option<crate::storage::device::DeviceClaim>,
    ),
    String,
> {
    let super::bound::Recorded { nvme, .. } = super::bound::recorded(host, lock)?;
    let (nvme, reach, prepared, claim) = super::bound::store_prepared(host, lock, nvme)?;
    Ok((nvme, reach, prepared.activate()?, claim))
}

/// The name and bytes of each file in the state directory's soak store, in
/// name order; `None` while the store directory is absent.
///
/// # Panics
///
/// `store_files` panics if the store path names a symlink or another
/// non-directory entry, or if reading the metadata of an existing path, the
/// listing or a file fails.
pub(super) fn store_files(state: &Path) -> Option<Vec<(OsString, Vec<u8>)>> {
    let dir = state.join(STORE_DIR);
    match fs::symlink_metadata(&dir) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => panic!("{}: {error}", dir.display()),
        Ok(meta) => assert!(meta.is_dir(), "{} is no directory", dir.display()),
    }
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (entry.file_name(), fs::read(entry.path()).unwrap())
        })
        .collect();
    files.sort();
    Some(files)
}

#[test]
fn the_store_listing_reads_none_for_an_absent_store_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let state = state("store-listing");
    let store = state.join(STORE_DIR);
    let absent = store_files(&state);
    fs::create_dir(&store).unwrap();
    let empty = store_files(&state);
    fs::write(store.join("b"), b"two").unwrap();
    fs::write(store.join("a"), b"one").unwrap();
    let held = store_files(&state);
    fs::remove_file(store.join("a")).unwrap();
    fs::remove_file(store.join("b")).unwrap();
    fs::remove_dir(&store).unwrap();
    fs::write(&store, b"a file").unwrap();
    let file = std::panic::catch_unwind(|| store_files(&state)).is_err();
    let beneath_a_file = std::panic::catch_unwind(|| store_files(&store)).is_err();
    fs::remove_file(&store).unwrap();
    let elsewhere = state.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::write(elsewhere.join("a"), b"one").unwrap();
    std::os::unix::fs::symlink(&elsewhere, &store).unwrap();
    let link = std::panic::catch_unwind(|| store_files(&state)).is_err();
    fs::remove_file(&store).unwrap();
    fs::remove_file(elsewhere.join("a")).unwrap();
    fs::remove_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &store).unwrap();
    let dangling = std::panic::catch_unwind(|| store_files(&state)).is_err();
    fs::remove_file(&store).unwrap();
    fs::create_dir(&store).unwrap();
    fs::write(store.join("a"), b"one").unwrap();
    fs::set_permissions(&store, fs::Permissions::from_mode(0o000)).unwrap();
    let denied = fs::read_dir(&store).is_err();
    let unlisted = std::panic::catch_unwind(|| store_files(&state)).is_err();
    fs::set_permissions(&store, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(store.join("b")).unwrap();
    let unread = std::panic::catch_unwind(|| store_files(&state)).is_err();
    fs::remove_dir(store.join("b")).unwrap();
    fs::remove_file(store.join("a")).unwrap();
    fs::remove_dir(&store).unwrap();
    remove(&state);
    assert_eq!(absent, None);
    assert_eq!(empty, Some(Vec::new()));
    assert_eq!(
        held,
        Some(vec![
            (OsString::from("a"), b"one".to_vec()),
            (OsString::from("b"), b"two".to_vec()),
        ])
    );
    assert!(file, "a store path that is a file panics");
    assert!(link, "a store path that is a symbolic link panics");
    assert!(
        dangling,
        "a store path that is a symbolic link to an absent target panics"
    );
    let lenient: Vec<&str> = [
        (
            beneath_a_file,
            "a metadata error other than not-found on the store path",
        ),
        (!denied || unlisted, "a store whose listing is denied"),
        (unread, "an entry whose read fails beside a readable file"),
    ]
    .into_iter()
    .filter_map(|(panicked, arm)| (!panicked).then_some(arm))
    .collect();
    assert_eq!(lenient, Vec::<&str>::new(), "each of these panics");
}

/// The soak store records the first session's `ebs` volume.
#[test]
fn a_binding_of_another_ebs_volume_refuses_at_the_store_and_leaves_its_files() {
    let ebs = binding(DeviceKind::Ebs, 0x8061, "vol0a");
    let other = NvmeBinding {
        volume: "vol-0b".into(),
        serial: "vol0b".into(),
        ..binding(DeviceKind::Ebs, 0x8061, "vol0a")
    };
    let other_by_volume_alone = NvmeBinding {
        volume: "vol-0b".into(),
        ..binding(DeviceKind::Ebs, 0x8061, "vol0a")
    };
    let state = state("second-ebs-volume");
    let mut lock = OwnerLock::acquire(&state).unwrap();
    let malformed = NvmeBinding {
        volume: "vol0a".into(),
        ..ebs.clone()
    };
    let malformed_refused = session(&mut lock, &malformed).map(|session| session.epoch().get());
    let unparsed_off_serial = NvmeBinding {
        volume: "volume-0c".into(),
        ..ebs.clone()
    };
    let unparsed_refused =
        session(&mut lock, &unparsed_off_serial).map(|session| session.epoch().get());
    let off_serial_with_no_store =
        session(&mut lock, &other_by_volume_alone).map(|session| session.epoch().get());
    let no_store = store_files(&state);
    let first = session(&mut lock, &ebs).unwrap().epoch().get();
    let before = store_files(&state);
    let refused = session(&mut lock, &other).map(|session| session.epoch().get());
    let by_volume_alone =
        session(&mut lock, &other_by_volume_alone).map(|session| session.epoch().get());
    let after = store_files(&state);
    let second = session(&mut lock, &ebs).unwrap().epoch().get();
    drop(lock);
    remove(&state);
    assert_eq!(
        malformed_refused,
        Err("soak store: the mappings' volume ID".to_owned()),
        "an ebs binding whose volume ID does not parse refuses"
    );
    assert!(
        crate::storage::device::recorded_identity(&unparsed_off_serial).is_err(),
        "premise: the serial rule refuses the binding whose volume ID does not parse"
    );
    assert_eq!(
        unparsed_refused,
        Err("soak store: the mappings' volume ID".to_owned()),
        "the volume ID's parse runs ahead of the serial rule"
    );
    assert_eq!(
        off_serial_with_no_store, by_volume_alone,
        "the serial rule refuses the same way with no store present"
    );
    assert_eq!(
        no_store, None,
        "the refused volume ID and the refused serial leave no store"
    );
    let refused = refused.unwrap_err();
    assert!(
        refused.contains("soak store: shard 1 names") && refused.contains("not vol-0b"),
        "{refused}"
    );
    assert_eq!(
        by_volume_alone,
        Err(
            "the mappings record kind ebs with serial \"vol0a\", whose identity row the driver refuses for volume vol-0b"
                .to_owned()
        ),
        "a binding of another volume that keeps the first volume's serial breaks the serial rule ahead of the store"
    );
    assert!(
        (before.iter().flatten()).any(|(name, _)| name == "shard-1"),
        "premise: the first session left its shard record: {before:?}"
    );
    assert_eq!(after, before);
    assert_eq!((first, second), (2, 4));
}

/// A refusal must preserve the soak store's presence and contents both before and after the first `usable` run.
/// The result lists each refusal that differs from the expected one or changes the store, with the epochs of the
/// two `usable` sessions.
fn refused_around_one_run<S, C>(
    subject: &mut S,
    state: &Path,
    cases: &[C],
    mut refused: impl FnMut(&mut S, &C) -> (bool, String),
    mut usable: impl FnMut(&mut S) -> u32,
) -> (Vec<String>, (u32, u32)) {
    assert_eq!(store_files(state), None, "premise: no soak store");
    let mut wrong = Vec::new();
    let mut refuse_each = |subject: &mut S, stage: &str| {
        let before = store_files(state);
        for case in cases {
            let (as_expected, refusal) = refused(subject, case);
            if !as_expected || store_files(state) != before {
                wrong.push(format!("{stage}, {refusal}"));
            }
        }
    };
    refuse_each(subject, "no store");
    let first = usable(subject);
    refuse_each(subject, "a store of one run");
    let second = usable(subject);
    (wrong, (first, second))
}

#[test]
fn a_binding_of_a_namespace_or_a_geometry_no_attach_accepts_refuses_before_the_soak_store() {
    let ebs = binding(DeviceKind::Ebs, 0x8061, "vol0a");
    let unusable = [
        (
            NvmeBinding {
                nsid: 0,
                ..ebs.clone()
            },
            "namespace ID 0x0,",
        ),
        (
            NvmeBinding {
                nsid: u32::MAX,
                ..ebs.clone()
            },
            "namespace ID 0xffffffff,",
        ),
        (
            NvmeBinding {
                sector_size: 0,
                ..ebs.clone()
            },
            "sector size 0 and capacity 1073741824,",
        ),
        (
            NvmeBinding {
                capacity: 0,
                ..ebs.clone()
            },
            "sector size 4096 and capacity 0,",
        ),
        (
            NvmeBinding {
                sector_size: 256,
                ..ebs.clone()
            },
            "sector size 256 and capacity 1073741824,",
        ),
        (
            NvmeBinding {
                sector_size: 512,
                capacity: 4097,
                ..ebs.clone()
            },
            "sector size 512 and capacity 4097,",
        ),
    ];
    let state = state("unusable-binding");
    let mut lock = OwnerLock::acquire(&state).unwrap();
    let (wrong, epochs) = refused_around_one_run(
        &mut lock,
        &state,
        &unusable,
        |lock, (nvme, named)| {
            let refused = session(lock, nvme).map(|session| session.epoch().get());
            let names = refused.as_ref().is_err_and(|error| error.contains(named));
            (names, format!("{named} {refused:?}"))
        },
        |lock| session(lock, &ebs).unwrap().epoch().get(),
    );
    drop(lock);
    remove(&state);
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(epochs, (2, 4), "the bump is the usable binding's alone");
}

/// The attach check rejects crossed mappings: `nvme` on the EBS PCI pair and `ebs` on either instance-store PCI pair.
/// Both checks preserve the soak store's presence and contents.
#[test]
fn a_binding_of_a_kind_the_driver_does_not_attach_refuses_before_the_soak_store() {
    use super::policy::tests::{UNRULED, mapped};
    use crate::bind::authority_tests::Setup;
    use crate::failover::records::Reach;
    let _assumed = crate::storage::device::assume_label(DeviceKind::Hdd);
    let unattachable = [
        (DeviceKind::Hdd, 0xcd02, Some(Reach::Instance)),
        (DeviceKind::Nvme, 0x8061, None),
        (DeviceKind::Ebs, 0xcd01, None),
        (DeviceKind::Ebs, 0xcd02, None),
    ];
    for (kind, device, reach) in unattachable {
        assert_eq!(
            crate::bind::identity_row(kind, (0x1d0f, device)).map(|row| row.reach),
            reach,
            "premise: {kind} on {device:04x} is an identity row of that reach, or a crossed mapping"
        );
    }
    let mut setup = Setup::new();
    let host = setup.host().clone();
    let state = setup.state.clone();
    let open = |setup: &mut Setup| {
        store_opened(&host, &mut setup.lock).map(|(_, _, opened, _)| opened.session.epoch().get())
    };
    let (wrong, epochs) = refused_around_one_run(
        &mut setup,
        &state,
        &unattachable,
        |setup, &(kind, device, reach)| {
            mapped(setup, kind, (0x1d0f, device));
            let refused: Result<u32, String> = open(setup);
            let expected = match reach {
                Some(_) => UNRULED.to_owned(),
                None => {
                    format!("the mappings record kind {kind}, which the driver does not attach")
                }
            };
            (
                refused.as_ref() == Err(&expected),
                format!("{kind} on {device:04x}: {refused:?}"),
            )
        },
        |setup| {
            mapped(setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
            open(setup).unwrap()
        },
    );
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(
        epochs,
        (2, 4),
        "both checks precede the session, so the two `ebs` runs receive sessions 2 and 4"
    );
}

#[test]
fn a_second_single_reach_soak_of_one_mapping_ends_at_the_device_lock_ahead_of_its_shard_bump() {
    use super::policy::tests::mapped;
    use crate::bind::authority_tests::Setup;
    use crate::storage::device::DeviceClaim;
    let first = Setup::new();
    let mut second = Setup::new();
    let host = first.host().clone();
    let nvme = mapped(&first, DeviceKind::Nvme, (0x1d0f, 0xcd01));
    assert_eq!(mapped(&second, DeviceKind::Nvme, (0x1d0f, 0xcd01)), nvme);
    let held = format!(
        "attach: {}",
        SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock)
    );
    let open = |setup: &mut Setup| {
        store_opened(&host, &mut setup.lock)
            .map(|(_, _, opened, claim)| (opened.read.read().value().attempts, claim))
    };
    let owner = DeviceClaim::acquire(&host, &nvme).unwrap();
    let refused = open(&mut second).map(|(attempts, _)| attempts);
    assert_eq!(refused, Err(held.clone()));
    assert_eq!(store_files(&second.state), None, "no soak store");
    drop(owner);
    let (attempts, claim) = open(&mut second).unwrap();
    assert_eq!(attempts, 1);
    assert!(claim.is_some(), "the open holds the address's lock");
    let before = store_files(&second.state);
    let again = open(&mut second).map(|(attempts, _)| attempts);
    assert_eq!(again, Err(held));
    assert_eq!(
        store_files(&second.state),
        before,
        "the shard record's bytes"
    );
    drop(claim);
}

const ANOTHER_MARK: &str = "attach: SpdkAttachError::Identity part=instance\nkestrike-soak: attach: the function at the recorded address shows another mark than the record states, or none; keep the record as it is, release nothing by address, and compare the attachment with the record by kestrike-inspect bind-record";

/// The run's claim stands ahead of its environment for every reach. The store's open takes no claim for a shared
/// reach, so the run takes it then. Another device took the recorded address: the claim refuses under the device
/// lock with the pair the host read, in the words of the run's attach, and the lock is free behind it, so the run
/// ends with no environment initialized. With the recorded pair the claim is taken and holds the device lock,
/// and a claim the store's open took is the run's as it stands.
#[test]
fn the_run_s_claim_holds_the_live_pci_pair_to_the_recorded_one_ahead_of_its_environment() {
    use super::bound::claimed;
    use super::policy::tests::mapped;
    use crate::bind::authority_tests::Setup;
    use crate::storage::IdentityPart;
    use crate::storage::device::DeviceClaim;
    let setup = Setup::new();
    let host = setup.host().clone();
    let nvme = mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
    let function = host.pci(&nvme.bdf);
    fs::create_dir_all(&function).unwrap();
    let stamp = |pair: (u16, u16)| {
        fs::write(function.join("vendor"), format!("{:#06x}\n", pair.0)).unwrap();
        fs::write(function.join("device"), format!("{:#06x}\n", pair.1)).unwrap();
    };
    let other = (0x1d0f, 0x0011);
    stamp(other);
    let pair = SpdkAttachError::Identity(IdentityPart::Pci { read: Some(other) });
    assert_eq!(
        claimed(&host, &nvme, None, None).err(),
        Some(format!("attach: {pair}"))
    );
    stamp(nvme.pci);
    let claim = claimed(&host, &nvme, None, None).unwrap_or_else(|refused| panic!("{refused}"));
    assert!(
        matches!(
            DeviceClaim::acquire(&host, &nvme),
            Err(SpdkAttachError::DeviceLock(_))
        ),
        "the run holds the device lock from its claim"
    );
    let kept = claimed(&host, &nvme, None, Some(claim));
    assert!(kept.is_ok(), "the open's claim is the run's");
    assert!(
        matches!(
            DeviceClaim::acquire(&host, &nvme),
            Err(SpdkAttachError::DeviceLock(_))
        ),
        "the same lock, still held"
    );
    drop(kept);
    assert!(
        DeviceClaim::acquire(&host, &nvme).is_ok(),
        "the lock is free behind the claim's drop"
    );
    let shows = |mark: &str| fs::write(function.join(crate::bind::INSTANCE_MARK), mark).unwrap();
    let recorded = Some(crate::bind::InstanceMark::of(41));
    for (shown, what) in [
        ("7\n", "another volume of the recorded pair"),
        ("none\n", "no mark"),
    ] {
        shows(shown);
        assert_eq!(
            claimed(&host, &nvme, recorded, None).err(),
            Some(ANOTHER_MARK.to_owned()),
            "{what}"
        );
        assert!(
            DeviceClaim::acquire(&host, &nvme).is_ok(),
            "{what}: the lock is free behind the refusal"
        );
        let unmarked = claimed(&host, &nvme, None, None);
        assert!(unmarked.is_ok(), "{what}: a record that states no mark");
    }
    shows("41\n");
    let own = claimed(&host, &nvme, recorded, None);
    assert!(own.is_ok(), "the function of the recorded mark");
}

#[test]
fn a_run_takes_the_mark_of_its_claim_from_the_record_it_read_for_a_single_and_a_shared_reach() {
    use super::bound::{claimed, receipted};
    use super::policy::tests::mapped;
    use crate::bind::InstanceMark;
    use crate::bind::authority_tests::Setup;
    use crate::failover::records::Reach;
    use crate::storage::device::DeviceClaim;
    let refusal = ANOTHER_MARK.to_owned();
    let recorded = Some(InstanceMark::of(41));
    let rows = [
        (recorded, "7\n", true, "another volume of the recorded pair"),
        (recorded, "41\n", false, "the function of the recorded mark"),
        (None, "7\n", false, "a record of format 4"),
    ];
    for (kind, device, reach) in [
        (DeviceKind::Ebs, 0x8061, Reach::Shared),
        (DeviceKind::Nvme, 0xcd01, Reach::Instance),
    ] {
        for (mark, shown, refused, what) in rows {
            let at = format!("{kind}, {what}");
            let mut setup = Setup::new();
            let host = setup.host().clone();
            let nvme = mapped(&setup, kind, (0x1d0f, device));
            let file = setup.state.join("mappings");
            let mut record = setup.lock.mappings().unwrap();
            record.marks.nvme = mark;
            record.write(&file).unwrap();
            let format = match mark {
                Some(_) => "format=5\n",
                None => "format=4\n",
            };
            assert!(
                fs::read_to_string(&file).unwrap().starts_with(format),
                "premise: {at}: the record's format"
            );
            fs::write(host.pci(&nvme.bdf).join(crate::bind::INSTANCE_MARK), shown).unwrap();
            let read = receipted(&host, &mut setup.lock, |_| Ok(()));
            if refused && reach != Reach::Shared {
                assert_eq!(store_files(&setup.state), None, "{at}: no soak store");
            }
            let ended = read.and_then(|((), run, (entry, opened, prepared, claim))| {
                assert_eq!((opened, run.mark), (reach, mark), "{at}");
                assert_eq!(claim.is_some(), reach != Reach::Shared, "{at}");
                let claim = claimed(&host, &entry, run.mark, claim);
                drop(prepared);
                claim
            });
            if refused {
                assert_eq!(ended.err(), Some(refusal.clone()), "{at}");
                assert!(
                    DeviceClaim::acquire(&host, &nvme).is_ok(),
                    "{at}: the lock is free behind the refusal"
                );
            } else {
                let claim = ended.unwrap_or_else(|refused| panic!("{at}: {refused}"));
                assert!(
                    matches!(
                        DeviceClaim::acquire(&host, &nvme),
                        Err(SpdkAttachError::DeviceLock(_))
                    ),
                    "{at}: the run holds the device lock from its claim"
                );
                drop(claim);
            }
        }
    }
}

/// `receipted` must return the `hdd` refusal before the callback can truncate an existing receipt.
fn the_direct_hdd_row_ends_by_its_reach(
    context: &str,
    prepare: impl Fn(&crate::bind::authority_tests::Setup) -> crate::bind::Host,
) {
    use super::bound::receipted;
    use super::policy::tests::{UNRULED, mapped};
    use crate::bind::authority_tests::Setup;
    let _assumed = crate::storage::device::assume_label(DeviceKind::Hdd);
    let rows = [(DeviceKind::Hdd, 0xcd02)];
    for (kind, device) in rows {
        let mut setup = Setup::new();
        mapped(&setup, kind, (0x1d0f, device));
        let host = prepare(&setup);
        let receipt = setup.state.join("receipt");
        fs::write(&receipt, EARLIER_RECEIPT).unwrap();
        let called = Cell::new(false);
        let ended = receipted(&host, &mut setup.lock, |_| {
            called.set(true);
            fs::File::create(&receipt)
                .map(drop)
                .map_err(|error| error.to_string())
        });
        let at = format!("{kind} on {device:04x}{context}");
        assert_eq!(ended.map(drop), Err(UNRULED.to_owned()), "{at}");
        assert!(!called.get(), "{at}: the callback is unreached");
        assert_eq!(
            fs::read(&receipt).unwrap(),
            EARLIER_RECEIPT,
            "{at}: the standing receipt's bytes"
        );
        assert_eq!(store_files(&setup.state), None, "{at}: no soak store");
    }
}

const EARLIER_RECEIPT: &[u8] = b"an earlier run's receipt\n";

const REMEDY: &str = "kestrike-soak: remedy: the record is of an earlier boot of this instance; make the release \
    and the bind below only where no hosted client ran on this boot of the host, as the Entry conditions of \
    RB-bind-volume ask; a release clears \
    such a record where each device it names is on its kernel driver, and restores the devices of a record of this \
    boot instead, so keep every other bind, release and client start off the directory until the \
    release has returned; where a hosted client ran on this boot, as the entry conditions of RB-bind-volume state, \
    where a bind or a release has run there since this soak run started, or where that hold cannot be kept, \
    release nothing and escalate with this output to the owner of the host's bindings; where the release prints \
    cleared the record of the earlier boot, run the bind again and then the soak, and where it prints anything \
    else, run no bind and escalate with its output; the release, to which each other owner's state directory on \
    this host is added as --other-state-dir: ";

#[track_caller]
fn plain(path: &Path) -> &str {
    let text = path.to_str().expect("premise: a scratch path of UTF-8");
    let bare = |byte: u8| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte);
    assert!(
        text.bytes().all(bare),
        "premise: the scratch path {text:?} holds letters, digits and /._- alone, so a shell takes it bare"
    );
    text
}

pub(super) fn another_boot(state: &Path) -> String {
    let state = fs::canonicalize(state).unwrap();
    format!(
        "mappings: Boot\n{REMEDY}kestrike-bind --release --state-dir {}",
        plain(&state)
    )
}

pub(super) fn another_instance(state: &Path) -> String {
    let state = fs::canonicalize(state).unwrap();
    let state = plain(&state);
    format!(
        "mappings: Instance\nkestrike-soak: cause: the record {state}/mappings holds another instance ID than \
         /sys/devices/virtual/dmi/id/board_asset_tag reads on this host, as a record written on another \
         instance does\nkestrike-soak: remedy: where the binding meant belongs to another directory, give \
         KESTRIKE_MAPPINGS the mappings path of that one; otherwise escalate with this output to the owner of \
         the host's bindings, and leave the record {state}/mappings in place"
    )
}

/// The cause and the remedy lines that a start prints behind a refusal of the host's VFIO posture, written out.
/// The cause ends on what the command carries: no `KESTRIKE_ALLOW_NO_IOMMU=1` under the policy that allows no
/// host without an IOMMU, and the word under the policy that allows one.
fn cause_and_remedy_written(allow_no_iommu: bool) -> String {
    let carried = if allow_no_iommu {
        "carries"
    } else {
        "carries no"
    };
    format!(
        "\nkestrike-soak: cause: one of these holds: the mount table cannot be read or fails its check; the \
         IOMMU class /sys/class/iommu or /sys/module/vfio/parameters/enable_unsafe_noiommu_mode could not be \
         read; the host has no guest IOMMU, and that parameter is not Y or the command gives no \
         KESTRIKE_ALLOW_NO_IOMMU=1; the host has a guest IOMMU and the parameter reads Y; the vfio-pci driver \
         is not loaded. The command {carried} KESTRIKE_ALLOW_NO_IOMMU=1\n\
         kestrike-soak: remedy: where a mount covers one of those entries or the mount table cannot be read \
         or fails its check, run kestrike-soak in the host's own mount namespace; otherwise load vfio-pci \
         where it is not loaded; a change of /sys/module/vfio/parameters/enable_unsafe_noiommu_mode waits \
         until every binding of this host is released: on a host with a guest IOMMU whose parameter reads Y, \
         set it to N; on a host without one, set it to Y and give KESTRIKE_ALLOW_NO_IOMMU=1 only where the \
         host stands on the no-IOMMU allowlist, and bind nothing on any other such host"
    )
}

#[test]
fn a_registration_refused_for_the_host_s_dma_mode_names_the_approval_and_the_acts() {
    use crate::native::{RegistrationError, RegistrationStep};
    let refused = |step, allowed| {
        let error = RegistrationError {
            step,
            code: None,
            page: None,
            retained: false,
        };
        super::bound::registration_refusal(&error, allowed)
    };
    for allowed in [false, true] {
        assert_eq!(
            refused(RegistrationStep::Mode, allowed),
            format!(
                "registration: Mode{}; where none of those causes holds, DPDK chose an address mode that the \
                 host's posture does not take: escalate with this output to the owner of the host's bindings",
                cause_and_remedy_written(allowed)
            )
        );
    }
    assert_eq!(
        refused(RegistrationStep::Address, false),
        "registration: RegistrationError { step: Address, code: None, page: None, retained: false }"
    );
}

#[test]
fn the_remedy_of_a_record_of_another_boot_names_its_directory_as_one_shell_word_or_in_words() {
    use crate::bind::authority_tests::Setup;
    use std::os::unix::fs::DirBuilderExt;
    let setup = Setup::new();
    let mut record = setup.lock.mappings().unwrap();
    record.boot = "6f2a9a1c-0000-4000-8000-00000000000f".to_owned();
    let state = fs::canonicalize(&setup.state).unwrap();
    let refused = |name: &str| {
        let dir = state.join(name);
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        record.write(&dir.join("mappings")).unwrap();
        let lock = OwnerLock::acquire(&dir).unwrap();
        let refused = super::bound::recorded(setup.host(), &lock).map(drop);
        drop(lock);
        fs::remove_dir_all(&dir).unwrap();
        refused.unwrap_err()
    };
    let above = plain(&state);
    let command = "kestrike-bind --release --state-dir";
    assert_eq!(
        refused("plain"),
        format!("mappings: Boot\n{REMEDY}{command} {above}/plain"),
        "a name of letters stands as it is, and the line ends behind it"
    );
    let rows = [
        ("a$b", format!("'{above}/a$b'")),
        ("a`b", format!("'{above}/a`b'")),
        ("a,", format!("{above}/a,")),
        (
            "a $HOME `b` it's",
            format!("'{above}/a $HOME `b` it'\\''s'"),
        ),
    ];
    for (name, word) in rows {
        assert_eq!(
            refused(name),
            format!("mappings: Boot\n{REMEDY}{command} {word}"),
            "{name:?} prints as one shell word, and the line ends behind the word"
        );
    }
    let worded = refused("a\nkestrike-soak: remedy: forged");
    assert_eq!(
        worded,
        format!(
            "mappings: Boot\n{REMEDY}kestrike-bind --release with --state-dir naming the directory of \
             KESTRIKE_MAPPINGS"
        ),
        "a name with a control character prints in no line"
    );
}

#[test]
fn a_direct_hdd_mapping_ends_by_its_reach_ahead_of_the_receipt_s_callback() {
    the_direct_hdd_row_ends_by_its_reach("", |setup| setup.host().clone());
}

#[test]
fn a_direct_hdd_mapping_of_another_boot_or_instance_ends_by_its_reach_with_no_receipt() {
    use super::bound::receipted;
    use super::policy::tests::mapped;
    use crate::bind::authority_tests::Setup;
    let moved = |setup: &Setup, boot: bool| {
        let mut mappings = setup.lock.mappings().unwrap();
        match boot {
            true => mappings.boot = "an-earlier-boot".to_owned(),
            false => mappings.instance = "i-0000000000000another".to_owned(),
        }
        mappings.write(&setup.state.join("mappings")).unwrap();
    };
    for boot in [true, false] {
        the_direct_hdd_row_ends_by_its_reach(&format!(", boot={boot}"), |setup| {
            moved(setup, boot);
            setup.host().clone()
        });
        let mut setup = Setup::new();
        let host = setup.host().clone();
        mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
        moved(&setup, boot);
        let called = Cell::new(false);
        let ended = receipted(&host, &mut setup.lock, |_| {
            called.set(true);
            Ok(())
        });
        let refusal = match boot {
            true => another_boot(&setup.state),
            false => another_instance(&setup.state),
        };
        assert_eq!(ended.map(drop), Err(refusal));
        assert!(
            called.get(),
            "control: an ebs mapping reaches the receipt first"
        );
        assert_eq!(store_files(&setup.state), None, "control: no soak store");
    }
}

#[test]
fn a_direct_hdd_mapping_on_a_host_with_neither_identifier_ends_by_its_reach_with_no_receipt() {
    use super::bound::receipted;
    use super::policy::tests::mapped;
    use crate::bind::authority_tests::Setup;
    let unidentified = |setup: &Setup| {
        let host = setup.host().clone();
        fs::remove_file(host.sys.join("devices/virtual/dmi/id/board_asset_tag")).unwrap();
        fs::remove_file(host.proc.join("sys/kernel/random/boot_id")).unwrap();
        assert_eq!(
            host.instance_and_boot(),
            None,
            "premise: neither identifier"
        );
        host
    };
    the_direct_hdd_row_ends_by_its_reach("", unidentified);
    let mut setup = Setup::new();
    mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
    let host = unidentified(&setup);
    let receipt = setup.state.join("receipt");
    fs::write(&receipt, EARLIER_RECEIPT).unwrap();
    let ended = receipted(&host, &mut setup.lock, |_| {
        fs::File::create(&receipt)
            .map(drop)
            .map_err(|error| error.to_string())
    });
    let absent = std::io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(ended.map(drop), no_id(&host.sys.join(TAG), absent));
    assert_eq!(
        fs::read(&receipt).unwrap(),
        b"",
        "control: an ebs mapping reaches the receipt first"
    );
    assert_eq!(store_files(&setup.state), None, "control: no soak store");
}

const TAG: &str = "devices/virtual/dmi/id/board_asset_tag";
const BOOT: &str = "sys/kernel/random/boot_id";
const COVERED: &str = "a mount covers the entry";

fn no_id(file: &Path, error: impl std::fmt::Display) -> Result<(), String> {
    Err(format!("instance and boot: {}: {error}", file.display()))
}

fn no_mount_table(host: &crate::bind::Host) -> String {
    let table = host.proc.join("thread-self/mountinfo");
    let absent = std::io::Error::from_raw_os_error(libc::ENOENT);
    format!(
        "the mount table is unreadable: {}: {absent}",
        table.display()
    )
}

/// A mount over the board asset tag's file or the boot ID's refuses the bound read with `instance and boot`, though
/// the covered file reads the value the mappings file records: the soak takes no mappings file as current on a host
/// it cannot hold the file to.
#[test]
fn the_bound_read_refuses_instance_and_boot_where_a_mount_covers_the_host_s_instance_or_boot() {
    use crate::bind::authority_tests::{Setup, covering_tables};
    let files = |host: &crate::bind::Host| [host.sys.join(TAG), host.proc.join(BOOT)];
    let read = covering_tables().map(|table| {
        let setup = Setup::new();
        setup.cover(&table);
        let read = super::bound::recorded(setup.host(), &setup.lock).map(drop);
        (read, files(setup.host()))
    });
    let [(tag, [at_tag, _]), (boot, [_, at_boot])] = read;
    assert_eq!(
        [tag, boot],
        [no_id(&at_tag, COVERED), no_id(&at_boot, COVERED)],
        "under the board asset tag's cover, then under the boot ID's"
    );
}

/// On a host whose mount table cannot be read the bound read refuses with `instance and boot`, though both
/// identifier files read the values the mappings file records.
#[test]
fn the_bound_read_refuses_instance_and_boot_where_the_host_s_mount_table_cannot_be_read() {
    use crate::bind::authority_tests::{Setup, remove_mount_table};
    let setup = Setup::new();
    remove_mount_table(&setup);
    let read = super::bound::recorded(setup.host(), &setup.lock).map(drop);
    let host = setup.host();
    assert_eq!(
        read,
        no_id(&host.sys.join(TAG), no_mount_table(host)),
        "the line names the ID's file, the mount table's file and the read's error"
    );
}

/// On a host whose mount table the binder reads and rejects the bound read refuses with `instance and boot`,
/// though both identifier files read the values the mappings file records.
#[test]
fn the_bound_read_refuses_instance_and_boot_where_the_binder_rejects_the_host_s_mount_table() {
    use crate::bind::authority_tests::{Setup, reject_mount_table};
    let setup = Setup::new();
    reject_mount_table(&setup);
    let read = super::bound::recorded(setup.host(), &setup.lock).map(drop);
    assert_eq!(
        read,
        no_id(&setup.host().sys.join(TAG), "the mount table is malformed"),
        "the line names the ID's file and the table's fault"
    );
}

/// A change of a bound run's setup: of the setup, ahead of the run, and of its host, inside the receipt's
/// callback.
type World<'a> = (
    &'a dyn Fn(&crate::bind::authority_tests::Setup),
    &'a dyn Fn(&crate::bind::Host),
);

/// In each of `worlds`, named for its row, the bound run's read of the setup's shared mapping refuses with
/// `instance and boot` behind its receipt and makes no soak store: the refusal stands ahead of the store's open.
/// The control runs the same read on a host left as it stands, where it opens the store.
fn the_bound_run_refuses_ahead_of_its_soak_store(worlds: &[(&str, World<'_>)]) {
    use super::bound::receipted;
    use crate::bind::authority_tests::Setup;
    /// The read's result, whether it reached the receipt and whether a soak store stands behind it.
    type Row = (Result<(), String>, bool, bool);
    let run = |(ahead, inside): World<'_>| -> Row {
        let refusal = |line: String| line.split(": ").next().unwrap_or_default().to_owned();
        let mut setup = Setup::new();
        ahead(&setup);
        let host = setup.host().clone();
        let called = Cell::new(false);
        let ended = receipted(&host, &mut setup.lock, |_| {
            called.set(true);
            inside(&host);
            Ok(())
        });
        let stored = store_files(&setup.state).is_some();
        (ended.map(drop).map_err(refusal), called.get(), stored)
    };
    for &(row, world) in worlds {
        let refused: Row = (Err("instance and boot".to_owned()), true, false);
        assert_eq!(run(world), refused, "{row}");
    }
    assert_eq!(
        run((&|_| {}, &|_| {})),
        (Ok(()), true, true),
        "control: on a host left as it stands the read opens the soak store"
    );
}

/// Under each cover the bound run refuses ahead of its soak store.
#[test]
fn the_bound_run_refuses_instance_and_boot_ahead_of_its_soak_store_where_a_mount_covers_the_host_s_instance_or_boot()
 {
    use crate::bind::authority_tests::covering_tables;
    let [tag, boot] = covering_tables();
    the_bound_run_refuses_ahead_of_its_soak_store(&[
        (
            "under the board asset tag's cover",
            (&|setup| setup.cover(&tag), &|_| {}),
        ),
        (
            "under the boot ID's cover",
            (&|setup| setup.cover(&boot), &|_| {}),
        ),
    ]);
}

/// On a host whose mount table cannot be read the bound run refuses ahead of its soak store. The second row
/// starts on a host that shows its pair and takes the table away inside the receipt's callback: the run reads
/// the host behind its receipt, so it refuses a host that changed there.
#[test]
fn the_bound_run_refuses_instance_and_boot_ahead_of_its_soak_store_where_the_host_s_mount_table_cannot_be_read()
 {
    use crate::bind::authority_tests::{remove_mount_table, take_mount_table};
    the_bound_run_refuses_ahead_of_its_soak_store(&[
        ("with no mount table", (&remove_mount_table, &|_| {})),
        (
            "with the mount table taken inside the receipt's callback",
            (&|_| {}, &|host| {
                let shown = host.shown_instance_and_boot();
                assert!(
                    shown.is_some(),
                    "premise: the host shows its pair at the receipt"
                );
                take_mount_table(host);
                let shown = host.shown_instance_and_boot();
                assert_eq!(shown, None, "premise: no pair without the table");
            }),
        ),
    ]);
}

/// On a host whose mount table the binder reads and rejects the bound run refuses ahead of its soak store.
#[test]
fn the_bound_run_refuses_instance_and_boot_ahead_of_its_soak_store_where_the_binder_rejects_the_host_s_mount_table()
 {
    use crate::bind::authority_tests::reject_mount_table;
    the_bound_run_refuses_ahead_of_its_soak_store(&[(
        "under a mount table the binder rejects",
        (&reject_mount_table, &|_| {}),
    )]);
}

#[test]
fn a_mappings_file_changed_inside_the_receipt_s_callback_leaves_the_store_on_the_entry_read_ahead_and_the_attach_refuses()
 {
    use super::bound::{SPDK, receipted};
    use super::policy::tests::mapped;
    use crate::bind::authority_tests::{Placement, Setup};
    use crate::failover::admission::AdmissionError;
    use crate::failover::records::VolumeId;
    use crate::storage::device::{Scripted, calls};
    let rows = [
        ("another volume", AdmissionError::Volume),
        ("another capacity", AdmissionError::Binding),
    ];
    for (name, admission) in rows {
        let mut setup = Setup::new();
        let host = setup.host().clone();
        let bdf = "0000:af:1e.1";
        let mut mappings = setup.lock.mappings().unwrap();
        mappings.nvme.as_mut().unwrap().bdf = bdf.into();
        mappings.write(&setup.state.join("mappings")).unwrap();
        crate::storage::device::bind_driver(&host, bdf, "nvme");
        let ahead = mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
        let changed = match name {
            "another volume" => NvmeBinding {
                volume: "vol-0fedcba9876543210".into(),
                ..ahead.clone()
            },
            _ => NvmeBinding {
                capacity: ahead.capacity * 2,
                ..ahead.clone()
            },
        };
        let file = setup.state.join("mappings");
        let ((), _, (nvme, _, opened, _)) = receipted(&host, &mut setup.lock, |_| {
            let mut mappings = crate::bind::Mappings::read_regular(&file).unwrap();
            mappings.nvme = Some(changed.clone());
            mappings.write(&file).unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(setup.lock.mappings().unwrap().nvme, Some(changed.clone()));
        assert_eq!(nvme, ahead, "{name}: the entry read ahead of the receipt");
        let record = super::store::tests::shard_record(&setup.state);
        assert_eq!(
            (record.active, record.attempts),
            (VolumeId::new(&ahead.volume).unwrap(), 0),
            "{name}: the store's record names the volume read ahead of the receipt, with no attempt spent"
        );
        drop(opened);
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let limits = ReservationLimits::new(2, 2, 10, 10).unwrap();
        let mut attach = |mapped: &NvmeBinding| {
            let refused = SpdkDisk::<Scripted>::attach_mapped(
                &host,
                &setup.lock,
                &Placement,
                &mut registration,
                SPDK,
                (Some(limits), mapped, None),
            );
            (refused.err(), calls())
        };
        assert_eq!(
            attach(&nvme),
            (Some(SpdkAttachError::Authority(admission)), vec![]),
            "{name}: the attach reads the mappings again and refuses the changed entry"
        );
        if name == "another capacity" {
            let (control, native) = attach(&changed);
            assert_ne!(
                control,
                Some(SpdkAttachError::Authority(AdmissionError::Binding)),
                "control: the file's own entry passes the comparison"
            );
            assert!(control.is_some() && native.is_empty(), "{control:?}");
        }
    }
}

#[test]
fn an_admitted_mapping_reaches_the_receipt_s_callback_ahead_of_its_store_and_of_a_mappings_error() {
    use super::bound::receipted;
    use super::policy::tests::mapped;
    use crate::bind::authority_tests::Setup;
    use crate::failover::records::Reach;
    let rows = [
        (DeviceKind::Ebs, 0x8061, Reach::Shared),
        (DeviceKind::Nvme, 0xcd01, Reach::Instance),
        (DeviceKind::Hdd, 0x8061, Reach::Attached),
    ];
    for (kind, device, expected) in rows {
        let mut setup = Setup::new();
        let host = setup.host().clone();
        mapped(&setup, kind, (0x1d0f, device));
        let state = setup.state.clone();
        let (stored, _, (_, reach, ..)) = receipted(&host, &mut setup.lock, |locked| {
            assert_eq!(locked.state_dir(), state);
            Ok(store_files(&state))
        })
        .unwrap();
        assert_eq!(
            stored, None,
            "{kind}: the callback runs ahead of the store's open"
        );
        assert_eq!(reach, expected, "{kind}");
        assert!(
            store_files(&setup.state).is_some(),
            "{kind}: the run opened its store"
        );

        let before = store_files(&setup.state);
        fs::remove_file(setup.state.join("mappings")).unwrap();
        let mut refused = |receipt: Result<(), String>| {
            let called = Cell::new(false);
            let ended = receipted(&host, &mut setup.lock, |_| {
                called.set(true);
                receipt
            });
            (ended.map(drop), called.get())
        };
        let (ended, called) = refused(Err("the receipt".to_owned()));
        assert_eq!((ended, called), (Err("the receipt".to_owned()), true));
        let (ended, called) = refused(Ok(()));
        assert!(
            called,
            "{kind}: a mappings error follows the receipt's callback"
        );
        assert!(ended.unwrap_err().starts_with("mappings: "));
        assert_eq!(store_files(&setup.state), before, "{kind}");
    }
}

#[test]
fn a_run_refused_behind_its_receipt_s_open_keeps_the_bytes_of_an_earlier_run_s_receipt() {
    crate::exact_child::run(
        "soak::bound_tests::a_run_refused_behind_its_receipt_s_open_keeps_the_bytes_of_an_earlier_run_s_receipt",
        Duration::from_secs(120),
        refused_runs_behind_a_receipt,
    );
}

#[derive(Clone, Copy, PartialEq)]
enum Beside {
    Nothing,
    /// A separate `DeviceClaim` holds the volume's device lock during the refused run.
    Run,
    /// Another process appends [`LATER_LINE`] after the run calls `open_receipt` and before the callback returns.
    Appender,
}

const LATER_LINE: &str = "a line another process appends\n";

fn no_inputs() -> crate::soak::InForce {
    crate::soak::InForce::acceptance(crate::soak::Given {
        value: false,
        given: false,
    })
}

/// Each row follows `soak_bound`'s call order: it calls `claimed` only if `receipted` succeeds. The rows run in a child
/// process because one row spawns `/bin/sh` while its fixture is live.
fn refused_runs_behind_a_receipt() {
    use super::bound::{claimed, receipted};
    use super::policy::tests::mapped;
    use crate::bind::authority_tests::{Setup, reject_mount_table, remove_mount_table};
    use crate::storage::device::DeviceClaim;
    use std::os::unix::fs::PermissionsExt as _;
    type Change = fn(&Setup, &Path);
    crate::exact_child::child_only();
    let record = |setup: &Setup| setup.state.join(STORE_DIR).join("shard-1");
    let rows: [(&str, Change, &str, Beside); 13] = [
        (
            "no mappings file",
            |setup, _| fs::remove_file(setup.state.join("mappings")).unwrap(),
            "mappings: ",
            Beside::Nothing,
        ),
        (
            "a mappings file that holds no mappings",
            |setup, _| fs::write(setup.state.join("mappings"), b"not a mappings record").unwrap(),
            "mappings: ",
            Beside::Nothing,
        ),
        (
            "the mappings of an earlier boot, as behind a reboot",
            |setup, _| {
                let mut mappings = setup.lock.mappings().unwrap();
                mappings.boot = "an-earlier-boot".to_owned();
                mappings.write(&setup.state.join("mappings")).unwrap();
            },
            "mappings: Boot",
            Beside::Nothing,
        ),
        (
            "the mappings of another instance",
            |setup, _| {
                let mut mappings = setup.lock.mappings().unwrap();
                mappings.instance = "i-0000000000000another".to_owned();
                mappings.write(&setup.state.join("mappings")).unwrap();
            },
            "mappings: Instance",
            Beside::Nothing,
        ),
        (
            "mappings that record no volume",
            |setup, _| {
                let mut mappings = setup.lock.mappings().unwrap();
                mappings.nvme = None;
                mappings.eni = Some(crate::bind::mappings_tests::eni(1));
                mappings.write(&setup.state.join("mappings")).unwrap();
            },
            "the mappings record no volume",
            Beside::Nothing,
        ),
        (
            "a host that shows no boot ID",
            |setup, _| {
                fs::remove_file(setup.host().proc.join("sys/kernel/random/boot_id")).unwrap();
            },
            "instance and boot",
            Beside::Nothing,
        ),
        (
            "a host whose mount table cannot be read",
            |setup, _| remove_mount_table(setup),
            "instance and boot",
            Beside::Nothing,
        ),
        (
            "a host whose mount table the binder rejects",
            |setup, _| reject_mount_table(setup),
            "instance and boot",
            Beside::Nothing,
        ),
        (
            "a store directory open to its group",
            |setup, _| {
                let store = setup.state.join(STORE_DIR);
                fs::set_permissions(store, fs::Permissions::from_mode(0o750)).unwrap();
            },
            "soak store: ",
            Beside::Nothing,
        ),
        (
            "a shard record that holds no item",
            |setup, _| {
                fs::write(setup.state.join(STORE_DIR).join("shard-1"), b"").unwrap();
            },
            "soak store: ",
            Beside::Nothing,
        ),
        (
            "a shard record with a second name",
            |setup, outside| {
                let record = setup.state.join(STORE_DIR).join("shard-1");
                fs::hard_link(record, outside.join("second-name")).unwrap();
            },
            "soak store: ",
            Beside::Nothing,
        ),
        (
            "a second soak of the volume, whose device lock another run holds",
            |_, _| (),
            "attach: SpdkAttachError::DeviceLock error=WouldBlock",
            Beside::Run,
        ),
        (
            "no mappings file, and a receipt that another process appends to",
            |setup, _| fs::remove_file(setup.state.join("mappings")).unwrap(),
            "mappings: ",
            Beside::Appender,
        ),
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (row, change, refusal, beside) in rows {
        let mut setup = Setup::new();
        let host = setup.host().clone();
        let nvme = mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
        let outside = setup.state.with_extension("receipts");
        fs::create_dir(&outside).unwrap();
        let receipt = outside.join("receipt");
        let passed = receipted(&host, &mut setup.lock, |locked| {
            locked.open_receipt(&receipt, &no_inputs()).map(drop)
        })
        .map(drop);
        fs::write(&receipt, EARLIER_RECEIPT).unwrap();
        let stored = record(&setup).exists();
        change(&setup, &outside);
        let other = (beside == Beside::Run).then(|| DeviceClaim::acquire(&host, &nvme).unwrap());
        let opened = Cell::new(false);
        let refused = receipted(&host, &mut setup.lock, |locked| {
            let open = locked.open_receipt(&receipt, &no_inputs());
            opened.set(open.is_ok());
            if beside == Beside::Appender {
                let appended = std::process::Command::new("/bin/sh")
                    .args(["-c", r#"printf '%s' "$1" >> "$2""#, "sh", LATER_LINE])
                    .arg(&receipt)
                    .status()
                    .unwrap();
                assert!(appended.success(), "{row}: the other process: {appended}");
            }
            open
        })
        .and_then(|(open, _, (nvme, _, _, claim))| {
            let claim = claimed(&host, &nvme, None, claim);
            drop(open);
            claim
        })
        .map(drop);
        drop(other);
        let kept = fs::read(&receipt).unwrap();
        fs::remove_dir_all(&outside).unwrap();
        let named = refused
            .as_ref()
            .is_err_and(|text| text.starts_with(refusal));
        let mut left = EARLIER_RECEIPT.to_vec();
        if beside == Beside::Appender {
            left.extend_from_slice(LATER_LINE.as_bytes());
        }
        seen.push((row, passed, stored, opened.get(), named, kept));
        expected.push((row, Ok(()), true, true, true, left));
        assert!(named, "{row}: {refused:?} starts with {refusal:?}");
    }
    assert_eq!(
        seen, expected,
        "(what changed behind a passed run; premise: the earlier run passed; premise: it left its shard record; \
         premise: the refused run opened the receipt; the refusal names the row's cause; the earlier receipt's \
         bytes behind the refused run, with the line another process appended behind its open)"
    );
}

/// The receipt's callback runs behind the run's first open of the store directory. A directory that takes the
/// store's name during the callback receives no record, and the run bumps the record of the store it opened.
#[test]
fn a_stand_in_that_takes_the_store_s_name_during_the_receipt_s_callback_receives_no_record() {
    use super::bound::receipted;
    use super::policy::tests::mapped;
    use crate::bind::authority_tests::Setup;
    use std::os::unix::fs::DirBuilderExt as _;
    let mut setup = Setup::new();
    let host = setup.host().clone();
    mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
    let state = setup.state.clone();
    receipted(&host, &mut setup.lock, |_| Ok(())).unwrap();
    let first = store_files(&state);
    let store = state.join(STORE_DIR);
    let aside = state.join("store-aside");
    let swapped = receipted(&host, &mut setup.lock, |_| {
        fs::rename(&store, &aside).unwrap();
        fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
        Ok(())
    })
    .and_then(|((), _, (_, _, prepared, _))| prepared.activate().map(drop));
    let stand_in = store_files(&state);
    fs::remove_dir_all(&store).unwrap();
    fs::rename(&aside, &store).unwrap();
    let second = store_files(&state);
    assert_eq!(swapped, Ok(()), "the run opens the store it held");
    assert_eq!(
        stand_in,
        Some(Vec::new()),
        "the stand-in receives no record"
    );
    assert!(
        first.is_some() && second != first,
        "the run bumped the record of the store it held"
    );
}

#[test]
fn a_receipt_opened_through_the_callback_s_lock_is_compared_with_the_store_held_ahead_of_the_callback()
 {
    use super::bound::receipted;
    use super::policy::tests::mapped;
    use crate::bind::authority_tests::Setup;
    use std::os::unix::fs::DirBuilderExt as _;
    let mut setup = Setup::new();
    let host = setup.host().clone();
    mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
    let state = setup.state.clone();
    receipted(&host, &mut setup.lock, |_| Ok(())).unwrap();
    let before = store_files(&state);
    let store = state.join(STORE_DIR);
    let aside = state.join("store-aside");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let receipt = outside.join("receipt");
    fs::hard_link(store.join("shard-1"), &receipt).unwrap();
    let refused = receipted(&host, &mut setup.lock, |locked| {
        fs::rename(&store, &aside).unwrap();
        fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
        locked.open_receipt(&receipt, &no_inputs())
    })
    .map(drop);
    let stand_in = store_files(&state);
    fs::remove_dir_all(&store).unwrap();
    fs::rename(&aside, &store).unwrap();
    fs::remove_dir_all(&outside).unwrap();
    let after = store_files(&state);
    assert_eq!(
        refused,
        Err(format!(
            "receipt: the {STORE_DIR} name resolves otherwise at the alias scan than at this run's first open of it"
        )),
        "the receipt's open reads the store held ahead of the callback"
    );
    assert_eq!(
        stand_in,
        Some(Vec::new()),
        "the stand-in receives no record"
    );
    assert!(
        before.is_some() && after == before,
        "the held store's records keep their bytes"
    );
}

#[test]
fn a_run_s_outcome_maps_to_its_exit_status_and_a_failure_prints_its_cause_and_its_act_behind_it() {
    use super::bound::soak_status;
    use crate::failover::records::Reach;
    use crate::storage::MetadataOutcome;
    let receipt = Path::new("receipts/soak");
    assert_eq!(soak_status(Ok(None), receipt), (0, None));
    assert_eq!(
        soak_status(
            Ok(Some((SoakFailure::Inconclusive, Reach::Shared))),
            receipt
        ),
        (
            1,
            Some(
                "kestrike-soak: Inconclusive\n\
                 kestrike-soak: cause: the soak could not go on: its ledger was full at its next operation, or its close found no way to read a published key back within its patience\n\
                 kestrike-soak: remedy: this run proves nothing about the volume past the step at which it stopped: run the soak again once this process has exited, and with a receipt path of its own, since a run that concludes at the same receipt path replaces the receipt"
                    .to_owned()
            )
        )
    );
    let full = std::io::Error::from_raw_os_error(libc::ENOSPC);
    let unwritten = SoakFailure::Receipt {
        error: super::ReceiptError::of(&full),
        withdrawn: None,
    };
    assert_eq!(
        soak_status(Ok(Some((unwritten, Reach::Shared))), receipt),
        (
            1,
            Some(
                "kestrike-soak: Receipt { error: No space left on device (os error 28), withdrawn: None }\n\
                 kestrike-soak: cause: a line of the receipt did not reach its file: No space left on device (os error 28)\n\
                 kestrike-soak: remedy: this run is no verdict on the volume: a line of its receipt did not reach the file, and the run ended at that line. Clear the cause the line above names: give the receipt's file system room, make the receipt writable, or give its pipe a reader that stays. Then run again once this process has exited. Where the receipt is a file, give that run a receipt path of its own: a run at this path replaces what this run wrote, and it is refused while the file of this receipt's name with .partial behind it stands\n\
                 kestrike-soak: the receipt receipts/soak is not confirmed as this run's whole receipt. The lines this run wrote stand in the file of its name with .partial behind it where that file stands. A receipt that took its lines in place, or whose rename had begun, holds them itself"
                    .to_owned()
            )
        )
    );
    let taken = SoakFailure::Receipt {
        error: super::ReceiptError::of(&std::io::Error::from_raw_os_error(libc::EEXIST)),
        withdrawn: None,
    };
    let (status, diagnostic) = soak_status(Ok(Some((taken, Reach::Shared))), receipt);
    assert_eq!(
        (
            status,
            diagnostic.as_deref().and_then(|lines| lines.lines().nth(3))
        ),
        (
            1,
            Some(
                "kestrike-soak: the receipt receipts/soak holds no line of this run, and neither does the file of its name with .partial behind it: that entry appeared behind this run's open, is another writer's and keeps what it holds"
            )
        ),
        "a first line that found an entry at the partial receipt's name"
    );
    let stale = SoakFailure::Metadata {
        outcome: MetadataOutcome::StaleSession,
    };
    let (status, diagnostic) = soak_status(Ok(Some((stale, Reach::Shared))), receipt);
    let diagnostic = diagnostic.unwrap();
    let lines: Vec<&str> = diagnostic.lines().collect();
    assert_eq!(status, 1);
    assert_eq!(lines.len(), 3, "{diagnostic}");
    assert_eq!(
        lines[0],
        "kestrike-soak: Metadata { outcome: StaleSession }"
    );
    assert_eq!(
        lines[1],
        "kestrike-soak: cause: the volume's metadata ended StaleSession: a valid root slot holds a session at or above the one this run took from its soak store"
    );
    assert!(
        lines[2].starts_with(
            "kestrike-soak: remedy: a valid root slot of the volume holds a session at or above"
        ),
        "{diagnostic}"
    );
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
            "premise: {outcome:?} has one act on single reach and another on shared reach"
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
            assert_eq!(
                (status, remedy),
                (1, Some(act)),
                "{outcome:?} on {reach:?} reach prints the act of the run's own reach"
            );
        }
    }
    assert_eq!(
        soak_status(Err("arena: refused".to_owned()), receipt),
        (2, Some("kestrike-soak: arena: refused".to_owned()))
    );
}

#[test]
fn the_run_line_names_the_host_of_the_checked_record_its_entry_and_the_store_s_session() {
    use super::bound::receipted;
    use super::policy::tests::mapped;
    use super::run_lines::run_line;
    use crate::bind::authority_tests::Setup;
    let mut setup = Setup::new();
    let host = setup.host().clone();
    let written = mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
    let (instance, boot) = host.instance_and_boot().unwrap();
    let (receipt, recorded, (nvme, reach, opened, _)) =
        receipted(&host, &mut setup.lock, |_| Ok(Vec::<u8>::new())).unwrap();
    assert_eq!(
        (recorded.instance.as_str(), recorded.boot.as_str()),
        (instance.as_str(), boot.as_str()),
        "the instance and the boot the check compared"
    );
    assert_eq!(nvme, written);
    assert!(receipt.is_empty(), "the open and the store wrote no line");
    let session = opened.activate().unwrap().session.get();
    let line = run_line(
        &SMOKE,
        &BoundConfig {
            run: Duration::from_secs(60),
            ..SMOKE_BOUND
        },
        (&recorded, None),
        &nvme,
        reach,
        session,
        &AttachShape::EBS,
    );
    for member in [
        "\"seed\": 1, \"seconds\": 60,".to_owned(),
        format!("\"volume\": \"{}\"", written.volume),
        format!("\"serial\": \"{}\"", written.serial),
        format!("\"pci_address\": \"{}\"", written.bdf),
        "\"reach\": \"Shared\"".to_owned(),
        format!("\"instance\": \"{instance}\""),
        format!("\"boot\": \"{boot}\""),
        format!("\"tenure_session\": {session}, \"attach\": "),
    ] {
        assert!(line.contains(&member), "{member}: {line}");
    }
}

#[test]
fn a_record_of_another_boot_or_instance_leaves_an_earlier_receipt_whole() {
    use super::bound::receipted;
    use super::policy::tests::mapped;
    use crate::bind::authority_tests::Setup;
    for boot in [true, false] {
        let mut setup = Setup::new();
        let host = setup.host().clone();
        mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
        let mut mappings = setup.lock.mappings().unwrap();
        match boot {
            true => mappings.boot = "an-earlier-boot".to_owned(),
            false => mappings.instance = "i-0000000000000another".to_owned(),
        }
        mappings.write(&setup.state.join("mappings")).unwrap();
        let receipt = setup.state.join("receipt");
        fs::write(&receipt, EARLIER_RECEIPT).unwrap();
        let opened = Cell::new(false);
        let ended = receipted(&host, &mut setup.lock, |locked| {
            let inputs = crate::soak::inputs::InForce::acceptance(crate::soak::Given {
                value: false,
                given: false,
            });
            let writer = locked.open_receipt(&receipt, &inputs)?;
            opened.set(true);
            Ok(writer)
        });
        let refusal = if boot { "Boot" } else { "Instance" };
        let first = |refused: String| refused.lines().next().map(str::to_owned);
        assert_eq!(
            ended.map(drop).map_err(first),
            Err(Some(format!("mappings: {refusal}"))),
            "the refusal's first line"
        );
        assert!(opened.get(), "premise: the run opened its receipt");
        assert_eq!(
            fs::read(&receipt).unwrap(),
            EARLIER_RECEIPT,
            "boot={boot}: the refused run wrote nothing to the receipt it opened"
        );
        assert_eq!(
            store_files(&setup.state),
            None,
            "boot={boot}: no soak store"
        );
    }
}

struct Refusing {
    writes: usize,
}

impl std::io::Write for Refusing {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        self.writes += 1;
        Err(std::io::Error::from_raw_os_error(libc::ENOSPC))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl super::bound::Concluding for Refusing {
    fn conclude(&mut self, line: &str, patience: Duration) -> std::io::Result<()> {
        written(self, line, patience)
    }
}

fn no_space() -> SoakFailure {
    let error = std::io::Error::from_raw_os_error(libc::ENOSPC);
    SoakFailure::Receipt {
        error: super::ReceiptError::of(&error),
        withdrawn: None,
    }
}

const SOAK_HEAD: &str = "{\"envelope\": {\"version\": 1, \"section\": \"soak\"}, \"soak\": {";

#[test]
fn the_concluded_line_states_the_outcome_of_a_run_that_wrote_to_its_receipt_and_of_no_other() {
    use super::bound::{Begun, concluded};
    let failed = Some(SoakFailure::Interrupted);
    let error = "finalize: Blocked".to_owned();
    let rows = [
        (Ok(None), "\"concluded\": \"passed\"}}\n"),
        (
            Ok(failed),
            "\"concluded\": \"failed\", \"failure\": \"Interrupted\"}}\n",
        ),
        (
            Err(error),
            "\"concluded\": \"error\", \"error\": \"finalize: Blocked\"}}\n",
        ),
    ];
    for (outcome, tail) in rows {
        let mut written = b"the lifecycle line\n".to_vec();
        let receipt = Begun {
            receipt: &mut written,
            begun: true,
        };
        assert_eq!(
            concluded(receipt, outcome.clone(), PATIENT.patience),
            outcome
        );
        let text = String::from_utf8(written).unwrap();
        assert_eq!(
            text,
            format!("the lifecycle line\n{SOAK_HEAD}{tail}"),
            "{outcome:?}"
        );
        let mut untouched = Vec::new();
        let receipt = Begun {
            receipt: &mut untouched,
            begun: false,
        };
        assert_eq!(
            concluded(receipt, outcome.clone(), PATIENT.patience),
            outcome
        );
        assert!(
            untouched.is_empty(),
            "{outcome:?}: a run that wrote no line gets no last line"
        );
    }
}

#[test]
fn a_receipt_that_refuses_its_last_line_fails_a_run_that_recorded_no_failure_at_exit_1() {
    use super::bound::{Begun, COMPLAINED, concluded, soak_status};
    use crate::failover::records::Reach;
    let refused = |outcome| {
        let receipt = Begun {
            receipt: Refusing { writes: 0 },
            begun: true,
        };
        concluded(receipt, outcome, PATIENT.patience)
    };
    COMPLAINED.set(Some(Vec::new()));
    let ended = refused(Ok(None));
    assert_eq!(ended, Ok(Some(no_space())));
    assert_eq!(
        COMPLAINED.take().unwrap_or_default(),
        [
            "kestrike-soak: the receipt's last line failed behind a run that recorded no failure: a run on a shared reach had removed its registration by then"
        ]
    );
    let (status, lines) = soak_status(
        ended.map(|failure| failure.map(|at| (at, Reach::Shared))),
        Path::new("receipts/soak"),
    );
    assert_eq!(status, 1, "a pass whose last line was refused: {lines:?}");
    let failed = Some(SoakFailure::Interrupted);
    let error = "finalize: Blocked".to_owned();
    for outcome in [Ok(failed), Err(error)] {
        assert_eq!(refused(outcome.clone()), outcome);
    }
}

/// The first flush returns `WouldBlock` if `raise(SIGTERM)` succeeds or the OS error if it fails. Later flushes
/// return `Ok(())`.
struct Signalled<'a> {
    held: &'a mut Vec<u8>,
    raised: &'a Cell<bool>,
}

impl std::io::Write for Signalled<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.held.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.raised.replace(true) {
            return Ok(());
        }
        // SAFETY: SIGTERM is a valid signal number, and `raise` sends it to the calling thread.
        if unsafe { libc::raise(libc::SIGTERM) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Err(std::io::ErrorKind::WouldBlock.into())
    }
}

impl super::bound::Concluding for Signalled<'_> {
    fn conclude(&mut self, line: &str, patience: Duration) -> std::io::Result<()> {
        written(self, line, patience)
    }
}

/// Returns the process's action for `signal` and whether the calling thread blocks `signal`.
fn signal_state(signal: libc::c_int) -> (libc::sighandler_t, bool) {
    // SAFETY: all-zero bytes are a valid `sigaction` and a valid `sigset_t`; with a null new action `sigaction`
    // writes the signal's action to `action`, with a null new mask `pthread_sigmask` writes the calling thread's
    // mask to `held`, and `sigismember` reads that initialized set.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        assert_eq!(libc::sigaction(signal, std::ptr::null(), &mut action), 0);
        let mut held: libc::sigset_t = std::mem::zeroed();
        assert_eq!(
            libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut held),
            0
        );
        (action.sa_sigaction, libc::sigismember(&held, signal) == 1)
    }
}

/// `guarded` keeps the run's SIGTERM guard active until `concluded` returns.
#[test]
fn a_sigterm_while_the_concluded_line_waits_for_its_receipt_leaves_the_run_its_outcome_and_its_line()
 {
    crate::exact_child::run(
        "soak::bound_tests::a_sigterm_while_the_concluded_line_waits_for_its_receipt_leaves_the_run_its_outcome_and_its_line",
        Duration::from_secs(120),
        || {
            use super::bound::{Begun, announced, guarded};
            let default = (libc::SIG_DFL, false);
            assert_eq!(
                signal_state(libc::SIGTERM),
                default,
                "premise: SIGTERM has its default action and is open on this thread"
            );
            let (mut held, raised) = (Vec::new(), Cell::new(false));
            let receipt = Begun {
                receipt: Signalled {
                    held: &mut held,
                    raised: &raised,
                },
                begun: true,
            };
            let outcome = guarded(receipt, PATIENT.patience, |guard, _| {
                *guard = Some(announced(Serving::installed(), Duration::from_secs(600)));
                Ok(None)
            });
            assert_eq!(outcome, Ok(None), "the run's outcome stands");
            assert!(
                raised.get() && crate::net::serving::Serving::requested(),
                "the flush raised the SIGTERM, and the guard's handler took it"
            );
            assert_eq!(
                String::from_utf8(held).unwrap(),
                format!("{SOAK_HEAD}\"concluded\": \"passed\"}}}}\n")
            );
            assert_eq!(
                signal_state(libc::SIGTERM),
                default,
                "the default action stands again behind the last line"
            );
        },
    );
}

#[test]
fn the_bound_run_s_source_installs_its_sigterm_guard_behind_the_environment_s_start_and_ahead_of_its_attach()
 {
    let source = include_str!("bound.rs");
    let text = &source[source.find("\npub(super) fn bound_run<").unwrap()..];
    let body = crate::oracle::guard_tests::tokens(&text[..text.find("\n}\n").unwrap()]).concat();
    let parts: Vec<&str> = body
        .split("*guard=Some(announced(standing,bound.run));")
        .collect();
    let [ahead, behind] = parts[..] else {
        panic!("the run's body installs its guard once: {body}");
    };
    let started = "Environment::initialize_reserved(&config,files,&mutreservation,Some(log))});letenv=matchinitialized{";
    assert!(
        ahead.contains(started),
        "the guard stands behind the statement that binds the started environment: {ahead}"
    );
    assert!(
        behind.starts_with("let(outcome,watchdog,arena)=attach_and_bump(&env,"),
        "the attach is the guard's next statement: {behind}"
    );
}

#[test]
fn the_soak_s_two_sources_ask_frame_held_ahead_of_the_memory_a_device_is_given() {
    let tokens = crate::oracle::guard_tests::tokens;
    // The body of the function at `head`, split at the one place that holds `asked`.
    let asked_once = |source: &str, head: &str, asked: &str| {
        let text = &source[source.find(head).unwrap()..];
        let body = tokens(&text[..text.find("\n}\n").unwrap()]).concat();
        let parts: Vec<&str> = body.split(asked).collect();
        let [ahead, behind] = parts[..] else {
            panic!("{head}: the body holds {asked} once: {body}");
        };
        (ahead.to_owned(), behind.to_owned())
    };
    // Each start asks through the soak's one check, of the reading its caller hands it, ahead of each call that
    // builds what a device is given or initializes the environment.
    let check = "posture_admitted(observed,policy)?;";
    let rows = [
        (
            include_str!("bound.rs"),
            "\npub(super) fn bound_run<",
            "first_build(",
        ),
        (
            include_str!("bound.rs"),
            "\npub(super) fn bound_run<",
            "Environment::initialize_reserved(",
        ),
        (
            include_str!("acceptance.rs"),
            "\npub(super) fn opened(",
            "inspection_arena(",
        ),
        (
            include_str!("acceptance.rs"),
            "\npub(super) fn opened(",
            "Environment::initialize_held(",
        ),
    ];
    for (source, head, taken) in rows {
        let (ahead, behind) = asked_once(source, head, check);
        assert!(!ahead.contains(taken), "{head}: {taken} ahead: {ahead}");
        assert!(behind.contains(taken), "{head}: {taken} behind: {behind}");
    }
    for (source, head, handed) in [
        (
            include_str!("bound.rs"),
            "\npub(super) fn bound_run<",
            [
                "files,native:",
                "Environment::initialize_reserved(&config,files,",
            ],
        ),
        (
            include_str!("acceptance.rs"),
            "\npub(super) fn opened(",
            [
                "inspection_arena(LinuxPlatform,limits,files)",
                "Environment::initialize_held(&config,files,",
            ],
        ),
    ] {
        for handed in handed {
            asked_once(source, head, handed);
        }
    }
    for (source, head, handed) in [
        (
            include_str!("bound.rs"),
            "\nimpl<'l, N: Native> Attaching<'l, LinuxPlatform, N> for Shipped<",
            "registered(env,arena,self.policy,self.files)",
        ),
        (
            include_str!("acceptance.rs"),
            "\npub(super) fn opened(",
            "registered(&env,&arena,policy,files)",
        ),
    ] {
        let (ahead, behind) = asked_once(source, head, handed);
        assert!(
            !format!("{ahead}{behind}").contains("ArenaRegistration::register("),
            "{head}: a registration past the look at the native library's files"
        );
    }
    let (registered, stepped) = asked_once(
        include_str!("acceptance.rs"),
        "\npub(super) fn opened(",
        "step_parks_over(&arena);",
    );
    assert!(
        registered.contains("registered(&env,&arena,policy,files)")
            && stepped.contains("step::<Spdk>("),
        "the step's park takes its act behind the look at the native library's files"
    );
    for (source, head, behind) in [
        (
            include_str!("bound.rs"),
            "\npub fn soak_bound(",
            "receipted(&Host::system(),&mutlock,receipt)?;",
        ),
        (
            include_str!("acceptance.rs"),
            "\npub fn device_acceptance(",
            "Ok::<_,String>(lock)",
        ),
    ] {
        let (_, locked) = asked_once(source, head, "lock=owner_lock(mappings)?;");
        let (looked, _) = locked.split_once(behind).expect("the start's next step");
        assert!(
            looked.contains("unmarked(&") && looked.contains(",observed)?;"),
            "{head}: the look at the mark between the lock and {behind}: {looked}"
        );
    }
    // Each start asks behind its claim of the device under the record's mark. On a shared reach the run takes
    // that claim in this function, so the order decides which refusal an operator reads: the claim's, of a device
    // that took the recorded address, stands ahead of the posture's. Each row holds the claim as a statement of
    // the start's own body, with what binds it and what follows it: the rows hold the order of the body's
    // statements as written, and run no start.
    let claims = [
        (
            include_str!("bound.rs"),
            "\npub(super) fn bound_run<",
            ";letclaim=claimed(&Host::system(),&nvme,host.mark,claim)?;letlimits=reserved(reach,reservations);",
        ),
        (
            include_str!("acceptance.rs"),
            "\npub(super) fn opened(",
            "{letclaim=matchclaimed(host,provenance,device,out){Ok(claim)=>claim,Err(ended)=>returnended,};",
        ),
    ];
    for (source, head, claim) in claims {
        let (ahead, _) = asked_once(source, head, check);
        assert!(
            ahead.contains(claim),
            "{head}: {claim} ahead of the check: {ahead}"
        );
    }
    // The check asks FRAME-HELD of its one reading, ahead of the rule of the address modes.
    let (ahead, behind) = asked_once(
        include_str!("bound.rs"),
        "\npub(super) fn posture_admitted(",
        "frames_held(observed,policy.allow_no_iommu)?;",
    );
    assert!(
        !ahead.contains(".admitted("),
        "the rule of the address modes ahead of FRAME-HELD: {ahead}"
    );
    assert!(
        behind.contains("observed.admitted(policy)"),
        "the rule of the address modes behind FRAME-HELD, of the same reading: {behind}"
    );
    // A start's file refers to it once outside its definition, in the entry the program calls, which hands it
    // the native reading: a call, a call that names its types and the function handed on as a value all count.
    // The handing is held from the opening of the closure that makes it, so no statement stands between that
    // opening and the reader. The file reads the posture directly twice, through whichever port: the read it
    // hands to the look at the mark of the boot, which the rows above hold between the owner lock and the
    // entry's next step, and the read it hands to the start. It names the native port three times: in its
    // import and in those two reads. The counts cover the direct call sites of the start's own file, and the
    // count of the reads holds the plain path `DmaObserved::read` alone: a read through a qualified path, as
    // `<DmaObserved>::read`, a read behind an alias or a helper, or one in another file stands outside them.
    let callers = [
        (
            include_str!("bound.rs"),
            "\npub fn soak_bound(",
            "bound_run",
            "|guard,receipt|{bound_run(&lock,config,(&bound,||DmaObserved::read(&NativeDma)),",
        ),
        (
            include_str!("acceptance.rs"),
            "\npub fn device_acceptance(",
            "opened",
            "|lock,provenance,device,out|{letobserved=||DmaObserved::read(&NativeDma);\
             opened(&host,lock,provenance,device,allow_no_iommu.value,observed,out,)}",
        ),
    ];
    for (source, head, start, handed) in callers {
        let words = tokens(source);
        let references = words
            .windows(2)
            .filter(|pair| pair[0] != "fn" && pair[1] == start);
        assert_eq!(
            references.count(),
            1,
            "{start}: the references to the start in its file"
        );
        let reads = words
            .windows(3)
            .filter(|read| **read == ["DmaObserved", "::", "read"]);
        assert_eq!(
            reads.count(),
            2,
            "{start}: the direct reads of the posture in the start's file, the look's and the start's"
        );
        let native = words.iter().filter(|word| **word == "NativeDma");
        assert_eq!(
            native.count(),
            3,
            "{start}: the native port in the file, its import and the entry's two reads"
        );
        asked_once(source, head, handed);
    }
}

fn sim_run<W: std::io::Write>(storage: &Storage<TestPlatform>, receipt: W) -> Option<SoakFailure> {
    sim_run_for(storage, receipt, Duration::from_millis(200))
}

fn sim_run_for<W: std::io::Write>(
    storage: &Storage<TestPlatform>,
    receipt: W,
    run: Duration,
) -> Option<SoakFailure> {
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let Device { volume, control } = Device::new(storage, &arena);
    let reader = storage.register().unwrap();
    let config = SoakConfig {
        body_cap: 40_000,
        capacity: 8,
        pressure: 2,
        cut_every: 8,
        ..PATIENT
    };
    let mut soak = Soak::new(storage, volume, reader, config, receipt);
    soak.device = Some(control);
    soak.begin(super::bound::DRIVEN, None);
    let ended = super::bound::soaked(soak, run, None);
    assert!(matches!(ended.closed, Closed::Drained(_)));
    ended.failure
}

#[test]
fn a_drained_run_s_receipt_opens_with_its_run_line_and_ends_passed_behind_its_lifecycle_line() {
    use super::bound::{Begun, DRIVEN, concluded};
    let mut storage = heap_storage_on(512 << 10, 64 << 10);
    let mut receipt = Begun {
        receipt: Vec::new(),
        begun: false,
    };
    let failure = sim_run(&storage, &mut receipt);
    assert_eq!(failure, None, "premise: the soak recorded no failure");
    let outcome = conclude(Ok(failure), drain(&mut storage));
    assert!(receipt.begun, "the run line marks the receipt begun");
    let mut written = receipt.receipt.clone();
    let receipt = Begun {
        receipt: &mut written,
        begun: receipt.begun,
    };
    assert_eq!(concluded(receipt, outcome, PATIENT.patience), Ok(None));
    let text = String::from_utf8(written).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let [first, cuts @ .., lifecycle, last] = lines.as_slice() else {
        panic!("a run line, a lifecycle line and a last line: {text}");
    };
    assert_eq!(*first, DRIVEN);
    assert!(
        !cuts.is_empty() && cuts.iter().all(|cut| cut.contains("\"cut\": ")),
        "{text}"
    );
    assert!(
        lifecycle.contains("\"lifecycle\": \"drained\"")
            && lifecycle.contains("\"failure\": \"None\""),
        "{lifecycle}"
    );
    assert_eq!(*last, format!("{SOAK_HEAD}\"concluded\": \"passed\"}}}}"));
}

#[test]
fn a_passed_receipt_names_the_bytes_of_the_volume_that_the_run_occupied() {
    use super::bound::{Begun, concluded};
    use super::run_lines::{RecordedHost, run_line};
    use crate::failover::records::Reach;
    use crate::storage::{AttachError, IO_UNIT};
    const OCCUPIED: u64 = 64 * 1024 * 1024;
    let mut storage = smoke_storage();
    let arena = sim_arena();
    let short = OCCUPIED - IO_UNIT as u64;
    let (disk, _control) = attached(SimConfig {
        capacity: short,
        queue_depth: u32::from(EBS.table_depth),
        max_transfer: EBS.buffer_bytes,
        ..config_for(7)
    });
    let refused = attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        ServingAuthority::fixture(),
        EBS.table_depth,
    )
    .map_err(|(error, _)| error)
    .err();
    assert_eq!(
        refused,
        Some(AttachError::VolumeExceedsDevice {
            raw_bytes: OCCUPIED,
            capacity: short
        }),
        "premise: the soak's volume spans 64 MiB from the device's start, so the attach refuses a device one unit short of that"
    );
    let nvme = binding(DeviceKind::Ebs, 0x8061, "vol0a");
    assert_eq!(
        nvme.capacity,
        1024 * 1024 * 1024,
        "premise: a volume of 1 GiB"
    );
    let host = RecordedHost {
        instance: "i-0a".to_owned(),
        boot: "8d3c1b2a-0000-4000-8000-000000000001".to_owned(),
        mark: None,
    };
    let line = run_line(
        &SMOKE,
        &QUICK_BOUND,
        (&host, None),
        &nvme,
        Reach::Shared,
        1,
        &AttachShape::EBS,
    );
    let (failure, mut written) = {
        let (mut soak, _control, _registry) = reserved_soak(&storage, &arena, SMOKE);
        soak.begin(&line, None);
        for _ in 0..2_000 {
            let _ = soak.step();
        }
        let ended = soak.close();
        assert!(matches!(ended.closed, Closed::Drained(_)));
        (ended.failure, ended.receipt)
    };
    assert_eq!(failure, None, "premise: the soak recorded no failure");
    let receipt = Begun {
        receipt: &mut written,
        begun: true,
    };
    let outcome = conclude(Ok(failure), drain(&mut storage));
    assert_eq!(concluded(receipt, outcome, PATIENT.patience), Ok(None));
    let text = String::from_utf8(written).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let [first, .., last] = lines.as_slice() else {
        panic!("a run line and a last line: {text}");
    };
    assert_eq!(*last, format!("{SOAK_HEAD}\"concluded\": \"passed\"}}}}"));
    assert!(
        first.contains("\"occupied_bytes\": 67108864, \"volume_bytes\": 1073741824}"),
        "no line of the receipt holds 67108864 as the bytes the run occupied, beside the volume's 1073741824: {first}"
    );
}

#[test]
fn a_soak_with_no_failure_whose_storage_does_not_drain_ends_its_receipt_in_the_drain_s_error() {
    use super::bound::{Begun, concluded};
    let (mut storage, _log) = logged_storage(Some(REFUSED_UNMAP));
    let mut written = Vec::new();
    let failure = sim_run(&storage, &mut written);
    assert_eq!(failure, None, "premise: the soak recorded no failure");
    let drained = drain(&mut storage);
    let error = drained.clone().expect_err("premise: the refused unmap");
    let receipt = Begun {
        receipt: &mut written,
        begun: true,
    };
    let outcome = concluded(receipt, conclude(Ok(failure), drained), PATIENT.patience);
    assert_eq!(outcome, Err(error.clone()));
    let text = String::from_utf8(written).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let [.., lifecycle, last] = lines.as_slice() else {
        panic!("the receipt holds a lifecycle line and a last line: {text}");
    };
    assert!(
        lifecycle.contains("\"lifecycle\": \"drained\"")
            && lifecycle.contains("\"failure\": \"None\""),
        "premise: the lifecycle line reads as a run with no failure: {lifecycle}"
    );
    assert_eq!(
        *last,
        format!(
            "{SOAK_HEAD}\"concluded\": \"error\", \"error\": {}}}}}",
            super::run_lines::json_string(&error)
        )
    );
}

#[test]
fn a_run_line_the_receipt_refuses_fails_the_run_as_receipt_and_the_run_takes_no_step() {
    let storage = heap_storage_on(512 << 10, 64 << 10);
    let mut receipt = Refusing { writes: 0 };
    let failure = sim_run(&storage, &mut receipt);
    assert_eq!(failure, Some(no_space()));
    assert_eq!(
        receipt.writes, 2,
        "the run line and the lifecycle line: a step would add the close's cut"
    );
}

struct Stopping {
    receipt: super::Receipt,
    filler: fs::File,
    written: bool,
    stopped: bool,
}

impl std::io::Write for Stopping {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.written = true;
        self.receipt.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.receipt.flush()?;
        if self.written && !self.stopped {
            self.stopped = true;
            for block in [1 << 16, 1] {
                let refused = loop {
                    if let Err(error) = self.filler.write(&vec![b'.'; block]) {
                        break error.kind();
                    }
                };
                assert_eq!(refused, std::io::ErrorKind::WouldBlock);
            }
        }
        Ok(())
    }
}

impl super::bound::Concluding for Stopping {
    fn conclude(&mut self, line: &str, patience: Duration) -> std::io::Result<()> {
        self.receipt.conclude(line, patience)
    }
}

#[test]
fn a_fifo_receipt_whose_reader_stops_reading_fails_the_run_as_receipt_and_the_soak_closes_drained()
{
    crate::exact_child::run(
        "soak::bound_tests::a_fifo_receipt_whose_reader_stops_reading_fails_the_run_as_receipt_and_the_soak_closes_drained",
        Duration::from_secs(120),
        || {
            use std::io::Read;
            use std::os::fd::AsRawFd;
            use std::os::unix::fs::OpenOptionsExt;

            use super::bound::{Begun, DRIVEN, concluded};
            const FIRST: &str = "{\"first\": true}\n";
            let dir = state("receipt-fifo-reader-stopped");
            let fifo = dir.join("receipt");
            crate::bind::fixture::make_fifo(&fifo);
            let end =
                |how: &mut fs::OpenOptions| how.custom_flags(libc::O_NONBLOCK).open(&fifo).unwrap();
            let mut reader = end(fs::OpenOptions::new().read(true));
            let filler = end(fs::OpenOptions::new().write(true));
            // SAFETY: `filler` is a live FIFO descriptor, and `F_GETPIPE_SZ` reads its capacity.
            let capacity = unsafe { libc::fcntl(filler.as_raw_fd(), libc::F_GETPIPE_SZ) };
            let capacity = usize::try_from(capacity).expect("the FIFO states its capacity");
            let receipt = super::Receipt::over(
                end(fs::OpenOptions::new().write(true)),
                None,
                FIRST.to_owned(),
                Duration::from_millis(500),
            );
            let mut receipt = Begun {
                receipt: Stopping {
                    receipt,
                    filler,
                    written: false,
                    stopped: false,
                },
                begun: false,
            };
            let mut storage = heap_storage_on(512 << 10, 64 << 10);
            let failure = sim_run(&storage, &mut receipt);
            let drained = drain(&mut storage);
            let phase = storage.phase();
            let stopped = receipt.receipt.stopped;
            let outcome = concluded(receipt, conclude(Ok(failure), drained), PATIENT.patience);
            let mut held = vec![0; capacity + 1];
            let taken = reader.read(&mut held).unwrap();
            fs::remove_file(&fifo).unwrap();
            remove(&dir);
            assert!(stopped, "premise: the FIFO filled behind the first write");
            let timed_out = std::io::Error::from(std::io::ErrorKind::TimedOut);
            let unwritten = SoakFailure::Receipt {
                error: super::ReceiptError::of(&timed_out),
                withdrawn: None,
            };
            assert_eq!(
                (outcome, phase),
                (Ok(Some(unwritten)), Phase::Drained),
                "the run gave a line up at the receipt's bound, closed its volume and drained"
            );
            let opening = format!("{FIRST}{DRIVEN}\n");
            let (first, filling) = held[..taken].split_at(opening.len());
            assert_eq!(String::from_utf8_lossy(first), opening);
            assert!(
                filling.iter().all(|byte| *byte == b'.'),
                "the FIFO took no byte of a line behind the receipt's first write"
            );
        },
    );
}

/// The scripted run's steps for [`attach_and_drive`]. Attach `k` takes its queue entries and largest transfer from
/// `grants[k]` and records the requested queue depth. Each attach after the first applies any configured `renamed`
/// serial and `renumbered` nsid.
/// Each build records its shape and keeps its storage's log.
struct Steps {
    address: &'static str,
    kind: DeviceKind,
    grants: Vec<(u32, u32)>,
    renamed: Option<&'static str>,
    renumbered: Option<u32>,
    refused: Option<usize>,
    fatal: Option<usize>,
    mistranslated: Option<usize>,
    unpaired: Option<usize>,
    watched: bool,
    seen: Seen,
    lease_first: bool,
    asks: Option<libc::c_int>,
    leases: Vec<crate::native::DeviceLease>,
    requests: Vec<u32>,
    builds: Vec<(AttachShape, Log)>,
    first: Log,
    first_shape: AttachShape,
    receipt: Vec<u8>,
    served_buffer: Option<u32>,
    seen_at_second: Option<(usize, bool)>,
    watchdogs_at_second: Option<usize>,
}

/// Linux exposes only the first 15 bytes of the watchdog worker's name in `comm`.
fn teardown_watchdogs(awaited: usize) -> usize {
    let live = || {
        (fs::read_dir("/proc/self/task").unwrap())
            .filter_map(Result::ok)
            .filter_map(|task| fs::read_to_string(task.path().join("comm")).ok())
            .filter(|name| name.trim_end() == "teardown-watchd")
            .count()
    };
    for _ in 0..200 {
        if live() == awaited {
            return awaited;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    live()
}

impl Steps {
    fn new(address: &'static str, grants: &[(u32, u32)], first: &Log) -> Self {
        Self {
            address,
            kind: DeviceKind::Ebs,
            grants: grants.to_vec(),
            renamed: None,
            renumbered: None,
            refused: None,
            fatal: None,
            mistranslated: None,
            unpaired: None,
            watched: false,
            seen: Seen::default(),
            lease_first: false,
            asks: None,
            leases: Vec::new(),
            requests: Vec::new(),
            builds: Vec::new(),
            first: first.clone(),
            first_shape: EBS,
            receipt: Vec::new(),
            served_buffer: None,
            seen_at_second: None,
            watchdogs_at_second: None,
        }
    }
}

impl Attaching<'static, TestPlatform, crate::storage::device::Scripted> for Steps {
    fn register<'a>(
        &mut self,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        let mut registration = match self.mistranslated == Some(self.requests.len()) {
            true => registration_tests::mistranslated(env, arena),
            false => registration_tests::registered(env, arena),
        };
        if self.lease_first && self.requests.is_empty() {
            self.leases.push(registration.device_attached());
        }
        Ok(registration)
    }

    fn attach(
        &mut self,
        registration: &mut ArenaRegistration<'_>,
        config: crate::storage::SpdkConfig,
    ) -> Result<SpdkDisk<'static, crate::storage::device::Scripted>, String> {
        if !self.requests.is_empty() {
            self.seen_at_second = Some((
                self.first.calls(Op::Unmap).len(),
                scripted_attached(self.address),
            ));
            self.watchdogs_at_second = Some(teardown_watchdogs(0));
        }
        if self.refused == Some(self.requests.len()) {
            self.requests.push(config.queue_depth);
            return Err(REFUSED_ATTACH.to_owned());
        }
        let (entries, max_transfer) = self.grants.remove(0);
        let grant = (config.queue_depth, entries, max_transfer);
        let mut disk = scripted_silent_over(self.address, registration, 1 << 22, grant);
        if self.unpaired == Some(self.requests.len()) {
            disk = disk.without_pair();
        }
        scripted_registers(self.fatal == Some(self.requests.len()));
        if self.watched {
            let log = self.builds.last().map_or(&self.first, |(_, log)| log);
            self.seen = watch(&mut disk, self.address, log);
        }
        disk.set_reservation_limits(reservation_limits());
        let mut facts = facts_for(1 << 30, max_transfer);
        if !self.requests.is_empty() {
            if let Some(serial) = self.renamed {
                facts.identity.serial = serial.to_owned();
            }
            if let Some(nsid) = self.renumbered {
                facts.identity.nsid = nsid;
            }
        }
        disk.set_facts_as(self.kind, facts);
        self.requests.push(config.queue_depth);
        if let Some(signal) = self.asks.take() {
            // SAFETY: `raise` takes the signal's number by value and sends it to the calling thread.
            assert_eq!(unsafe { libc::raise(signal) }, 0);
        }
        Ok(disk)
    }

    fn build(
        &mut self,
        shape: &AttachShape,
    ) -> Result<(Storage<TestPlatform>, BufferArena<TestPlatform>), String> {
        let (platform, log) = logged_platform(None);
        let validated = storage_config(
            &SMALL_BODIES,
            &QUICK_BOUND,
            crate::storage::test_recovery(),
            shape,
        )?;
        let storage = storage_indexed(&validated, &QUICK_BOUND, platform)?;
        set_clock(&storage, &[Some(1)]);
        let arena = arena_with(
            TestPlatform::heap(4096),
            Some(reservation_limits()),
            shape.maintenance_pool(self.kind),
            shape,
            None,
        )?;
        self.builds.push((*shape, log));
        Ok((storage, arena))
    }

    fn first_shape(&self) -> AttachShape {
        self.first_shape
    }
}

const REFUSED_ATTACH: &str = "attach: the scripted step refuses this attach";

/// Runs [`attach_and_drive`] over `steps` from the soak's first storage and arena under [`PATIENT`] and
/// [`QUICK_BOUND`], and returns the outcome when the last stop succeeded, the error otherwise. The first
/// storage's log is `steps.first`.
fn attached_over(
    steps: &mut Steps,
    storage: Storage<TestPlatform>,
) -> Result<Result<Option<SoakFailure>, String>, String> {
    attached_from(steps, (EBS, storage, serving_arena()))
}

fn attached_from(
    steps: &mut Steps,
    built: (
        AttachShape,
        Storage<TestPlatform>,
        BufferArena<TestPlatform>,
    ),
) -> Result<Result<Option<SoakFailure>, String>, String> {
    attached_with(steps, built, |shape| {
        Ok(super::bound::Activated {
            session: crate::storage::next_session(),
            records: None,
            line: driven_under(shape),
            label: None,
        })
    })
}

fn driven_under(shape: &AttachShape) -> String {
    format!("{} under {shape:?}", super::bound::DRIVEN)
}

fn attached_with<'c>(
    steps: &mut Steps,
    built: (
        AttachShape,
        Storage<TestPlatform>,
        BufferArena<TestPlatform>,
    ),
    begin: impl FnOnce(&AttachShape) -> Result<super::bound::Activated<'c>, String>,
) -> Result<Result<Option<SoakFailure>, String>, String> {
    let env = Environment::detached();
    let mut receipt = Vec::new();
    let ended = attach_and_drive(
        &env,
        built,
        steps,
        PATIENT,
        (serving(), begin),
        &QUICK_BOUND,
        &mut receipt,
    )
    .map(|(outcome, _watchdog, arena)| {
        steps.served_buffer = Some(arena.config().pool(PoolKind::ReadResponse).buffer_len);
        assert_eq!(release(arena), Ok(()));
        outcome
    });
    steps.receipt = receipt;
    ended
}

fn run_built_under(
    address: &'static str,
    (kind, first): (DeviceKind, AttachShape),
    grants: &[(u32, u32)],
) -> (Result<Option<SoakFailure>, String>, Steps) {
    let mut steps = Steps::new(address, grants, &Log::default());
    steps.kind = kind;
    steps.first_shape = first;
    let built = super::bound::first_build(&mut steps).expect("the first storage and arena");
    steps.first = steps.builds[0].1.clone();
    let outcome = attached_from(&mut steps, built)
        .expect("the controller stopped, so the run hands its outcome back");
    (outcome, steps)
}

fn built_shapes(steps: &Steps) -> Vec<AttachShape> {
    steps.builds.iter().map(|(shape, _)| *shape).collect()
}

fn assert_one_run_line(steps: &Steps, served: &AttachShape) {
    let receipt = std::str::from_utf8(&steps.receipt).expect("a receipt of text");
    let line = driven_under(served);
    assert!(receipt.starts_with(&format!("{line}\n")), "{receipt}");
    assert_eq!(
        receipt.matches(super::bound::DRIVEN).count(),
        1,
        "{receipt}"
    );
}

fn assert_no_run_line(steps: &Steps) {
    assert_eq!(String::from_utf8_lossy(&steps.receipt), "");
}

/// The soak's first storage over a logged platform, and the steps of a run over `grants` that read its log.
/// Each attach of the steps builds a scripted driver at `address`, which follows the rule [`granting`] names: no
/// other case of the process uses it.
fn first_steps(address: &'static str, grants: &[(u32, u32)]) -> (Storage<TestPlatform>, Steps) {
    let (storage, log) = logged_soak_storage();
    (storage, Steps::new(address, grants, &log))
}

/// The shape a grant of `granted` selects for the soak's storage.
fn selected(granted: u32) -> AttachShape {
    AttachShape::select(granted, CHUNK).expect("a grant whose buffer holds the soak's chunk")
}

fn assert_first_drained_before_the_second_attach(steps: &Steps) {
    assert_eq!(
        steps.seen_at_second,
        Some((steps.first.mapped().len(), false)),
        "the first controller detached and every first storage mapping was unmapped before the second attach"
    );
    assert_unmapped_in_reverse(&steps.first);
}

fn attaches_once(
    address: &'static str,
    (kind, first): (DeviceKind, AttachShape),
    granted: u32,
    depth: u32,
    served_buffer: u32,
) {
    let grant = (QUEUE_ENTRIES, granted);
    let (outcome, steps) = run_built_under(address, (kind, first), &[grant, grant]);
    assert_eq!(steps.requests, [depth]);
    assert_eq!(outcome, Ok(Some(SoakFailure::NeverServing)));
    assert_eq!(built_shapes(&steps), [first], "no rebuild");
    assert_eq!(steps.served_buffer, Some(served_buffer));
    assert_one_run_line(&steps, &first);
    assert_unmapped_in_reverse(&steps.first);
    assert!(!scripted_attached(address));
}

fn attaches_twice(
    address: &'static str,
    (kind, first): (DeviceKind, AttachShape),
    granted: u32,
    depths: [u32; 2],
    served_buffer: u32,
) {
    let grant = (QUEUE_ENTRIES, granted);
    let (outcome, steps) = run_built_under(address, (kind, first), &[grant, grant]);
    assert_eq!(steps.requests, depths);
    assert_eq!(
        outcome,
        Ok(Some(SoakFailure::NeverServing)),
        "the soak ran its workload over the silent driver and closed its volume"
    );
    assert_eq!(built_shapes(&steps), [first, selected(granted)]);
    assert_first_drained_before_the_second_attach(&steps);
    assert_eq!(
        steps.watchdogs_at_second,
        Some(0),
        "the first stop's teardown watchdog ended before the second attach"
    );
    assert_unmapped_in_reverse(&steps.builds[1].1);
    assert_eq!(steps.served_buffer, Some(served_buffer));
    assert_one_run_line(&steps, &selected(granted));
    assert!(!scripted_attached(address));
    assert!(steps.grants.is_empty());
}

#[test]
fn a_run_of_the_ebs_kind_over_a_131_072_grant_attaches_twice_the_second_at_24_and_drains() {
    crate::exact_child::run(
        "soak::bound_tests::a_run_of_the_ebs_kind_over_a_131_072_grant_attaches_twice_the_second_at_24_and_drains",
        Duration::from_secs(120),
        || {
            let armed = crate::storage::device::connect::teardown_watchdog().unwrap();
            assert_eq!(
                teardown_watchdogs(1),
                1,
                "premise: the listing shows an armed teardown watchdog"
            );
            drop(armed);
            let kind = DeviceKind::Ebs;
            let first = (kind, AttachShape::expected(kind, CHUNK));
            attaches_twice(
                "scripted:soak-two-attaches",
                first,
                131_072,
                [16, 24],
                131_072,
            );
        },
    );
}

#[test]
fn a_run_of_the_nvme_kind_over_a_131_072_grant_attaches_once_at_24() {
    crate::exact_child::run(
        "soak::bound_tests::a_run_of_the_nvme_kind_over_a_131_072_grant_attaches_once_at_24",
        Duration::from_secs(120),
        || {
            let kind = DeviceKind::Nvme;
            let first = (kind, AttachShape::expected(kind, CHUNK));
            attaches_once("scripted:soak-nvme-one-attach", first, 131_072, 24, 131_072);
        },
    );
}

#[test]
fn a_run_of_the_nvme_kind_over_a_196_608_grant_attaches_once_at_24() {
    crate::exact_child::run(
        "soak::bound_tests::a_run_of_the_nvme_kind_over_a_196_608_grant_attaches_once_at_24",
        Duration::from_secs(120),
        || {
            let kind = DeviceKind::Nvme;
            let first = (kind, AttachShape::expected(kind, CHUNK));
            attaches_once("scripted:soak-nvme-196608", first, 196_608, 24, 131_072);
        },
    );
}

#[test]
fn a_run_of_the_nvme_kind_over_a_262_144_grant_attaches_once_at_24() {
    crate::exact_child::run(
        "soak::bound_tests::a_run_of_the_nvme_kind_over_a_262_144_grant_attaches_once_at_24",
        Duration::from_secs(120),
        || {
            let kind = DeviceKind::Nvme;
            let first = (kind, AttachShape::expected(kind, CHUNK));
            attaches_once("scripted:soak-nvme-wide-grant", first, 262_144, 24, 131_072);
        },
    );
}

#[test]
fn a_run_of_the_nvme_kind_over_a_65_536_grant_attaches_twice_at_24_under_the_grant_s_shape() {
    crate::exact_child::run(
        "soak::bound_tests::a_run_of_the_nvme_kind_over_a_65_536_grant_attaches_twice_at_24_under_the_grant_s_shape",
        Duration::from_secs(120),
        || {
            let kind = DeviceKind::Nvme;
            let first = (kind, AttachShape::expected(kind, CHUNK));
            attaches_twice(
                "scripted:soak-nvme-narrow-grant",
                first,
                65_536,
                [24, 24],
                65_536,
            );
        },
    );
}

#[test]
fn a_run_built_for_65_536_bytes_over_a_131_072_grant_attaches_twice_at_24_under_the_grant_s_shape()
{
    crate::exact_child::run(
        "soak::bound_tests::a_run_built_for_65_536_bytes_over_a_131_072_grant_attaches_twice_at_24_under_the_grant_s_shape",
        Duration::from_secs(120),
        || {
            let first = (DeviceKind::Ebs, selected(65_536));
            attaches_twice(
                "scripted:soak-unselected-first-shape",
                first,
                131_072,
                [24, 24],
                131_072,
            );
        },
    );
}

#[test]
fn a_run_of_the_hdd_kind_over_a_262_144_grant_attaches_once_at_16() {
    crate::exact_child::run(
        "soak::bound_tests::a_run_of_the_hdd_kind_over_a_262_144_grant_attaches_once_at_16",
        Duration::from_secs(120),
        || {
            let kind = DeviceKind::Hdd;
            let first = (kind, AttachShape::expected(kind, CHUNK));
            attaches_once("scripted:soak-hdd-one-attach", first, 262_144, 16, 262_144);
        },
    );
}

#[test]
fn a_run_of_the_ebs_kind_over_a_262_144_grant_attaches_once_at_16() {
    crate::exact_child::run(
        "soak::bound_tests::a_run_of_the_ebs_kind_over_a_262_144_grant_attaches_once_at_16",
        Duration::from_secs(120),
        || {
            let kind = DeviceKind::Ebs;
            let first = (kind, AttachShape::expected(kind, CHUNK));
            attaches_once("scripted:soak-one-attach", first, 262_144, 16, 262_144);
        },
    );
}

#[test]
fn a_second_attach_whose_queue_grants_fewer_than_24_commands_ends_the_run_with_the_shape_s_refusal()
{
    const ADDRESS: &str = "scripted:soak-second-table";
    let (storage, mut steps) = first_steps(ADDRESS, &[(QUEUE_ENTRIES, 131_072), (16, 131_072)]);
    let outcome = attached_over(&mut steps, storage)
        .expect("the controller stopped, so the run hands its outcome back");
    let shape = selected(131_072);
    assert_eq!(
        outcome,
        Err(format!(
            "attach shape: the driver's effective queue takes 12 commands, fewer than the shape's 24; \
             Table(DepthExceedsDevice {{ depth: 24, queue_depth: 12 }}) of {shape:?}; {ACT}"
        ))
    );
    assert_eq!(steps.requests, [16, 24]);
    assert_no_run_line(&steps);
    assert!(
        !scripted_device_commanded(),
        "a refused shape reaches the device with no command"
    );
    assert_first_drained_before_the_second_attach(&steps);
    assert_unmapped_in_reverse(&steps.builds[0].1);
    assert!(!scripted_attached(ADDRESS));
}

#[test]
fn a_stop_refused_behind_a_failed_bump_names_the_bump_s_error_in_its_own() {
    crate::exact_child::run(
        "soak::bound_tests::a_stop_refused_behind_a_failed_bump_names_the_bump_s_error_in_its_own",
        Duration::from_secs(120),
        || {
            const ADDRESS: &str = "scripted:soak-stop-behind-failed-bump";
            const FAILED: &str = "soak session: the scripted bump fails behind its acknowledgement";
            let (storage, mut steps) = first_steps(ADDRESS, &[(QUEUE_ENTRIES, 262_144)]);
            steps.lease_first = true;
            let error = attached_with(&mut steps, (EBS, storage, serving_arena()), |_| {
                Err(FAILED.to_owned())
            })
            .expect_err("the registration keeps a device that proved no stop");
            assert!(error.starts_with("unregister: "), "{error}");
            assert!(
                error.ends_with(&format!(
                    "; ahead of this stop the run ended with: {FAILED}"
                )),
                "{error}"
            );
            assert!(scripted_attached(ADDRESS));
        },
    );
}

const ACT: &str = "no input of the soak changes the shape, so stop soaking this volume, since each run spends an attempt of its soak store, keep this line and escalate";

fn a_second_attach_of_another_device_ends_the_run(
    address: &'static str,
    differ: impl FnOnce(&mut Steps),
    words: &str,
) {
    let grant = (QUEUE_ENTRIES, 131_072);
    let (storage, mut steps) = first_steps(address, &[grant, grant]);
    differ(&mut steps);
    let outcome = attached_over(&mut steps, storage)
        .expect("the controller stopped, so the run hands its outcome back");
    let error = outcome.expect_err("a second attach of another device serves nothing");
    assert!(error.starts_with(words), "{error}");
    assert_eq!(steps.requests, [16, 24]);
    assert_no_run_line(&steps);
    assert!(
        !scripted_device_commanded(),
        "the second driver took no command"
    );
    assert_unmapped_in_reverse(&steps.builds[0].1);
    assert!(!scripted_attached(address));
}

#[test]
fn a_second_attach_that_names_another_serial_ends_the_run_behind_the_proven_stop() {
    a_second_attach_of_another_device_ends_the_run(
        "scripted:soak-second-serial",
        |steps| steps.renamed = Some("vol0fffffffffffffff0"),
        "identity: the second attach named Some((\"vol0fffffffffffffff0\", 1))",
    );
}

#[test]
fn a_second_attach_that_names_another_nsid_ends_the_run_behind_the_proven_stop() {
    let serial = facts_for(1 << 30, 131_072).identity.serial;
    a_second_attach_of_another_device_ends_the_run(
        "scripted:soak-second-nsid",
        |steps| steps.renumbered = Some(2),
        &format!(
            "identity: the second attach named Some(({serial:?}, 2)) where the first named Some(({serial:?}, 1))"
        ),
    );
}

#[test]
fn a_second_attach_at_another_grant_ends_the_run_with_the_member_that_departs() {
    for (address, again, words) in [
        (
            "scripted:soak-second-grant-above",
            262_144,
            "Departs { member: ReadCommands, held: 16, shape: 8 }",
        ),
        (
            "scripted:soak-second-grant-below",
            65_536,
            "Departs { member: ReadBuffer, held: 131072, shape: 65536 }",
        ),
    ] {
        let grants = [(QUEUE_ENTRIES, 131_072), (QUEUE_ENTRIES, again)];
        let (storage, mut steps) = first_steps(address, &grants);
        let outcome = attached_over(&mut steps, storage)
            .expect("the controller stopped, so the run hands its outcome back");
        let shape = selected(131_072);
        assert_eq!(
            outcome,
            Err(format!("attach shape: {words} of {shape:?}; {ACT}")),
            "a second grant of {again}"
        );
        assert_eq!(steps.requests, [16, 24]);
        assert_no_run_line(&steps);
        assert!(
            !scripted_device_commanded(),
            "a refused shape reaches the device with no command"
        );
        assert_first_drained_before_the_second_attach(&steps);
        assert_unmapped_in_reverse(&steps.builds[0].1);
        assert!(!scripted_attached(address));
    }
}

#[test]
fn a_run_over_a_grant_below_the_record_chunk_ends_with_the_shape_s_refusal_behind_the_proven_stop()
{
    const ADDRESS: &str = "scripted:soak-header-fit-one-attach";
    let (storage, mut steps) = first_steps(ADDRESS, &[(QUEUE_ENTRIES, 4096)]);
    let outcome = attached_over(&mut steps, storage)
        .expect("the controller stopped, so the run hands its outcome back");
    assert_eq!(
        outcome,
        Err(format!(
            "attach shape: the driver's largest usable transfer of 4096 bytes selects a buffer below the record chunk of 8192 bytes; \
             HeaderFit {{ granted: 4096, chunk: 8192 }} of {EBS:?}; {ACT}"
        ))
    );
    assert_eq!(steps.requests, [16], "no second attach");
    assert!(steps.builds.is_empty(), "no rebuild");
    assert_no_run_line(&steps);
    assert!(
        !scripted_device_commanded(),
        "a refused shape reaches the device with no command"
    );
    assert_unmapped_in_reverse(&steps.first);
    assert!(!scripted_attached(ADDRESS));
}

#[test]
fn a_failed_stop_between_the_attaches_ends_the_run_with_its_error_and_no_second_attach() {
    const ADDRESS: &str = "scripted:soak-between-stop";
    let grant = (QUEUE_ENTRIES, 131_072);
    let (storage, mut steps) = first_steps(ADDRESS, &[grant, grant]);
    steps.lease_first = true;
    let error = attached_over(&mut steps, storage)
        .expect_err("the first registration keeps a device that proved no stop");
    assert!(error.starts_with("unregister: "), "{error}");
    assert_eq!(steps.requests, [16], "no second attach");
    assert!(steps.builds.is_empty(), "no rebuild");
    assert_no_run_line(&steps);
    assert!(
        steps.first.calls(Op::Unmap).is_empty(),
        "a failed stop leaves every storage mapping mapped"
    );
}

fn cleanup_refused_between_the_attaches(
    address: &'static str,
    (arena, storage): (Option<Fail>, Option<Fail>),
) -> (String, Steps) {
    let (platform, log) = logged_platform(storage);
    let storage = soak_storage(&SMALL_BODIES, platform);
    let (platform, _) = logged_platform(arena);
    let arena = arena_with(
        platform,
        Some(reservation_limits()),
        EBS.maintenance_pool(DeviceKind::Ebs),
        &EBS,
        None,
    )
    .expect("the soak's arena");
    let grant = (QUEUE_ENTRIES, 131_072);
    let mut steps = Steps::new(address, &[grant, grant], &log);
    let error = attached_from(&mut steps, (EBS, storage, arena))
        .expect_err("a cleanup that failed between the attaches ends the run");
    assert_eq!(steps.requests, [16], "no second attach");
    assert!(steps.builds.is_empty(), "no rebuild");
    assert_no_run_line(&steps);
    assert!(!scripted_attached(address));
    (error, steps)
}

#[test]
fn a_failed_release_between_the_attaches_ends_the_run_with_its_error_and_no_second_attach() {
    let (error, steps) = cleanup_refused_between_the_attaches(
        "scripted:soak-between-release",
        (Some(REFUSED_UNMAP), None),
    );
    assert!(error.starts_with("arena release retained "), "{error}");
    assert_eq!(parts(&error).len(), 1, "{error}");
    assert_unmapped_in_reverse(&steps.first);
}

#[test]
fn a_failed_drain_between_the_attaches_ends_the_run_with_its_error_and_no_second_attach() {
    let (error, _) = cleanup_refused_between_the_attaches(
        "scripted:soak-between-drain",
        (None, Some(REFUSED_UNMAP)),
    );
    assert!(error.starts_with("finalize: "), "{error}");
    assert!(error.contains("retained: 1"), "{error}");
    assert_eq!(parts(&error).len(), 1, "{error}");
}

#[test]
fn a_failed_release_and_a_failed_drain_between_the_attaches_join_arena_first() {
    let (error, _) = cleanup_refused_between_the_attaches(
        "scripted:soak-between-both",
        (Some(REFUSED_UNMAP), Some(REFUSED_UNMAP)),
    );
    let parts = parts(&error);
    assert_eq!(parts.len(), 2, "{error}");
    assert!(parts[0].starts_with("arena release retained "), "{error}");
    assert!(parts[1].starts_with("finalize: "), "{error}");
}

fn shipped<'l, 'r>(
    setup: &'l crate::bind::authority_tests::Setup,
    nvme: &'r NvmeBinding,
) -> super::bound::Shipped<'l, 'r, crate::storage::device::Scripted> {
    let claim = crate::storage::device::DeviceClaim::acquire(setup.host(), nvme)
        .expect("the run's claim of the recorded device");
    shipped_under(setup, nvme, (Some(reservation_limits()), claim))
}

fn shipped_under<'l, 'r>(
    setup: &'l crate::bind::authority_tests::Setup,
    nvme: &'r NvmeBinding,
    (limits, claim): (
        Option<ReservationLimits>,
        crate::storage::device::DeviceClaim,
    ),
) -> super::bound::Shipped<'l, 'r, crate::storage::device::Scripted> {
    super::bound::Shipped {
        host: setup.host().clone(),
        lock: &setup.lock,
        metadata: Box::new(|| Ok(Box::new(crate::bind::authority_tests::Placement))),
        nvme,
        limits,
        claim,
        policy: crate::native::DmaPolicy {
            allow_no_iommu: true,
        },
        built: (&SMOKE, &QUICK_BOUND, crate::storage::test_recovery()),
        files: None,
        native: std::marker::PhantomData,
    }
}

#[test]
fn the_shipped_steps_attach_twice_under_shares_of_the_run_s_claim_and_the_device_lock_holds_between()
 {
    use super::bound::spdk_for;
    use crate::storage::device::connect::stop;
    use crate::storage::device::{DeviceClaim, recorded_serving_attach};
    let bdf = "0000:5c:1d.0";
    let setup = recorded_serving_attach(bdf);
    let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
    let host = setup.host().clone();
    let free = || DeviceClaim::acquire(&host, &nvme).is_ok();
    assert!(free(), "premise: no claim holds the device lock");
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut steps = shipped(&setup, &nvme);
    assert!(!free(), "premise: the run's claim holds the device lock");
    for request in [SPDK, spdk_for(&selected(131_072))] {
        let mut registration = registration_tests::ready(&env, &arena);
        let disk = steps
            .attach(&mut registration, request)
            .expect("the shipped attach under a share of the run's claim");
        assert!(scripted_attached(bdf));
        assert!(!free(), "the attached driver's device lock is held");
        drop(stop(disk, registration, PATIENT.patience).expect("the proven stop"));
        assert!(!scripted_attached(bdf));
        assert!(
            !free(),
            "the run's claim holds the device lock behind the driver's detach"
        );
    }
    drop(steps);
    assert!(free(), "the steps' end released the device lock");
}

/// The run holds its DMA policy to the host's posture beside its configuration's admission and ahead of its
/// storage. In the first row the host shows no guest IOMMU and VFIO in no-IOMMU mode under the policy that allows
/// no host without an IOMMU; in the second the IOMMU class cannot be read under the policy that allows one. The
/// registration's rule admits neither address mode for either row, so the run ends with the line of that posture,
/// which names the row's policy and both readings as the row set them, behind one read. The receipt holds no
/// byte, the store's persisted record counts no further attempt, no attachment of the run's address stands behind
/// the end, and the device lock is free.
///
/// The case holds the process's one environment start across the run, so no initialization can be entered: a
/// run that went on to its environment would end with that stage's refusal. The run's storage has no stand-in,
/// so every row's volume has no bytes: the run's admission passes such a volume, and the storage's configuration
/// refuses it ahead of every mapping. A run that reached its storage ahead of the check would therefore end on
/// `metadata units: past the volume`, on a host with hugepages and on one with none, where its thread may use
/// two CPUs.
///
/// A premise stands ahead of the rows: the child's thread may use a CPU below the native environment's limit on a
/// core's number. The run asks for such a CPU ahead of its admission and of its check, and a thread with none
/// ends there in every row, with no read of the posture, which the case does not take for an end of a row.
///
/// In the third row the run's admission refuses a zero run, over a posture that no policy admits. The run ends on
/// the admission's line with no read of the posture: a run that held its policy to the posture ahead of its
/// admission would end on the posture's line, behind one read.
///
/// In the fourth row the policy admits the posture: no guest IOMMU with VFIO in no-IOMMU mode, under the policy
/// that allows such a host. The run goes on past its check, behind one read, and ends at the first stage behind
/// the check that refuses. Where the child's thread may use two CPUs or more, that is the storage's
/// configuration, which refuses the row's volume. Where it may use one, the run's recovery limits, which stand
/// between the check and the storage, find no CPU apart from the owner's and name that CPU. The row shows that the
/// run went on past the check and no more: the stages behind the check have no stand-in.
///
/// In the fifth row the policy allows the posture, and the reading shows a road on which the kernel moves a huge
/// page. The run ends at its check on the registration's own line for such a host, behind the same one read: the
/// check holds FRAME-HELD to the seam's reading. A run that read the host itself for that rule would pass it on a
/// host that shows no such road, and end on the posture's line, since the rule of the address modes refuses a
/// reading that holds a road. In the sixth row the policy forbids the posture over the same reading: the run ends
/// on the posture's line, which names the reading's two observations and leaves the road out, since closing it
/// would not admit the host under that policy.
#[test]
fn the_bound_run_ends_ahead_of_its_storage_where_its_policy_admits_no_address_mode_for_the_host_s_posture()
 {
    crate::exact_child::run(
        "soak::bound_tests::the_bound_run_ends_ahead_of_its_storage_where_its_policy_admits_no_address_mode_for_the_host_s_posture",
        Duration::from_secs(120),
        || {
            use super::bound::{bound_run, store_prepared};
            use super::run_lines::RecordedHost;
            use super::store::tests::shard_record;
            use crate::native::{DmaObserved, OpenRoad, OpenRoads};
            use crate::storage::device::{DeviceClaim, Live, recorded_attach};
            const BDF: &str = "0000:5d:12.1";
            let mut setup = recorded_attach(1, Live::Recorded, BDF);
            let host = setup.host().clone();
            let super::bound::Recorded {
                instance,
                boot,
                nvme,
                mark,
            } = super::bound::recorded(&host, &setup.lock).unwrap();
            let recorded = RecordedHost {
                instance,
                boot,
                mark,
            };
            let unreadable = DmaObserved {
                guest_iommu: None,
                vfio_no_iommu: Some(false),
                movable: None,
            };
            let physical = DmaObserved {
                guest_iommu: Some(false),
                vfio_no_iommu: Some(true),
                movable: None,
            };
            let open = DmaObserved {
                movable: Some(OpenRoads(
                    OpenRoad::ContiguousMemory { bytes: 128 << 20 },
                    None,
                )),
                ..physical
            };
            let quick = BoundConfig {
                raw_bytes: 0,
                ..QUICK_BOUND
            };
            assert_eq!(
                admit(&PATIENT, &quick),
                Ok(()),
                "premise: the run's admission passes a volume of no bytes"
            );
            let iommu = DmaObserved {
                guest_iommu: Some(true),
                vfio_no_iommu: Some(false),
                movable: None,
            };
            let listed = BoundConfig {
                allow_no_iommu: true,
                ..quick
            };
            let allowed = CpuSet::current().expect("premise: the child's affinity mask reads");
            let limit = spdk_sys::RTE_MAX_LCORE as usize;
            assert!(
                allowed.cpus().any(|cpu| cpu < limit),
                "premise: the child's thread may use a CPU below {limit}, the native environment's limit on a \
                 core's number: the run asks for one ahead of its admission and of its check, and ends there \
                 without one"
            );
            let past_the_check = match (allowed.len(), allowed.cpus().next()) {
                (1, Some(owner)) => {
                    format!("recovery CPUs: none apart from the owner's CPU {owner}")
                }
                _ => "metadata units: past the volume".to_owned(),
            };
            let rows = [
                (
                    BoundConfig {
                        allow_no_iommu: false,
                        ..quick
                    },
                    physical,
                    "DMA policy: DmaPolicy { allow_no_iommu: false } admits no address mode for \
                     DmaObserved { guest_iommu: Some(false), vfio_no_iommu: Some(true), movable: None }",
                    1,
                ),
                (
                    BoundConfig {
                        allow_no_iommu: true,
                        ..quick
                    },
                    unreadable,
                    "DMA policy: DmaPolicy { allow_no_iommu: true } admits no address mode for \
                     DmaObserved { guest_iommu: None, vfio_no_iommu: Some(false), movable: None }",
                    1,
                ),
                (
                    BoundConfig {
                        run: Duration::ZERO,
                        ..quick
                    },
                    unreadable,
                    "run: zero seconds",
                    0,
                ),
                (
                    BoundConfig {
                        allow_no_iommu: true,
                        ..quick
                    },
                    physical,
                    past_the_check.as_str(),
                    1,
                ),
                (
                    BoundConfig {
                        allow_no_iommu: true,
                        ..quick
                    },
                    open,
                    "registration: Frames: no IOMMU pins a huge page here, and the kernel may move one that a \
                     device addresses: CmaTotal: 131072 kB: take numa_cma= off the kernel's command line, add \
                     cma=0 there and boot the host",
                    1,
                ),
                (
                    BoundConfig {
                        allow_no_iommu: false,
                        ..quick
                    },
                    open,
                    "DMA policy: DmaPolicy { allow_no_iommu: false } admits no address mode for \
                     DmaObserved { guest_iommu: Some(false), vfio_no_iommu: Some(true), movable: None }",
                    1,
                ),
            ];
            // On a thread that may use one CPU alone, the recovery limits end each row that passes the check,
            // ahead of the start's files, of its stop guard and of its look at the mark: such a row ends on their
            // line whatever stands behind them, and no row's guard stands.
            let one_cpu = allowed.len() == 1;
            let under_the_mark = if one_cpu {
                past_the_check.as_str()
            } else {
                marked_tests::MARKED
            };
            let rows = rows.map(|row| (row, false)).into_iter().chain([
                ((listed, physical, under_the_mark, 1), true),
                ((listed, iommu, past_the_check.as_str(), 1), true),
            ]);
            for ((bound, shown, line, read), marked) in rows {
                let laid = marked.then(|| setup.lock.lay_boot_mark(&recorded.boot).unwrap());
                let prepared = store_prepared(&host, &mut setup.lock, nvme.clone()).unwrap();
                assert!(
                    prepared.3.is_some(),
                    "premise: the open of a single-reach store took the run's claim"
                );
                let attempts = shard_record(&setup.state).attempts;
                let reads = Cell::new(0);
                let observed = || {
                    reads.set(reads.get() + 1);
                    shown
                };
                let (mut receipt, mut guard) = (Vec::new(), None);
                let _start = Environment::reserve()
                    .expect("the process's environment start is unspent ahead of the run");
                let ended = bound_run(
                    &setup.lock,
                    PATIENT,
                    (&bound, observed),
                    (prepared, &recorded),
                    (None, serving()),
                    &mut receipt,
                    &mut guard,
                );
                assert_eq!(
                    ended,
                    Err(refusal_of(line, bound.allow_no_iommu)),
                    "the run ends with the row's line"
                );
                assert_eq!(reads.get(), read, "{line}: the run's reads of the posture");
                let taken = bound.allow_no_iommu && shown == physical && !one_cpu;
                assert_eq!(
                    guard.is_some(),
                    taken,
                    "{line}: the stop guard stands ahead of the mark alone"
                );
                let mark = setup.state.join(crate::bind::BOOT_MARK_NAME);
                assert_eq!(mark.exists(), marked, "{line}: the mark behind the end");
                if let Some(laid) = laid {
                    setup.lock.lift_boot_mark(laid).unwrap();
                }
                assert_eq!(
                    String::from_utf8_lossy(&receipt),
                    "",
                    "{line}: the receipt's bytes"
                );
                assert_eq!(
                    shard_record(&setup.state).attempts,
                    attempts,
                    "{line}: the persisted attempt counter"
                );
                assert!(
                    !scripted_attached(BDF),
                    "{line}: no attachment of the address stands behind the end"
                );
                assert!(
                    DeviceClaim::acquire(&host, &nvme).is_ok(),
                    "{line}: the end released the device lock"
                );
            }
        },
    );
}

/// The text a start ends on for a row's `line`. A posture's line carries behind it the cause and the remedy
/// lines of the registration's mode refusal under the same policy, without that refusal's tail on a mode that
/// DPDK chose; every other line stands alone.
pub(super) fn refusal_of(line: &str, allow_no_iommu: bool) -> String {
    if !line.starts_with("DMA policy: ") {
        return line.to_owned();
    }
    format!("{line}{}", cause_and_remedy_written(allow_no_iommu))
}

/// A posture for which the registration's rule admits no address mode ends the check of the two starts on its
/// own line, the policy and the reading, with the cause and the remedy that the registration's mode refusal
/// gives under the same policy behind it, under each of the two policies. Three readings decide that the host
/// pins nothing: an IOMMU class that cannot be read beside VFIO in IOMMU mode, and a guest IOMMU beside VFIO in
/// no-IOMMU mode or beside no reading of that mode. The last two hold that the check admits no host for its guest
/// IOMMU alone, and that the line prints the guest IOMMU it was shown. The three others leave the pin undecided, a
/// reading that would decide it being missing: the environment's initialization would refuse each of them behind
/// what a start builds, so a check that left them to that stage would pass them here.
#[test]
fn the_starts_check_refuses_with_the_cause_and_the_remedy_of_the_registration_s_mode_refusal() {
    use super::bound::posture_admitted;
    use crate::native::{DmaObserved, DmaPolicy};
    let reading = |guest_iommu, vfio_no_iommu| DmaObserved {
        guest_iommu,
        vfio_no_iommu,
        movable: None,
    };
    let readings = [
        (
            reading(None, Some(false)),
            Some(false),
            "DmaObserved { guest_iommu: None, vfio_no_iommu: Some(false), movable: None }",
        ),
        (
            reading(None, Some(true)),
            None,
            "DmaObserved { guest_iommu: None, vfio_no_iommu: Some(true), movable: None }",
        ),
        (
            reading(None, None),
            None,
            "DmaObserved { guest_iommu: None, vfio_no_iommu: None, movable: None }",
        ),
        (
            reading(Some(false), None),
            None,
            "DmaObserved { guest_iommu: Some(false), vfio_no_iommu: None, movable: None }",
        ),
        (
            reading(Some(true), Some(true)),
            Some(false),
            "DmaObserved { guest_iommu: Some(true), vfio_no_iommu: Some(true), movable: None }",
        ),
        (
            reading(Some(true), None),
            Some(false),
            "DmaObserved { guest_iommu: Some(true), vfio_no_iommu: None, movable: None }",
        ),
    ];
    for (observed, pin, shown) in readings {
        assert_eq!(
            observed.frames(),
            pin,
            "premise: {shown}: the pin's decision"
        );
        for (allow_no_iommu, carried) in [(false, "carries no"), (true, "carries")] {
            let refused = posture_admitted(|| observed, DmaPolicy { allow_no_iommu }).unwrap_err();
            let line = format!(
                "DMA policy: DmaPolicy {{ allow_no_iommu: {allow_no_iommu} }} admits no address mode for {shown}"
            );
            assert_eq!(
                refused,
                refusal_of(&line, allow_no_iommu),
                "the posture's line, then the registration's cause and remedy"
            );
            let lines: Vec<&str> = refused.lines().collect();
            let [_, cause, remedy] = lines[..] else {
                panic!("the refusal is the posture's line, a cause and a remedy: {refused}");
            };
            assert!(
                cause.starts_with("kestrike-soak: cause: ")
                    && cause.ends_with(&format!("The command {carried} KESTRIKE_ALLOW_NO_IOMMU=1")),
                "the cause says what the command carries: {cause}"
            );
            assert!(
                remedy.starts_with("kestrike-soak: remedy: ")
                    && remedy.ends_with("any other such host"),
                "the remedy ends ahead of the registration's tail: {remedy}"
            );
        }
    }
}

/// A posture for which the registration's rule admits an address mode under the policy passes the check of the
/// two starts: a guest IOMMU with VFIO in IOMMU mode under either policy, and no guest IOMMU with VFIO in
/// no-IOMMU mode under the policy that allows such a host. The check reads the posture once.
#[test]
fn the_starts_check_passes_a_posture_for_which_the_policy_admits_an_address_mode() {
    use super::bound::posture_admitted;
    use crate::native::{DmaObserved, DmaPolicy};
    let iommu = DmaObserved {
        guest_iommu: Some(true),
        vfio_no_iommu: Some(false),
        movable: None,
    };
    let physical = DmaObserved {
        guest_iommu: Some(false),
        vfio_no_iommu: Some(true),
        movable: None,
    };
    for (shown, allow_no_iommu) in [(iommu, false), (iommu, true), (physical, true)] {
        let reads = Cell::new(0);
        let observed = || {
            reads.set(reads.get() + 1);
            shown
        };
        assert_eq!(
            posture_admitted(observed, DmaPolicy { allow_no_iommu }),
            Ok(shown),
            "{shown:?} under allow_no_iommu={allow_no_iommu}"
        );
        assert_eq!(reads.get(), 1, "{shown:?}: one read of the posture");
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Second {
    Parked {
        why: String,
        attached: bool,
        claimed: bool,
    },
    Returned {
        refused: Result<(), String>,
        attached: bool,
        leases: u32,
        claimed: bool,
        released: bool,
    },
}

/// During the second attach, every scripted connect on the worker thread returns null.
fn second_shipped_attach(bdf: &'static str, keeps: bool) -> Second {
    use super::bound::spdk_for;
    use crate::storage::device::connect::stop;
    use crate::storage::device::{DeviceClaim, Scripted, recorded_serving_attach};
    let (ending, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let setup = recorded_serving_attach(bdf);
        let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
        let claimed = {
            let (host, nvme) = (setup.host().clone(), nvme.clone());
            move || DeviceClaim::acquire(&host, &nvme).is_err()
        };
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut steps = shipped(&setup, &nvme);
        let mut registration = registration_tests::ready(&env, &arena);
        let disk = steps
            .attach(&mut registration, SPDK)
            .expect("premise: the first attach");
        drop(stop(disk, registration, PATIENT.patience).expect("premise: the proven stop"));
        assert!(
            !scripted_attached(bdf),
            "premise: the first driver detached"
        );
        Scripted::unconnected(keeps);
        let (parking, at_park) = (ending.clone(), claimed.clone());
        HELD.set(Some(Box::new(move |why: &str| {
            let parked = Second::Parked {
                why: why.to_owned(),
                attached: scripted_attached(bdf),
                claimed: at_park(),
            };
            parking.send(parked).unwrap();
        })));
        let mut registration = registration_tests::ready(&env, &arena);
        let refused = steps
            .attach(&mut registration, spdk_for(&selected(131_072)))
            .map(drop);
        let (attached, leases, held) = (scripted_attached(bdf), registration.devices(), claimed());
        drop(steps);
        let returned = Second::Returned {
            refused,
            attached,
            leases,
            claimed: held,
            released: !claimed(),
        };
        ending.send(returned).unwrap();
    });
    ended
        .recv_timeout(Duration::from_secs(30))
        .expect("the second attach parks or returns")
}

#[test]
fn the_second_shipped_attach_parks_behind_a_null_connect_only_where_the_library_kept_its_controller()
 {
    crate::storage::device::isolated(
        "soak::bound_tests::the_second_shipped_attach_parks_behind_a_null_connect_only_where_the_library_kept_its_controller",
        || {
            let refusal = SpdkAttachError::Connect;
            assert_eq!(
                second_shipped_attach("0000:5e:15.0", false),
                Second::Returned {
                    refused: Err(format!("attach: {refusal}")),
                    attached: false,
                    leases: 0,
                    claimed: true,
                    released: true,
                }
            );
            assert_eq!(
                second_shipped_attach("0000:5e:15.1", true),
                Second::Parked {
                    why: format!(
                        "attach: {refusal}\nkestrike: the refused attach kept the controller attached with its stop unproven"
                    ),
                    attached: true,
                    claimed: true,
                }
            );
        },
    );
}

#[test]
fn the_shipped_steps_name_the_first_shape_that_the_recorded_kind_expects() {
    use crate::storage::device::recorded_serving_attach;
    let setup = recorded_serving_attach("0000:5c:1c.0");
    let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
    let expected = [
        (DeviceKind::Ebs, (16, 262_144), 262_144),
        (DeviceKind::Hdd, (16, 262_144), 262_144),
        (DeviceKind::Nvme, (24, 131_072), 131_072),
    ];
    let recorded = expected.map(|(kind, _, _)| NvmeBinding {
        kind,
        ..nvme.clone()
    });
    let mut steps = shipped(&setup, &nvme);
    for (binding, (kind, members, write_join)) in recorded.iter().zip(expected) {
        steps.nvme = binding;
        let first = steps.first_shape();
        assert_eq!((first.table_depth, first.buffer_bytes), members, "{kind}");
        let of_grant = AttachShape {
            write_join,
            ..selected(first.buffer_bytes)
        };
        assert_eq!(first, of_grant, "{kind}");
    }
}

#[test]
fn the_shipped_steps_build_on_a_thread_pinned_to_the_owner_s_core() {
    use super::bound::Shipped;
    use crate::storage::device::recorded_serving_attach;
    let built = std::thread::spawn(|| {
        let allowed = CpuSet::current().unwrap();
        let core = allowed.cpus().next().expect("an allowed CPU");
        let limits = recovery(core as u32)
            .expect("premise: the thread may use a CPU apart from the owner's");
        let setup = recorded_serving_attach("0000:5c:1e.0");
        let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
        let refused = SoakConfig {
            body_cap: usize::MAX,
            ..SMOKE
        };
        let mut steps = Shipped {
            built: (&refused, &QUICK_BOUND, limits),
            ..shipped(&setup, &nvme)
        };
        let lone = CpuSet::from_cpus(&[core]).unwrap();
        lone.apply_current().unwrap();
        assert_eq!(
            CpuSet::current().unwrap(),
            lone,
            "premise: the thread may use the owner's core alone"
        );
        steps.build(&selected(131_072)).map(|_| ())
    })
    .join()
    .unwrap();
    let error = built.expect_err("the storage refuses the body cap");
    assert!(
        error.contains("body cap"),
        "the build reached the storage's configuration: {error}"
    );
}

#[test]
fn the_shipped_steps_build_their_arena_in_the_start_s_files() {
    use super::bound::Shipped;
    let setup = crate::storage::device::recorded_serving_attach("0000:5c:1e.1");
    let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
    let scratch = crate::bind::ScratchStart::new("soak-shipped-files");
    let files = scratch.lock.held_start(scratch.pool()).unwrap();
    let mut steps = Shipped {
        files: Some(&files),
        ..shipped(&setup, &nvme)
    };
    let refused = steps.build(&selected(131_072)).map(|_| ());
    let ordinary = format!(
        "the hugepage pool {} stands on a file system other than hugetlbfs, and the arena takes 2097152-byte \
         hugepages",
        scratch.pool().display()
    );
    assert_eq!(refused, Err(ordinary));
}

/// Setting the flag models expiration of the instance metadata session token.
struct Session(Arc<AtomicBool>);

impl crate::bind::Metadata for Session {
    fn get(&self, path: &str) -> std::io::Result<String> {
        if self.0.load(Ordering::Relaxed) {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        crate::bind::Metadata::get(&crate::bind::authority_tests::Placement, path)
    }
}

#[test]
fn the_shipped_steps_open_a_metadata_session_for_each_attach() {
    use super::bound::{Shipped, spdk_for};
    use crate::storage::device::connect::stop;
    use crate::storage::device::recorded_serving_attach;
    let setup = recorded_serving_attach("0000:5c:1f.0");
    let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let opened = std::cell::RefCell::new(Vec::new());
    let mut steps = Shipped {
        metadata: Box::new(|| {
            let ended = Arc::new(AtomicBool::new(false));
            opened.borrow_mut().push(ended.clone());
            Ok(Box::new(Session(ended)))
        }),
        ..shipped(&setup, &nvme)
    };
    for request in [SPDK, spdk_for(&selected(131_072))] {
        let mut registration = registration_tests::ready(&env, &arena);
        let disk = steps
            .attach(&mut registration, request)
            .expect("an attach whose own session is live");
        drop(stop(disk, registration, PATIENT.patience).expect("the proven stop"));
        for ended in opened.borrow().iter() {
            ended.store(true, Ordering::Relaxed);
        }
    }
    assert_eq!(opened.borrow().len(), 2, "one session for each attach");
}

#[test]
fn a_device_whose_atomic_unit_exceeds_its_command_ends_the_run_at_the_volume_attach_behind_the_proven_stop()
 {
    const ADDRESS: &str = "scripted:soak-unit-command";
    let _unit = crate::storage::volume_fixture::Unit::hold(16_384);
    let grant = (QUEUE_ENTRIES, 8192);
    let (storage, mut steps) = first_steps(ADDRESS, &[grant, grant]);
    let outcome = attached_over(&mut steps, storage)
        .expect("the controller stopped, so the run hands its outcome back");
    assert_eq!(
        outcome,
        Err(
            "volume: Profile(Atomics(UnitExceedsCommand { unit_bytes: 16384, command: 8192 }))"
                .to_owned()
        )
    );
    assert_eq!(steps.requests, [16, 24]);
    assert_no_run_line(&steps);
    assert_unmapped_in_reverse(&steps.builds[0].1);
    assert!(!scripted_attached(ADDRESS));
}

#[test]
fn the_shipped_attach_names_the_metadata_read_that_failed_and_leaves_no_controller_attached() {
    use super::bound::Shipped;
    use crate::failover::admission::AdmissionError;
    use crate::storage::SpdkAttachError;
    use crate::storage::device::recorded_serving_attach;
    struct Silent;
    impl crate::bind::Metadata for Silent {
        fn get(&self, _: &str) -> std::io::Result<String> {
            Err(std::io::ErrorKind::TimedOut.into())
        }
    }
    let bdf = "0000:5c:1f.3";
    let setup = recorded_serving_attach(bdf);
    let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut steps = Shipped {
        metadata: Box::new(|| Ok(Box::new(Silent))),
        ..shipped(&setup, &nvme)
    };
    let mut registration = registration_tests::ready(&env, &arena);
    let refused = steps.attach(&mut registration, SPDK).map(drop);
    let attach = SpdkAttachError::Authority(AdmissionError::Instance);
    assert_eq!(
        refused,
        Err(format!(
            "attach: {attach}\nkestrike-soak: attach: no answer from the instance metadata service for instance-id (timed out); the soak needs the instance metadata service on (HttpEndpoint enabled), its session tokens (IMDSv2) and a response hop limit that reaches this process (HttpPutResponseHopLimit)"
        ))
    );
    assert!(!scripted_attached(bdf), "no controller stays attached");
    assert_eq!(
        registration.devices(),
        0,
        "the registration counts no device"
    );
}

#[test]
fn a_mappings_file_of_another_user_or_one_any_user_can_write_is_refused_ahead_of_the_store_and_the_device()
 {
    use super::bound::{receipted, receipted_under};
    use super::policy::tests::mapped;
    use crate::bind::Trusted;
    use crate::bind::authority_tests::Setup;
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let own = fs::metadata("/proc/thread-self").unwrap().uid();
    let rows = [
        ("another user's file", own + 1, 0o644, false),
        ("a file any user can write", own, 0o666, false),
        ("a file its group can write", own, 0o664, false),
        ("the owner's rewrite", own + 1, 0o600, true),
    ];
    for (case, user, mode, rewritten) in rows {
        let mut setup = Setup::new();
        let host = setup.host().clone();
        let nvme = mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
        let named = setup.state.join("mappings");
        if rewritten {
            let mut mappings = setup.lock.mappings().unwrap();
            let other = crate::bind::NvmeBinding {
                bdf: "0000:00:1e.0".into(),
                ..nvme
            };
            mappings.nvme = Some(other);
            mappings.write(&named).unwrap();
        }
        fs::set_permissions(&named, fs::Permissions::from_mode(mode)).unwrap();
        let held = fs::read(&named).unwrap();
        let entries = |state: &std::path::Path| {
            let listed = fs::read_dir(state).unwrap();
            let mut names: Vec<_> = listed.map(|entry| entry.unwrap().file_name()).collect();
            names.sort();
            names
        };
        let stood = entries(&setup.state);
        let called = Cell::new(false);
        let trusted = Trusted::read(user).unwrap();
        let refused = receipted_under(&host, &mut setup.lock, trusted, |_| {
            called.set(true);
            Ok(())
        })
        .map(drop);
        let sentence = format!(
            "the mappings file {named:?} is to be a regular file that root or this user owns and no other user can write: it is user {own}'s, with mode {mode:04o}"
        );
        assert_eq!(refused, Err(sentence), "{case}");
        assert!(!called.get(), "{case}: the receipt's callback ran");
        assert_eq!(store_files(&setup.state), None, "{case}: a soak store");
        let stands = entries(&setup.state);
        assert_eq!(stands, stood, "{case}: an entry of the state directory");
        assert_eq!(fs::read(&named).unwrap(), held, "{case}");
        fs::set_permissions(&named, fs::Permissions::from_mode(0o644)).unwrap();
        let taken = receipted(&host, &mut setup.lock, |_| Ok(()));
        assert!(taken.is_ok(), "{case}: the user's own file of mode 0644");
    }
}

#[test]
fn each_bound_takes_the_one_decimal_spelling_of_its_number() {
    use super::bound::{Input, OperatorInputError, count, number};
    for input in Input::ALL {
        let read_as = |text: &'static str| {
            let read = move |_: &'static str| Ok::<_, OperatorInputError>(text.to_owned());
            (number(&read, input).ok(), count(&read, input).ok())
        };
        let refused = |text: &'static str| {
            let read = move |_: &'static str| Ok::<_, OperatorInputError>(text.to_owned());
            (number(&read, input).err(), count(&read, input).err())
        };
        let invalid = || Some(OperatorInputError::Invalid(input));
        for text in ["+3", "003", "00", "18446744073709551616"] {
            assert_eq!(refused(text), (invalid(), invalid()), "{input:?} {text}");
        }
        assert_eq!(read_as("0"), (Some(0), Some(0)), "{input:?}");
        assert_eq!(
            read_as("18446744073709551615"),
            (Some(u64::MAX), None),
            "{input:?}"
        );
        assert_eq!(
            read_as("4294967295"),
            (Some(u64::from(u32::MAX)), Some(u32::MAX)),
            "{input:?}"
        );
        assert_eq!(
            refused("4294967296"),
            (None, invalid()),
            "{input:?}: a count above its type"
        );
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Refused {
    Parked {
        why: String,
        disconnects: usize,
        detaches: usize,
    },
    Returned {
        refusal: String,
        leases: u32,
    },
}

fn refused_shipped_attach(
    bdf: &'static str,
    live: crate::storage::device::Live,
    reads_enabled: usize,
    config: crate::storage::SpdkConfig,
) -> Refused {
    let (ending, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let parking = ending.clone();
        HELD.set(Some(Box::new(move |why: &str| {
            let made = |call| calls().iter().filter(|made| **made == call).count();
            let _ = parking.send(Refused::Parked {
                why: why.to_owned(),
                disconnects: made(Call::Disconnect),
                detaches: made(Call::Detach),
            });
        })));
        let setup = crate::storage::device::recorded_attach(0, live, bdf);
        (0..reads_enabled).for_each(|_| scripted_registers(false));
        let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut steps = shipped(&setup, &nvme);
        let mut registration = registration_tests::ready(&env, &arena);
        let refusal = steps
            .attach(&mut registration, config)
            .map(drop)
            .expect_err("premise: the controller returns another host identifier than the one set");
        let leases = registration.devices();
        let _ = ending.send(Refused::Returned { refusal, leases });
    });
    ended
        .recv_timeout(Duration::from_secs(30))
        .expect("the attach parks or returns")
}

#[test]
fn the_shipped_attach_parks_behind_a_rollback_that_keeps_its_controller_and_names_how() {
    crate::exact_child::run(
        "soak::bound_tests::the_shipped_attach_parks_behind_a_rollback_that_keeps_its_controller_and_names_how",
        Duration::from_secs(120),
        || {
            use crate::storage::SpdkConfig;
            use crate::storage::device::Live;
            const BRIEF: SpdkConfig = SpdkConfig {
                timeout_admin_us: 1,
                slice: None,
                ..SPDK
            };
            const KEPT: &str = "kestrike: the refused attach kept the controller attached";
            let refusal = format!("attach: {}", SpdkAttachError::HostIdMismatch);
            assert_eq!(
                refused_shipped_attach("0000:5c:1b.4", Live::Recorded, 0, SPDK),
                Refused::Returned {
                    refusal: refusal.clone(),
                    leases: 0,
                },
                "a rollback whose registers read disabled and whose detach answers 0"
            );
            assert!(!scripted_attached("0000:5c:1b.4"));
            assert_eq!(
                refused_shipped_attach("0000:5c:1b.5", Live::Recorded, 4096, BRIEF),
                Refused::Parked {
                    why: format!("{refusal}\n{KEPT} with its stop unproven"),
                    disconnects: 1,
                    detaches: 0,
                },
                "a rollback whose registers read enabled and ready past the admin timeout"
            );
            assert!(scripted_attached("0000:5c:1b.5"));
            assert_eq!(
                refused_shipped_attach("0000:5c:1b.6", Live::DetachRefused, 0, SPDK),
                Refused::Parked {
                    why: format!("{refusal}\n{KEPT} behind a refused detach"),
                    disconnects: 1,
                    detaches: 1,
                },
                "a rollback whose detach is refused behind the proven disable"
            );
            assert!(scripted_attached("0000:5c:1b.6"));
        },
    );
}

/// `written` writes `line` and retries `flush` on `WouldBlock` while `patience` remains.
fn written<W: std::io::Write + ?Sized>(
    receipt: &mut W,
    line: &str,
    patience: Duration,
) -> std::io::Result<()> {
    writeln!(receipt, "{line}")?;
    let begun = std::time::Instant::now();
    loop {
        match receipt.flush() {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if begun.elapsed() > patience {
                    return Err(std::io::ErrorKind::TimedOut.into());
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            flushed => return flushed,
        }
    }
}

impl super::bound::Concluding for Vec<u8> {
    fn conclude(&mut self, line: &str, patience: Duration) -> std::io::Result<()> {
        written(self, line, patience)
    }
}

impl<W: super::bound::Concluding + ?Sized> super::bound::Concluding for &mut W {
    fn conclude(&mut self, line: &str, patience: Duration) -> std::io::Result<()> {
        (**self).conclude(line, patience)
    }
}

#[test]
fn a_run_refused_at_an_attach_or_its_identity_comparison_spends_no_attempt_and_one_that_attaches_spends_one()
 {
    crate::exact_child::run(
        "soak::bound_tests::a_run_refused_at_an_attach_or_its_identity_comparison_spends_no_attempt_and_one_that_attaches_spends_one",
        Duration::from_secs(240),
        || {
            use super::policy::tests::mapped;
            use super::store::tests::shard_record;
            use crate::bind::authority_tests::Setup;
            const ADDRESS: &str = "scripted:soak-attempts";
            let mut setup = Setup::new();
            let host = setup.host().clone();
            mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
            drop(store_opened(&host, &mut setup.lock).expect("the store's first run"));
            assert_eq!(
                shard_record(&setup.state).attempts,
                1,
                "premise: the persisted shard record holds one attempt"
            );
            let grant = (QUEUE_ENTRIES, 131_072);
            let serial = facts_for(1 << 30, 131_072).identity.serial;
            type Differ = fn(&mut Steps);
            let shape = selected(131_072);
            let rows: [(&str, Differ, _, u32, Option<u64>); 8] = [
                (
                    "the first attach refuses",
                    |steps| steps.refused = Some(0),
                    Err(REFUSED_ATTACH.to_owned()),
                    1,
                    None,
                ),
                (
                    "the attach behind the shape change refuses",
                    |steps| steps.refused = Some(1),
                    Err(REFUSED_ATTACH.to_owned()),
                    1,
                    None,
                ),
                (
                    "the second attach names another device",
                    |steps| steps.renumbered = Some(2),
                    Ok(Err(format!(
                        "identity: the second attach named {:?} where the first named {:?}",
                        Some((serial.clone(), 2)),
                        Some((serial.clone(), 1))
                    ))),
                    1,
                    None,
                ),
                (
                    "the last attach's controller reads a fatal status",
                    |steps| steps.fatal = Some(1),
                    Ok(Err(
                        "controller: not ready, or it reports a fatal status".to_owned()
                    )),
                    1,
                    None,
                ),
                (
                    "the last attach's registration fails its verification",
                    |steps| steps.mistranslated = Some(1),
                    Ok(Err(
                        "verify: RegistrationError { step: Verify, code: None, page: Some(0), retained: false }"
                            .to_owned(),
                    )),
                    1,
                    None,
                ),
                (
                    "the last attach's driver refuses the reservation enable",
                    |steps| steps.unpaired = Some(1),
                    Ok(Err(
                        "reservation DMA: SubmitRefusal { reason: NotVerified, code: None }"
                            .to_owned(),
                    )),
                    1,
                    None,
                ),
                (
                    "both attaches stand",
                    |_| {},
                    Ok(Ok(Some(SoakFailure::NeverServing))),
                    2,
                    Some((1 << 32) | 4),
                ),
                (
                    "the second attach's queue refuses the shape",
                    |steps| steps.grants[1] = (16, 131_072),
                    Ok(Err(format!(
                        "attach shape: the driver's effective queue takes 12 commands, fewer than the shape's 24; \
                         Table(DepthExceedsDevice {{ depth: 24, queue_depth: 12 }}) of {shape:?}; {ACT}"
                    ))),
                    3,
                    None,
                ),
            ];
            for (name, differ, expected, attempts, session) in rows {
                let super::bound::Recorded { nvme, .. } =
                    super::bound::recorded(&host, &setup.lock).unwrap();
                let (_, _reach, prepared, _claim) =
                    super::bound::store_prepared(&host, &mut setup.lock, nvme).unwrap();
                let (storage, mut steps) = first_steps(ADDRESS, &[grant, grant]);
                differ(&mut steps);
                let (mut client, mut written) = (None, Vec::new());
                let env = Environment::detached();
                let line = |session, _: &AttachShape| format!("{{\"tenure_session\": {session}}}");
                let outcome = super::bound::attach_and_bump(
                    &env,
                    (EBS, storage, serving_arena()),
                    &mut steps,
                    PATIENT,
                    (serving(), prepared, &mut client, line),
                    &QUICK_BOUND,
                    &mut written,
                )
                .map(|(outcome, _watchdog, arena)| {
                    assert_eq!(release(arena), Ok(()));
                    outcome
                });
                assert_eq!(outcome, expected, "{name}");
                let written = String::from_utf8(written).expect("a receipt of text");
                assert_eq!(
                    written.lines().next().map(str::to_owned),
                    session.map(|session| format!("{{\"tenure_session\": {session}}}")),
                    "{name}: the receipt's first line names the session g * 2^32 + 2E of the persisted bump"
                );
                assert!(!scripted_attached(ADDRESS), "{name}: the driver detached");
                assert_eq!(
                    shard_record(&setup.state).attempts,
                    attempts,
                    "{name}: the persisted attempt counter"
                );
            }
        },
    );
}

/// Where a run over an attached controller stopped: parked behind the park's words, or ended by an unwind that
/// reached its caller, as one ends the process and gives its pages back.
#[derive(Debug, PartialEq, Eq)]
enum Left {
    Parked(String),
    Ended,
}

const RECEIPT: &str = "planted in the receipt's write";

/// A receipt whose write panics.
struct Unwinding;

impl std::io::Write for Unwinding {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        panic!("{RECEIPT}")
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

const BUMP: &str = "planted behind the bump";
const DISCONNECT: &str = "planted in the stop's disconnect";

/// Runs the soak over a scripted controller at `address` on a thread of its own, with a panic planted at
/// `planted`, and holds that the run parks with its controller attached and still able to write the run's pages:
/// the scripted controller ends its writes at its own disable alone. With `held` false the panic leaves
/// [`attach_and_drive`], which no frame holds.
fn parks_behind_a_panic(address: &'static str, planted: &'static str, held: bool) {
    use super::policy::tests::mapped;
    use crate::bind::authority_tests::Setup;
    let (left, leaving) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let parked = left.clone();
        HELD.set(Some(Box::new(move |why: &str| {
            let _ = parked.send((Left::Parked(why.to_owned()), scripted_writes()));
        })));
        let ran = std::panic::catch_unwind(|| {
            let (storage, mut steps) = first_steps(address, &[(QUEUE_ENTRIES, 262_144)]);
            let first = (EBS, storage, serving_arena());
            if !held {
                return drop(attached_with(&mut steps, first, |_| panic!("{planted}")));
            }
            let mut setup = Setup::new();
            let host = setup.host().clone();
            mapped(&setup, DeviceKind::Ebs, (0x1d0f, 0x8061));
            let super::bound::Recorded { nvme, .. } =
                super::bound::recorded(&host, &setup.lock).unwrap();
            let (_, _, prepared, _) =
                super::bound::store_prepared(&host, &mut setup.lock, nvme).unwrap();
            let line = |_, _: &AttachShape| {
                match planted {
                    BUMP => panic!("{BUMP}"),
                    DISCONNECT => crate::storage::device::Scripted::on_disconnect(Box::new(|| {
                        panic!("{DISCONNECT}")
                    })),
                    _ => {}
                }
                String::new()
            };
            let receipt: Box<dyn std::io::Write> = match planted {
                RECEIPT => Box::new(Unwinding),
                _ => Box::new(Vec::new()),
            };
            let mut client = None;
            drop(super::bound::attach_and_bump(
                &Environment::detached(),
                first,
                &mut steps,
                PATIENT,
                (serving(), prepared, &mut client, line),
                &QUICK_BOUND,
                receipt,
            ));
        });
        drop(ran);
        let _ = left.send((Left::Ended, scripted_writes()));
    });
    let (left, writes) = leaving
        .recv_timeout(Duration::from_secs(60))
        .expect("the run parks or ends");
    assert!(
        writes && scripted_attached(address),
        "premise: {planted}: the attached controller can still write"
    );
    assert_eq!(
        left,
        Left::Parked(format!(
            "run: {planted}\nkestrike: the run unwound with its controller's stop unproven"
        )),
        "the run ended while its controller can still write its pages"
    );
}

/// A panic between the attach and the proven stop parks the run. It stands in turn behind the store's bump, in
/// the soak's first write to its receipt, and in the stop's disconnect, ahead of every register read. A run whose
/// unwind reaches its caller ends the process, which gives the run's pages back while the controller still writes
/// them.
#[test]
fn a_run_that_panics_behind_its_attach_parks_while_its_controller_can_still_write() {
    crate::exact_child::run(
        "soak::bound_tests::a_run_that_panics_behind_its_attach_parks_while_its_controller_can_still_write",
        Duration::from_secs(240),
        || {
            parks_behind_a_panic("scripted:soak-unwound-bump", BUMP, true);
            parks_behind_a_panic("scripted:soak-unwound-receipt", RECEIPT, true);
            parks_behind_a_panic("scripted:soak-unwound-stop", DISCONNECT, true);
        },
    );
}

#[test]
#[should_panic(expected = "the run ended while its controller can still write its pages")]
fn negative_control_a_run_that_nothing_holds_ends_while_its_controller_can_still_write() {
    parks_behind_a_panic("scripted:soak-unwound-unheld", BUMP, false);
}

struct SingleReach<'l, 'r> {
    shipped: super::bound::Shipped<'l, 'r, crate::storage::device::Scripted>,
    built: Steps,
}

impl<'l> Attaching<'l, TestPlatform, crate::storage::device::Scripted> for SingleReach<'l, '_> {
    fn register<'a>(
        &mut self,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        self.built.register(env, arena)
    }

    fn attach(
        &mut self,
        registration: &mut ArenaRegistration<'_>,
        config: crate::storage::SpdkConfig,
    ) -> Result<SpdkDisk<'l, crate::storage::device::Scripted>, String> {
        let disk = Attaching::<crate::storage::LinuxPlatform, _>::attach(
            &mut self.shipped,
            registration,
            config,
        )?;
        (0..1 << 16).for_each(|_| scripted_registers(false));
        Ok(disk)
    }

    fn build(
        &mut self,
        shape: &AttachShape,
    ) -> Result<(Storage<TestPlatform>, BufferArena<TestPlatform>), String> {
        self.built.build(shape)
    }

    fn first_shape(&self) -> AttachShape {
        Attaching::<crate::storage::LinuxPlatform, _>::first_shape(&self.shipped)
    }
}

/// A run under `config` of the shipped attach over the scripted controller that `setup` recorded at `bdf`, a
/// device of reach `single`: the run's outcome where its stop succeeded, and its receipt. The soak polls once for
/// each `true` that `held` answers to a flush of the receipt. The loop's bound is zero, so it takes one step.
fn on_single_reach(
    setup: &mut crate::bind::authority_tests::Setup,
    bdf: &'static str,
    single: crate::failover::records::Reach,
    config: SoakConfig,
    held: impl FnMut() -> bool + 'static,
) -> (Result<Result<Option<SoakFailure>, String>, String>, String) {
    let host = setup.host().clone();
    let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
    let (nvme, reach, prepared, claim) =
        super::bound::store_prepared(&host, &mut setup.lock, nvme).unwrap();
    assert_eq!(reach, single, "premise: a store of single reach");
    let claim = claim.expect("premise: the open of a single-reach store takes the claim");
    let mut steps = SingleReach {
        shipped: shipped_under(setup, &nvme, (None, claim)),
        built: Steps {
            kind: nvme.kind,
            ..Steps::new(bdf, &[], &Log::default())
        },
    };
    let built = super::bound::first_build(&mut steps).expect("the first build");
    let (mut client, mut written) = (None, Vec::new());
    let env = Environment::detached();
    let line = |session, _: &AttachShape| format!("{{\"tenure_session\": {session}}}");
    let bound = BoundConfig {
        run: Duration::ZERO,
        ..QUICK_BOUND
    };
    let wide = Bounds::new(3, 1, 1 << 40, 10, 1 << 20, 0).unwrap();
    super::AT_FLUSH.set(Some(Box::new(held)));
    let outcome = super::bound::attach_and_bump(
        &env,
        built,
        &mut steps,
        config,
        (wide, prepared, &mut client, line),
        &bound,
        &mut written,
    )
    .map(|(outcome, _watchdog, arena)| {
        assert_eq!(release(arena), Ok(()));
        outcome
    });
    super::AT_FLUSH.take();
    let written = String::from_utf8(written).expect("a receipt of text");
    (outcome, written)
}

#[test]
fn a_run_on_single_reach_takes_its_store_handle_from_the_bump_to_its_loop_whose_record_read_opens_the_medium()
 {
    crate::exact_child::run(
        "soak::bound_tests::a_run_on_single_reach_takes_its_store_handle_from_the_bump_to_its_loop_whose_record_read_opens_the_medium",
        Duration::from_secs(120),
        || {
            use super::store::tests::shard_record;
            use crate::failover::records::Reach;
            use crate::storage::device::{Live, recorded_attach};
            let rows = [
                (1, "0000:5d:12.0", Reach::Instance),
                (3, "0000:5d:12.1", Reach::Attached),
            ];
            for (row, bdf, single) in rows {
                let mut setup = recorded_attach(row, Live::Recorded, bdf);
                let submits = || calls().iter().filter(|call| **call == Call::Submit).count();
                let ahead = Rc::new(Cell::new(None));
                let (seen, mut polled) = (Rc::clone(&ahead), false);
                let held = move || {
                    // The run line's one poll crosses the gate, which makes the record read due at the loop's step.
                    if !std::mem::replace(&mut polled, true) {
                        return true;
                    }
                    seen.set(seen.get().or_else(|| Some(submits())));
                    false
                };
                let (outcome, written) = on_single_reach(&mut setup, bdf, single, PATIENT, held);
                assert_eq!(
                    outcome,
                    Ok(Ok(Some(SoakFailure::NeverServing))),
                    "{single:?}: the run closes behind its loop's one step, short of serving"
                );
                assert_eq!(
                    ahead.get(),
                    Some(0),
                    "{single:?}: premise: no medium command went ahead of the loop"
                );
                let persisted = shard_record(&setup.state);
                assert_eq!(
                    (persisted.generation.get(), persisted.attempts),
                    (1, 1),
                    "{single:?}: the persisted bump"
                );
                assert_eq!(
                    written.lines().next(),
                    Some("{\"tenure_session\": 4294967298}"),
                    "{single:?}: the receipt's first line names the session g * 2^32 + 2E of generation 1 and E = 1"
                );
                assert!(
                    submits() > 0,
                    "{single:?}: the loop read the shard record through the run's store handle, which opened the \
                     record window for the volume's first medium command"
                );
                assert_eq!(
                    gate_commands(),
                    [0; 3],
                    "{single:?}: a run on single reach sends no reservation command"
                );
                assert!(!scripted_attached(bdf), "{single:?}: the driver detached");
            }
        },
    );
}

#[test]
fn a_clean_run_on_single_reach_and_a_run_that_failed_leave_a_park_no_word_on_a_registration() {
    crate::exact_child::run(
        "soak::bound_tests::a_clean_run_on_single_reach_and_a_run_that_failed_leave_a_park_no_word_on_a_registration",
        Duration::from_secs(120),
        || {
            use crate::failover::records::Reach;
            use crate::storage::device::connect::ahead_of_a_park;
            use crate::storage::device::{Live, recorded_attach, scripted_medium};
            let small = SoakConfig {
                patience: PATIENT.patience,
                ..SMALL_BODIES
            };
            for (row, bdf, single) in [
                (1, "0000:5d:12.2", Reach::Instance),
                (3, "0000:5d:12.3", Reach::Attached),
            ] {
                let mut setup = recorded_attach(row, Live::Recorded, bdf);
                scripted_medium();
                let committed = Rc::new(Cell::new(false));
                let seen = Rc::clone(&committed);
                // The poll that runs this hook goes on to the replay, which takes the volume to serving.
                super::open::AT_COMMIT.set(Some(Box::new(move || seen.set(true))));
                let held = move || !committed.get();
                let (outcome, written) = on_single_reach(&mut setup, bdf, single, small, held);
                assert_eq!(
                    (outcome, ahead_of_a_park(None)),
                    (
                        Ok(Ok(None)),
                        Some(format!(
                            "kestrike-soak: the soak recorded no failure ahead of this park\n{PARK_ACT}"
                        ))
                    ),
                    "{single:?}: (the outcome, the lines ahead of the stop): {written}"
                );
            }
            assert_eq!(
                (silent_gate_outcome(PATIENT), ahead_of_a_park(None)),
                (
                    Ok(Some(SoakFailure::NeverServing)),
                    Some(format!(
                        "kestrike-soak: NeverServing\n\
                         kestrike-soak: cause: the serving authority never reached Serving, so the volume admitted no fill and no read\n\
                         {PARK_ACT}"
                    ))
                ),
                "a run that failed on a shared reach"
            );
        },
    );
}

#[test]
fn a_bump_that_fails_behind_the_attach_ends_the_run_behind_the_proven_stop_with_no_device_command()
{
    const ADDRESS: &str = "scripted:soak-failed-bump";
    const FAILED: &str = "soak store: the scripted bump fails";
    let (storage, mut steps) = first_steps(ADDRESS, &[(QUEUE_ENTRIES, 262_144)]);
    steps.watched = true;
    let outcome = attached_with(&mut steps, (EBS, storage, serving_arena()), |_| {
        Err(FAILED.to_owned())
    });
    assert_eq!(
        outcome,
        Ok(Err(FAILED.to_owned())),
        "the controller stopped, so the run hands the bump's error back as its outcome"
    );
    assert_eq!(
        steps.seen.get(),
        Some((0, true)),
        "no storage mapping is unmapped before the attached controller proved its stop"
    );
    assert_eq!(
        steps.requests,
        [16],
        "the one attach stood ahead of the bump"
    );
    assert!(
        !scripted_device_commanded(),
        "the driver took no command ahead of the failed bump"
    );
    assert_unmapped_in_reverse(&steps.first);
    assert!(!scripted_attached(ADDRESS));
}

fn closed_by(signal: libc::c_int, name: &str, at: Option<Duration>) {
    use std::os::fd::AsFd;
    const RUN: Duration = Duration::from_secs(60);
    terminal_defaults();
    let dir = state(&format!("closed-by-{name}"));
    let log = dir.join("standard-error");
    let file = fs::File::create(&log).unwrap();
    let mut storage = heap_storage_on(512 << 10, 64 << 10);
    let mut receipt = Vec::new();
    let ran = crate::exact_child::on_standard_error(file.as_fd(), || {
        let serving = super::bound::announced(Serving::installed(), RUN);
        let began = std::time::Instant::now();
        let sender = at.map(|at| {
            std::thread::spawn(move || {
                std::thread::sleep(at);
                // SAFETY: `getpid` names the calling process, and `kill` takes both arguments by value.
                assert_eq!(unsafe { libc::kill(libc::getpid(), signal) }, 0);
            })
        });
        if sender.is_none() {
            // SAFETY: the guard installed a handler for `signal`.
            assert_eq!(unsafe { libc::raise(signal) }, 0);
        }
        let failure = sim_run_for(&storage, &mut receipt, RUN);
        let took = began.elapsed();
        if let Some(sender) = sender {
            sender.join().expect("the sender sent its signal");
        }
        drop(serving);
        (failure, took)
    });
    let (failure, took) = ran.expect("the run returns");
    assert_eq!(failure, Some(SoakFailure::Interrupted), "{name}");
    assert!(
        took >= at.unwrap_or_default() && took < RUN / 2,
        "{name}: the run closed at its signal, {took:?} in"
    );
    assert_eq!(drain(&mut storage), Ok(()), "{name}");
    assert_eq!(storage.phase(), Phase::Drained, "{name}");
    let printed = fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = printed.lines().collect();
    let notice = format!("soak: close requested by {name} after ");
    assert!(
        matches!(lines[..], [banner, close]
            if banner == "owner serving until 60s or SIGTERM, SIGINT, SIGHUP" && close.starts_with(&notice)),
        "{name}: {printed}"
    );
    let receipt = String::from_utf8(receipt).unwrap();
    let lifecycle = receipt.lines().last().unwrap_or_default();
    assert!(
        lifecycle.contains("\"lifecycle\": \"drained\"")
            && lifecycle.contains("\"failure\": \"Some(Interrupted)\""),
        "{name}: {lifecycle}"
    );
    fs::remove_file(&log).unwrap();
    remove(&dir);
}

const INSIDE: Option<Duration> = Some(Duration::from_millis(750));

#[test]
fn a_sigint_750_ms_into_a_run_closes_it_interrupted_and_drained_behind_a_notice_that_names_it() {
    crate::exact_child::run(
        "soak::bound_tests::a_sigint_750_ms_into_a_run_closes_it_interrupted_and_drained_behind_a_notice_that_names_it",
        Duration::from_secs(120),
        || closed_by(libc::SIGINT, "SIGINT", INSIDE),
    );
}

#[test]
fn a_sighup_750_ms_into_a_run_closes_it_interrupted_and_drained_behind_a_notice_that_names_it() {
    crate::exact_child::run(
        "soak::bound_tests::a_sighup_750_ms_into_a_run_closes_it_interrupted_and_drained_behind_a_notice_that_names_it",
        Duration::from_secs(120),
        || closed_by(libc::SIGHUP, "SIGHUP", INSIDE),
    );
}

#[test]
fn a_sigterm_750_ms_into_a_run_closes_it_interrupted_and_drained_behind_a_notice_that_names_it() {
    crate::exact_child::run(
        "soak::bound_tests::a_sigterm_750_ms_into_a_run_closes_it_interrupted_and_drained_behind_a_notice_that_names_it",
        Duration::from_secs(120),
        || closed_by(libc::SIGTERM, "SIGTERM", INSIDE),
    );
}

#[test]
fn a_sigint_ahead_of_the_first_step_closes_the_run_interrupted_and_drained() {
    crate::exact_child::run(
        "soak::bound_tests::a_sigint_ahead_of_the_first_step_closes_the_run_interrupted_and_drained",
        Duration::from_secs(120),
        || closed_by(libc::SIGINT, "SIGINT", None),
    );
}

#[test]
fn a_sighup_ahead_of_the_first_step_closes_the_run_interrupted_and_drained() {
    crate::exact_child::run(
        "soak::bound_tests::a_sighup_ahead_of_the_first_step_closes_the_run_interrupted_and_drained",
        Duration::from_secs(120),
        || closed_by(libc::SIGHUP, "SIGHUP", None),
    );
}

#[test]
fn a_parked_run_keeps_its_controller_through_sigint_sighup_and_sigquit_and_through_its_guard_s_drop()
 {
    crate::exact_child::run(
        "soak::bound_tests::a_parked_run_keeps_its_controller_through_sigint_sighup_and_sigquit_and_through_its_guard_s_drop",
        Duration::from_secs(120),
        || {
            terminal_defaults();
            let serving = super::bound::announced(Serving::installed(), Duration::from_secs(600));
            let (parked, park) = std::sync::mpsc::channel();
            let run = std::thread::spawn(move || {
                HELD.set(Some(Box::new(move |why: &str| {
                    let _ = parked.send(why.to_owned());
                })));
                silent_gate_outcome(IMPATIENT)
            });
            assert_eq!(
                park.recv_timeout(Duration::from_secs(60)).as_deref(),
                Ok("the volume's stop stayed unproven"),
                "the run parks at its volume's close"
            );
            let sent = |signal: libc::c_int| {
                assert_eq!(
                    signal_state(signal),
                    (libc::SIG_IGN, false),
                    "the park set signal {signal} ignored, and this thread leaves it unblocked"
                );
                // SAFETY: `getpid` names the calling process, and `kill` takes both arguments by value.
                assert_eq!(unsafe { libc::kill(libc::getpid(), signal) }, 0);
                std::thread::sleep(Duration::from_millis(200));
                assert!(!run.is_finished(), "the run ended instead of parking");
                assert!(
                    scripted_attached(GATE_ADDRESS),
                    "the parked run keeps its controller attached"
                );
            };
            for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
                sent(signal);
            }
            assert!(
                !crate::net::serving::Serving::requested(),
                "an ignored signal requests no close"
            );
            drop(serving);
            for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
                sent(signal);
            }
        },
    );
}

#[test]
fn a_run_s_park_ignores_sigint_sighup_and_sigquit_while_its_lines_wait_on_a_full_pipe() {
    crate::exact_child::run(
        "soak::bound_tests::a_run_s_park_ignores_sigint_sighup_and_sigquit_while_its_lines_wait_on_a_full_pipe",
        Duration::from_secs(120),
        || {
            const TERMINAL: [libc::c_int; 3] = [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT];
            terminal_defaults();
            let (saved, reader, mut writer) = piped_standard_error();
            filled(&mut writer, 0);
            let (parked, park) = std::sync::mpsc::channel();
            let run = std::thread::spawn(move || {
                HELD.set(Some(Box::new(move |why: &str| {
                    let _ = parked.send(why.to_owned());
                })));
                silent_gate_outcome(IMPATIENT)
            });
            let began = std::time::Instant::now();
            let ignored = loop {
                if TERMINAL
                    .iter()
                    .all(|signal| signal_state(*signal).0 == libc::SIG_IGN)
                {
                    break true;
                }
                if began.elapsed() >= Duration::from_secs(15) {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(5));
            };
            for signal in TERMINAL.into_iter().filter(|_| ignored) {
                // SAFETY: `getpid()` targets the test process, and the loop above confirmed `SIG_IGN` for every
                // signal in `TERMINAL`.
                assert_eq!(unsafe { libc::kill(libc::getpid(), signal) }, 0);
                std::thread::sleep(Duration::from_millis(200));
            }
            let waiting = park.try_recv();
            let (ended, attached) = (run.is_finished(), scripted_attached(GATE_ADDRESS));
            let held = drained(saved, reader, writer);
            assert!(
                ignored,
                "the run's park sets the three signals ignored ahead of its lines, which wait 30 s on the full \
                 pipe"
            );
            assert_eq!(
                waiting,
                Err(std::sync::mpsc::TryRecvError::Empty),
                "premise: the run still waited inside the write of its park's lines"
            );
            assert!(!ended, "the run ended instead of parking");
            assert!(attached, "the parked run keeps its controller attached");
            assert!(
                held.ends_with(format!("{PARK_ACT}\n").as_bytes()),
                "the park's lines reach the pipe once it drains: {}",
                String::from_utf8_lossy(&held[held.len().saturating_sub(400)..])
            );
        },
    );
}

#[test]
fn a_close_request_that_stands_ahead_of_an_attach_ends_the_run_by_the_signal_s_name_with_that_attach_unmade()
 {
    crate::exact_child::run(
        "soak::bound_tests::a_close_request_that_stands_ahead_of_an_attach_ends_the_run_by_the_signal_s_name_with_that_attach_unmade",
        Duration::from_secs(120),
        || {
            const FIRST: &str = "scripted:soak-asked-ahead-of-the-first";
            const SECOND: &str = "scripted:soak-asked-ahead-of-the-second";
            terminal_defaults();
            let grant = (QUEUE_ENTRIES, 131_072);

            let serving = super::bound::announced(Serving::installed(), Duration::from_secs(600));
            let (storage, mut steps) = first_steps(FIRST, &[grant, grant]);
            // SAFETY: the guard installed the process-wide SIGINT handler and unblocked SIGINT on the calling
            // thread, which `raise` targets.
            assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
            assert_eq!(
                attached_over(&mut steps, storage),
                Err("SIGINT: the soak run stopped ahead of an attach".to_owned())
            );
            assert!(steps.requests.is_empty(), "{:?}", steps.requests);
            assert!(!scripted_attached(FIRST), "no controller attached");
            drop(serving);

            let serving = super::bound::announced(Serving::installed(), Duration::from_secs(600));
            let (storage, mut steps) = first_steps(SECOND, &[grant, grant]);
            steps.asks = Some(libc::SIGHUP);
            assert_eq!(
                attached_over(&mut steps, storage),
                Err("SIGHUP: the soak run stopped ahead of an attach".to_owned())
            );
            assert_eq!(steps.requests, [16], "the second attach is not made");
            assert_unmapped_in_reverse(&steps.first);
            assert!(
                !scripted_attached(SECOND),
                "the first controller stopped and detached"
            );
            assert!(!scripted_device_commanded(), "no driver took a command");
            drop(serving);
        },
    );
}

#[test]
fn a_soak_run_under_no_iommu_is_refused_ahead_of_its_environment_where_the_kernel_may_move_a_page()
{
    use crate::native::{DmaObserved, OpenRoad, OpenRoads};
    let area = OpenRoad::ContiguousMemory { bytes: 128 << 20 };
    let open = DmaObserved {
        guest_iommu: Some(false),
        vfio_no_iommu: Some(true),
        movable: Some(OpenRoads(area, Some(OpenRoad::SoftOffline))),
    };
    let line = "registration: Frames: no IOMMU pins a huge page here, and the kernel may move one that a device addresses: CmaTotal: 131072 kB: take numa_cma= off the kernel's command line, add cma=0 there and boot the host; and vm.enable_soft_offline = 1: set vm.enable_soft_offline=0";
    assert_eq!(super::bound::frames_held(open, true), Err(line.to_owned()));
    assert_eq!(super::bound::frames_held(open, false), Ok(()));
    let held = DmaObserved {
        movable: None,
        ..open
    };
    assert_eq!(super::bound::frames_held(held, true), Ok(()));
}

#[path = "marked_tests.rs"]
pub(super) mod marked_tests;
