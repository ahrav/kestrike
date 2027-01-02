use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::super::identify_tests::SERIAL;
use super::attach_tests::{CONFIG, bind_driver, script_controller};
use super::connect::{
    ConnectError, HELD, SCRIPTED_PARK, Unready, WAIT, connect_fresh, connect_restart, hold,
    hold_once, or_hold, stop, stop_table,
};
use super::disk::{BETWEEN_RESTART_READS, SpdkAttachError, SpdkConfig, SpdkDisk};
use super::disk_tests::{Call, SCRIPT, Scripted, calls, ready_masks};
use crate::bind::authority_tests::{Placement, Setup, owner_records, owner_setup_observing};
use crate::bind::tool_tests::refuse;
use crate::bind::{Mappings, Metadata, NvmeBinding};
use crate::exact_child::{self, ExactChild};
use crate::failover::admission::AdmissionError;
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::fresh::Refusals;
use crate::failover::fresh::tests::{
    fresh_of, holder, local_record, plane, shard_record, store, volume_record,
};
use crate::failover::restart::LocalSource;
use crate::failover::restart::tests::shard_now;
use crate::host::HostGate;
use crate::host::fencer::{Fencer, Release};
use crate::native::{ArenaRegistration, Environment, registration_tests};
use crate::storage::IO_UNIT;
use crate::storage::gate_fixture::{Ticking, encode_report, limits};
use crate::storage::store_tests::{client, shard};

/// The park case fails when a connect has not attached its address after this long.
const ATTACHED_WITHIN: Duration = Duration::from_secs(60);

/// The park case waits `PARKED_FOR` after attachment before checking whether the connects returned.
const PARKED_FOR: Duration = Duration::from_secs(1);

/// Each child has at most this long to finish.
const DEADLINE: Duration = Duration::from_secs(120);

/// Whether the thread whose `stat` this is sleeps: the state, the field behind the closing parenthesis of its
/// name, reads `S`. The read goes into an array on the stack and asks the allocator for nothing.
fn sleeps(stat: &std::fs::File) -> bool {
    use std::os::unix::fs::FileExt;

    let mut text = [0_u8; 512];
    let read = stat.read_at(&mut text, 0).expect("the stat reads");
    let name_ends = text[..read].iter().rposition(|byte| *byte == b')');
    name_ends.and_then(|at| text.get(at + 2)) == Some(&b'S')
}

/// Returns once the process's leader, the harness's own thread in a child of one case, reads as asleep. The
/// harness allocates where it begins its wait for the case and not behind it, so a case that refuses memory to
/// every thread begins behind this. The reading is a sample of the leader's state and no handshake: a leader
/// that slept ahead of its wait, as at a lock, reads the same, and where it allocates behind the sample the
/// refusal ends the child, which fails the case and passes none.
fn leader_sleeps() {
    let leader = std::fs::File::open("/proc/self/stat").expect("the process's stat");
    while !sleeps(&leader) {
        std::thread::yield_now();
    }
}

/// The supervising test owns this directory and removes it on drop. It holds the child's fixtures, which a parked
/// thread or a child killed at its deadline leaves on disk. This `Scratch` stays apart from the tools crate's
/// checked helper: that helper is test-build code of the tools crate, and this crate has no dependency edge to it.
struct Scratch(PathBuf);

impl Scratch {
    /// The directory sits under the home directory, since an authority directory refuses an ancestor that another
    /// user can write. `prepare_state_dir` creates each missing parent with mode `0o700`, and
    /// [`own_dir`](crate::scratch::own_dir) creates the directory itself with mode `0o700` under a name no other
    /// process holds; under any umask that keeps the owner bits, both stay private to the owner.
    fn new() -> Self {
        let scratches = std::env::var_os("HOME")
            .map_or_else(|| std::env::current_dir().unwrap(), PathBuf::from)
            .join(".tmp/kestrike-connect-tests");
        let owner = std::fs::metadata("/proc/self").unwrap().uid();
        crate::bind::prepare_state_dir(&scratches, owner).unwrap();
        let root = crate::scratch::own_dir(&scratches, "scratch", 0o700);
        crate::bind::prepare_state_dir(&root, owner).unwrap();
        Self(root)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs `body` as the case `name` of this module in a child process of its own. A connect whose refused attach keeps
/// its controller, and a stop that stays unproven, park their thread for good, so a parked case fails at its child's
/// deadline while the other cases of the run report their results.
///
/// The child's `HOME` and `TMPDIR` name the parent's [`Scratch`], so the child creates its fixture trees and
/// authority directories there.
fn in_child(name: &str, body: fn()) {
    isolated(
        &format!("storage::device::spdk::connect_tests::{name}"),
        body,
    );
}

/// `id` must match the test's full libtest name.
pub(crate) fn isolated(id: &str, body: fn()) {
    if exact_child::is_child(id) {
        return exact_child::run(id, DEADLINE, body);
    }
    assert_eq!(
        std::thread::current().name(),
        Some(id),
        "the test on this thread declares another ID"
    );
    let scratch = Scratch::new();
    let root = scratch.0.as_os_str();
    let outcome = ExactChild::spawn(id, &[("HOME", root), ("TMPDIR", root)])
        .unwrap_or_else(|error| panic!("spawn {id}: {error}"))
        .finish(Instant::now() + DEADLINE);
    assert!(
        exact_child::credited(id, &outcome),
        "{id} in a fresh child: {outcome:?}"
    );
}

/// Under umask `0o002`, [`Scratch`] keeps its group and other write bits clear, so `prepare_state_dir` accepts a
/// state directory beneath it.
#[test]
fn a_scratch_made_under_a_group_writable_umask_admits_a_state_directory_beneath_it() {
    exact_child::run(
        "storage::device::spdk::connect_tests::a_scratch_made_under_a_group_writable_umask_admits_a_state_directory_beneath_it",
        DEADLINE,
        || {
            // SAFETY: A dedicated child process isolates the process-wide `umask` change from other tests.
            unsafe { libc::umask(0o002) };
            let scratch = Scratch::new();
            let meta = std::fs::metadata(&scratch.0).unwrap();
            let state = scratch.0.join(".tmp/kestrike-authority-tests/case");
            let prepared = crate::bind::prepare_state_dir(&state, meta.uid());
            assert!(prepared.is_ok(), "{prepared:?}");
            assert_eq!(
                meta.mode() & 0o022,
                0,
                "the scratch mode is {:o}",
                meta.mode() & 0o777
            );
        },
    );
}

/// Whether `line` holds log text of the native layers beneath the real driver's connect options: the environment
/// layer prefixes each of its lines `EAL: `, and the driver names its source file, `nvme.c:`.
fn native_text(line: &str) -> bool {
    line.contains("EAL: ") || line.contains("nvme.c:")
}

/// The two cases of the reservation tests that call the real driver's connect options keep the native log text off
/// the stream of test outcomes. The suite's runner gives the test program one file as both of its streams, so text
/// that a case writes to standard error in the test process can land inside another case's outcome line. Each case
/// starts here as the runner starts it, by its exact ID with both streams on one file and no `--nocapture`: that
/// file holds the case's whole outcome line and no native text. The same ID then runs as an exact child, whose
/// standard error holds the native text: the driver still writes it, into a pipe that the supervising case holds.
/// Each reading is taken once its process has ended, so no interleaving of the two streams decides it.
#[test]
fn the_cases_of_the_real_connect_options_keep_their_native_log_text_off_the_outcome_stream() {
    for case in [
        "connect_options_replace_the_process_default_with_the_persisted_exhid",
        "durable_assignment_pair_reaches_register_and_wrong_keys_issue_zero_commands",
    ] {
        let id = format!("storage::device::spdk::reservation_tests::{case}");
        let scratch = Scratch::new();
        let streams = scratch.0.join("streams");
        let sink = std::fs::File::create(&streams).unwrap();
        let quiet = crate::bind::fixture::spawn_quiet();
        let mut program = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &id])
            .stdin(std::process::Stdio::null())
            .stdout(sink.try_clone().unwrap())
            .stderr(sink)
            .spawn()
            .unwrap_or_else(|error| panic!("start {id}: {error}"));
        drop(quiet);
        // The started program supervises a child of its own under `DEADLINE`.
        let until = Instant::now() + 2 * DEADLINE;
        let status = loop {
            if let Some(status) = program.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= until {
                program.kill().unwrap();
                program.wait().unwrap();
                panic!("{id} on one file outlasted its deadline");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let text = std::fs::read_to_string(&streams).unwrap();
        assert!(status.success(), "{id} on one file: {status}\n{text}");
        let outcome = format!("test {id} ... ok");
        assert!(
            text.lines().any(|line| line == outcome),
            "the one file holds the whole outcome line of {id}:\n{text}"
        );
        let native: Vec<_> = text.lines().filter(|line| native_text(line)).collect();
        assert!(
            native.is_empty(),
            "the one file of {id} holds native log text: {native:#?}"
        );
        let root = scratch.0.as_os_str();
        let (ended, errors) = ExactChild::spawn(&id, &[("HOME", root), ("TMPDIR", root)])
            .unwrap_or_else(|error| panic!("spawn {id}: {error}"))
            .finish_observed(Instant::now() + DEADLINE);
        assert!(
            exact_child::credited(&id, &ended),
            "{id} in a fresh child: {ended:?}"
        );
        assert!(
            errors.iter().any(|line| native_text(line)),
            "the child of {id} writes the native log text to its standard error: {errors:#?}"
        );
    }
}

/// The fresh path connects only after its acknowledged bump, over the record it persisted under the shared lock.
#[test]
fn a_fresh_acquisition_connects_after_its_bump_over_one_shared_owner_lock() {
    in_child(
        "a_fresh_acquisition_connects_after_its_bump_over_one_shared_owner_lock",
        fresh_acquisition,
    );
}

fn fresh_acquisition() {
    let bdf = "0000:ab:1c.0";
    let setup = bound(bdf);
    SCRIPT.with_borrow_mut(|script| script.namespace_data.as_mut().unwrap().nawupf = 7);
    let authority = setup.state.join("authority");
    std::fs::remove_file(&authority).unwrap();
    let host = setup.host().clone();
    let store = store(shard_record(0), volume_record());
    let (env, arena) = (
        Environment::detached(),
        crate::storage::gate_fixture::arena(),
    );
    let mut registration = registration_tests::registered(&env, &arena);
    let clock = Ticking::default();
    let mut records = owner_records(&setup);
    let observed = store.clone();
    let (lock, connect_host, registration_ref) = (&setup.lock, &host, &mut registration);
    let persisted = std::cell::Cell::new(None);
    let mut fencer = Fencer::new(
        &HostGate::qualified(),
        || {
            assert_eq!(
                shard_now(&observed).attempts,
                1,
                "the connect follows the acknowledged bump"
            );
            assert!(
                authority.exists(),
                "the fresh path persisted the local record before the connect"
            );
            let own = lock.local().unwrap().pair();
            script_holder(own);
            persisted.set(Some(own));
            let connected = connect_fresh::<Scripted>(
                connect_host,
                lock,
                &Placement,
                registration_ref,
                CONFIG,
                limits(),
            );
            assert!(
                connected
                    .as_ref()
                    .is_ok_and(|(disk, _)| disk.medium_withheld()),
                "the fresh attach withholds medium commands until a gate pass"
            );
            connected
        },
        limits(),
        &arena,
        &clock,
    );
    let activated = fresh_of(shard(), holder())
        .run(
            &mut client(&store),
            &mut plane(),
            &mut records,
            &mut fencer,
            &mut Refusals::default(),
        )
        .unwrap();
    assert_eq!(activated.session().target().attempts, 1);
    assert_eq!(shard_now(&store).attempts, 1);
    assert!(activated.fencing().coverage().is_some());
    let own = persisted.get().expect("the connect ran");
    assert_eq!(own.key, local_record().pair().key);
    SCRIPT.with_borrow(|script| {
        assert_eq!(
            script.connected,
            Some((own.exhid.bytes(), bdf.to_owned())),
            "the connect names the persisted host ID and the recorded address"
        );
        let sectors = u64::try_from(IO_UNIT / 512).unwrap();
        assert_eq!(
            script.media.keys().copied().collect::<Vec<_>>(),
            (crate::storage::activation::UNIT * sectors
                ..(crate::storage::activation::UNIT + 1) * sectors)
                .collect::<Vec<_>>(),
            "the activation record's write covers its unit and nothing else"
        );
    });
    assert_eq!(
        reservation_calls(),
        [(Call::Register, 0), (Call::Acquire, 0), (Call::Report, 0)]
    );
    let Release::Driver(disk) = fencer.release() else {
        panic!("the activated sequence left nothing outstanding");
    };
    assert!(
        !disk.medium_withheld(),
        "the fresh fencer's gate pass admitted the activation-unit commands"
    );
    assert!(stop(disk, registration, Duration::from_secs(5)).is_ok());
    assert!(!super::disk::attached().contains(bdf));
}

/// The scripted controller's next register read reports CC.EN and CSTS.RDY set, so a connect over the setup
/// observes a ready controller.
pub(super) fn bound(bdf: &str) -> Setup {
    bound_observing(bdf, Some(false))
}

fn bound_observing(bdf: &str, delete_on_termination: Option<bool>) -> Setup {
    bound_as(bdf, delete_on_termination, None)
}

pub(super) fn bound_as(
    bdf: &str,
    delete_on_termination: Option<bool>,
    identity: Option<(crate::bind::DeviceKind, (u16, u16))>,
) -> Setup {
    SCRIPT.take();
    let setup = owner_setup_observing(delete_on_termination);
    let mut mappings = setup.lock.mappings().unwrap();
    let nvme = mappings.nvme.as_mut().unwrap();
    (nvme.bdf, nvme.sector_size, nvme.capacity) = (bdf.into(), 512, 1 << 30);
    if let Some(identity) = identity {
        (nvme.kind, nvme.pci) = identity;
    }
    mappings.write(&setup.state.join("mappings")).unwrap();
    bind_driver(setup.host(), bdf, crate::bind::VFIO);
    script_controller(SERIAL, 9);
    script_holder(local_record().pair());
    SCRIPT.with_borrow_mut(|script| {
        script.medium = true;
        script.registers.push_back(ready_masks());
    });
    setup
}

fn script_disabled_controller() {
    SCRIPT.with_borrow_mut(|script| script.registers.clear());
}

pub(super) fn script_holder(own: Pair) {
    SCRIPT.with_borrow_mut(|script| {
        script.feature_host_id = own.exhid.bytes();
        script.report_bytes = encode_report(
            2,
            &[Registrant {
                cntlid: 1,
                holder: true,
                pair: own,
            }],
        );
    });
}

pub(super) fn reservation_calls() -> Vec<(Call, u32)> {
    SCRIPT.with_borrow(|script| {
        script
            .reservation_calls
            .iter()
            .map(|&(call, action, ..)| (call, action))
            .collect()
    })
}

/// A readiness failure after the attach hands the attached driver back for the proven stop.
#[test]
fn a_readiness_failure_returns_the_attached_driver_for_its_stop() {
    in_child(
        "a_readiness_failure_returns_the_attached_driver_for_its_stop",
        || {
            for (bdf, disabled) in [("0000:ab:1d.0", false), ("0000:ab:11.0", true)] {
                readiness_failure(bdf, disabled);
            }
        },
    );
}

fn readiness_failure(bdf: &str, disabled: bool) {
    let setup = bound(bdf);
    let host = setup.host().clone();
    let store = store(shard_record(0), volume_record());
    let (env, arena) = (
        Environment::detached(),
        crate::storage::gate_fixture::arena(),
    );
    let mut registration = if disabled {
        script_disabled_controller();
        registration_tests::registered(&env, &arena)
    } else {
        registration_tests::ready(&env, &arena)
    };
    let clock = Ticking::default();
    let mut records = owner_records(&setup);
    let (lock, connect_host, registration_ref) = (&setup.lock, &host, &mut registration);
    let mut fencer = Fencer::new(
        &HostGate::qualified(),
        move || {
            let connected = connect_fresh::<Scripted>(
                connect_host,
                lock,
                &Placement,
                registration_ref,
                CONFIG,
                limits(),
            );
            assert!(
                match &connected {
                    Err(ConnectError::Controller(_)) => disabled,
                    Err(ConnectError::Unready(_, Unready::Map(_))) => !disabled,
                    _ => false,
                },
                "{connected:?}"
            );
            connected
        },
        limits(),
        &arena,
        &clock,
    );
    let refused = fresh_of(shard(), holder())
        .run(
            &mut client(&store),
            &mut plane(),
            &mut records,
            &mut fencer,
            &mut Refusals::default(),
        )
        .unwrap_err();
    assert_eq!(
        refused.check,
        crate::failover::fresh::Check::HostId(crate::failover::restart::Failed(None)),
        "{bdf}"
    );
    assert!(refused.flip.is_some(), "{bdf}");
    assert!(reservation_calls().is_empty(), "{bdf}");
    let Release::Driver(disk) = fencer.release() else {
        panic!("{bdf}: an unready connect hands its driver back");
    };
    assert!(stop(disk, registration, Duration::from_secs(5)).is_ok());
    assert!(!super::disk::attached().contains(bdf));
}

/// One standing fresh connect over a registered, unmapped registration, with `fault` run over the script behind
/// the fixture's own: whether it ended as `ConnectError::Controller`, the reservation commands it submitted, and
/// the count of reads of the library's failure flag ahead of its readiness sample's read of the registers. The
/// driver the connect returned or handed back is stopped.
fn sampled(bdf: &str, fault: impl FnOnce()) -> (bool, Vec<(Call, u32)>, usize) {
    let setup = bound(bdf);
    let (env, arena) = (
        Environment::detached(),
        crate::storage::gate_fixture::arena(),
    );
    let mut registration = registration_tests::registered(&env, &arena);
    fault();
    let connected = connect_fresh::<Scripted>(
        setup.host(),
        &setup.lock,
        &Placement,
        &mut registration,
        CONFIG,
        limits(),
    );
    let log = super::disk_tests::calls();
    let sample = (log.iter().position(|call| *call == Call::Registers))
        .unwrap_or_else(|| panic!("{bdf}: the connect read no registers: {connected:?}"));
    let ahead = (log[..sample].iter())
        .filter(|call| **call == Call::Failed)
        .count();
    let submitted = reservation_calls();
    let (controller, disk) = match connected {
        Ok((disk, _)) => (false, disk),
        Err(ConnectError::Controller(disk)) => (true, *disk),
        Err(ConnectError::Unready(disk, _)) => (false, *disk),
        Err(ConnectError::Attach(refused)) => panic!("{bdf}: the attach refused: {refused:?}"),
    };
    assert!(stop(disk, registration, Duration::from_secs(5)).is_ok());
    (controller, submitted, ahead)
}

/// The standing connect's readiness sample is the one the install on a withheld attachment takes: beside CC.EN
/// and CSTS.RDY it reads CSTS.CFS and the library's failure flag. With enable and ready read set, a fatal status
/// and a set failure flag each end the connect as `Controller`, with the attached driver handed back and no
/// reservation command submitted; a sample that read enable and ready alone would take either controller and go
/// on to its first reservation command. The failure flag reads set at the sample alone: its reads ahead of the
/// sample, which a connect on a healthy controller counts, read clear. The healthy connect is the control: it
/// does not end as `Controller`.
#[test]
fn a_fatal_status_or_a_set_failure_flag_at_the_readiness_sample_ends_the_connect_as_controller() {
    in_child(
        "a_fatal_status_or_a_set_failure_flag_at_the_readiness_sample_ends_the_connect_as_controller",
        || {
            const CSTS_CFS: u32 = 1 << 1;
            let (controller, _, ahead) = sampled("0000:ab:12.0", || {});
            assert!(!controller, "a healthy controller passes the sample");
            let fatal = || {
                let (en, rdy) = ready_masks();
                SCRIPT.with_borrow_mut(|script| {
                    script.registers.clear();
                    script.registers.push_back((en, rdy | CSTS_CFS));
                });
            };
            let flagged = move || {
                SCRIPT.with_borrow_mut(|script| {
                    script.failed.extend(std::iter::repeat_n(false, ahead));
                    script.failed.push_back(true);
                });
            };
            let rows: [(&str, &str, &dyn Fn()); 2] = [
                ("0000:ab:13.0", "a fatal status", &fatal),
                ("0000:ab:14.0", "a set failure flag", &flagged),
            ];
            for (bdf, what, fault) in rows {
                let (controller, submitted, read) = sampled(bdf, fault);
                assert!(controller, "{what}: the connect ends as Controller");
                assert_eq!(submitted, [], "{what}: no reservation command");
                assert_eq!(read, ahead, "{what}: the flag's reads ahead of the sample");
            }
        },
    );
}

/// A restart through `connect_restart` reaches the fencing boundary, and a readiness failure holds with no flip.
#[test]
fn a_restart_connects_through_connect_restart_and_reaches_the_fencing_boundary() {
    in_child(
        "a_restart_connects_through_connect_restart_and_reaches_the_fencing_boundary",
        restart_connect,
    );
}

fn restart_connect() {
    use crate::failover::restart::tests as restart_tests;
    use crate::failover::restart::{Check, Failed};
    use crate::host::inputs::restart;
    for (bdf, mapped, disabled) in [
        ("0000:ab:1a.0", false, false),
        ("0000:ab:1e.0", true, false),
        ("0000:ab:12.0", false, true),
    ] {
        let unready = mapped || disabled;
        let setup = bound(bdf);
        if disabled {
            script_disabled_controller();
        }
        let host = setup.host().clone();
        let local = setup.lock.local().unwrap();
        let (records, inputs) = restart_records(&local);
        let (env, arena) = (
            Environment::detached(),
            crate::storage::gate_fixture::arena(),
        );
        let mut registration = if mapped {
            registration_tests::ready(&env, &arena)
        } else {
            registration_tests::registered(&env, &arena)
        };
        let clock = Ticking::default();
        let (lock, connect_host, registration_ref) = (&setup.lock, &host, &mut registration);
        let mut fencer = Fencer::new(
            &HostGate::qualified(),
            move || {
                let connected = connect_restart::<Scripted>(
                    connect_host,
                    lock,
                    registration_ref,
                    CONFIG,
                    local,
                    limits(),
                );
                let disk = match &connected {
                    Ok((disk, _)) => disk,
                    Err(ConnectError::Controller(disk)) => {
                        assert!(
                            disabled,
                            "{bdf}: a ready controller refused its observation"
                        );
                        &**disk
                    }
                    Err(ConnectError::Unready(disk, Unready::Map(_))) if mapped => &**disk,
                    Err(error) => panic!("{bdf}: the restart connect: {error:?}"),
                };
                assert!(
                    disk.medium_withheld(),
                    "the restart attach withholds medium commands until a gate pass"
                );
                connected
            },
            limits(),
            &arena,
            &clock,
        );
        let restarted = restart(&inputs, &[]).run(&mut client(&records), &setup.lock, &mut fencer);
        if unready {
            let refused = restarted.unwrap_err();
            assert_eq!(
                (refused.check, refused.flip),
                (Check::Ready(Failed(None)), None),
                "{bdf}"
            );
            assert!(reservation_calls().is_empty(), "{bdf}");
            assert_eq!(restart_tests::shard_now(&records).attempts, 1);
        } else {
            assert_eq!(restarted.unwrap().session().target().attempts, 2);
            assert_eq!(
                reservation_calls(),
                [(Call::Report, 0), (Call::Acquire, 2), (Call::Report, 0)]
            );
        }
        let Release::Driver(disk) = fencer.release() else {
            panic!("the restart left nothing outstanding");
        };
        assert!(
            disk.medium_withheld(),
            "the restart passes no gate value, so the medium stays withheld for the volume's gate"
        );
        assert!(stop(disk, registration, Duration::from_secs(5)).is_ok());
        assert!(!super::disk::attached().contains(bdf));
    }
}

/// The records and the inputs of a restart over `local`, the state directory's record: a shard record that names
/// the volume active and a volume record that enrolls the record's pair for this host.
pub(super) fn restart_records(
    local: &crate::failover::record::LocalRecord,
) -> (
    crate::storage::store::sim::Shared,
    crate::host::inputs::Inputs,
) {
    use crate::failover::attachments::InstanceId;
    use crate::failover::poll::Holder;
    use crate::failover::records::{ShardRecord, VolumeId, VolumeRecord};
    use crate::failover::restart::tests as restart_tests;
    let volume = VolumeId::new(&local.binding().volume).unwrap();
    let holder = Holder {
        volume,
        host: restart_tests::host(),
        instance: InstanceId::new(&local.binding().instance).unwrap(),
    };
    let bounds = crate::storage::gate_fixture::bounds_of(limits());
    let enrolled = VolumeRecord {
        volume,
        pairs: Vec::new(),
        ..restart_tests::volume_record()
    }
    .enroll(holder.host, local.pair(), &bounds)
    .unwrap()
    .expect("the own pair enrolls for this host's attach");
    let records = restart_tests::store(
        ShardRecord {
            active: volume,
            ..restart_tests::shard_record(1)
        },
        enrolled,
    );
    let inputs = crate::host::inputs::Inputs::new(shard(), holder, bounds, limits(), 4).unwrap();
    (records, inputs)
}

/// A restart whose mappings file stands as another boot's holds with the stale record as its cause.
///
/// The file is another boot's before the restart starts and nothing writes it again, as a reboot leaves a state
/// directory that it keeps. The restart passes its records and runs `connect_restart` once, whose attach
/// refuses the file ahead of every native call. The case reads what the hold carries:
///
/// - the cause: the restart's driver check with the stale record as its condition. The ready step's check, which
///   a transport failure ends with as well, names no cause;
/// - DEVICE-FAILURE-HOLD: no flip, the step-1 target as the recovery hint and no bump;
/// - no park: the incarnation ends with the held restart's final status;
/// - the report's labels: the entry of that status reads the check `driver` and the next step `hold`, which the
///   alarm row `hold-device` lists.
#[test]
fn a_restart_over_a_standing_mappings_file_of_another_boot_holds_with_the_stale_record_as_its_driver_cause()
 {
    in_child(
        "a_restart_over_a_standing_mappings_file_of_another_boot_holds_with_the_stale_record_as_its_driver_cause",
        restart_behind_another_boot,
    );
}

fn restart_behind_another_boot() {
    use crate::failover::report::tests::kebab;
    use crate::failover::report::{Ended, Phase};
    use crate::failover::restart::{Check, Driver};
    use crate::failover::retire::Target;
    use crate::host::inputs::restart;
    let bdf = "0000:ab:1c.0";
    let setup = bound(bdf);
    let mut aged = setup.lock.mappings().unwrap();
    let current = aged.clone();
    aged.boot = "6f2a9a1c-0000-4000-8000-000000000002".into();
    assert_ne!(aged, current, "premise: the fixture's boot is another one");
    aged.write(&setup.state.join("mappings")).unwrap();
    let host = setup.host().clone();
    let local = setup.lock.local().unwrap();
    let (records, inputs) = restart_records(&local);
    let record = shard_now(&records);
    let (env, arena) = (
        Environment::detached(),
        crate::storage::gate_fixture::arena(),
    );
    let mut registration = registration_tests::registered(&env, &arena);
    let (clock, connects) = (Ticking::default(), std::cell::Cell::new(0));
    let (lock, connect_host, registration_ref) = (&setup.lock, &host, &mut registration);
    let mut fencer = Fencer::new(
        &HostGate::qualified(),
        || {
            connects.set(connects.get() + 1);
            connect_restart::<Scripted>(
                connect_host,
                lock,
                registration_ref,
                CONFIG,
                local,
                limits(),
            )
        },
        limits(),
        &arena,
        &clock,
    );
    let refused = restart(&inputs, &[])
        .run(&mut client(&records), &setup.lock, &mut fencer)
        .unwrap_err();
    assert_eq!(
        connects.get(),
        1,
        "premise: the restart passed its records and ran the connect once"
    );
    assert_eq!(
        setup.lock.mappings().unwrap(),
        aged,
        "premise: the file stands as it stood before the restart"
    );

    assert_eq!(
        refused.check,
        Check::Driver(Driver::StaleRecord),
        "the hold names the stale record as its cause"
    );
    assert_eq!(calls(), [], "the refusal precedes every native call");
    assert!(!super::disk::attached().contains(bdf));
    assert_eq!(
        (refused.flip, refused.recovery),
        (None, Some(Target::of(&record))),
        "DEVICE-FAILURE-HOLD: no flip, and the step-1 target as the recovery hint"
    );
    assert_eq!(shard_now(&records), record, "DEVICE-FAILURE-HOLD: no bump");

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

/// A table left holding a command ends through `stop_table`, which detaches the driver.
#[test]
fn a_table_with_a_command_outstanding_ends_through_the_table_stop() {
    in_child(
        "a_table_with_a_command_outstanding_ends_through_the_table_stop",
        || {
            for (bdf, withheld) in [("0000:ab:1b.0", false), ("0000:ab:19.0", true)] {
                table_stop(bdf, withheld);
            }
        },
    );
}

fn table_stop(bdf: &str, withheld: bool) {
    let setup = bound(bdf);
    let host = setup.host().clone();
    let store = store(shard_record(0), volume_record());
    let (env, arena) = (
        Environment::detached(),
        crate::storage::gate_fixture::arena(),
    );
    let mut registration = registration_tests::registered(&env, &arena);
    let clock = Ticking::default();
    let mut records = owner_records(&setup);
    let (lock, connect_host, registration_ref) = (&setup.lock, &host, &mut registration);
    let mut fencer = Fencer::new(
        &HostGate::qualified(),
        move || {
            let connected = connect_fresh::<Scripted>(
                connect_host,
                lock,
                &Placement,
                registration_ref,
                CONFIG,
                limits(),
            );
            SCRIPT.with_borrow_mut(|script| script.finished.extend([0; 1 << 12]));
            connected
        },
        limits(),
        &arena,
        &clock,
    );
    let refused = fresh_of(shard(), holder())
        .run(
            &mut client(&store),
            &mut plane(),
            &mut records,
            &mut fencer,
            &mut Refusals::default(),
        )
        .unwrap_err();
    assert_eq!(
        refused.check,
        crate::failover::fresh::Check::Register(crate::failover::restart::Failed(None))
    );
    assert_eq!(reservation_calls(), [(Call::Register, 0)]);
    let Release::Outstanding(table) = fencer.release() else {
        panic!("a Register that never completes keeps its table");
    };
    if !withheld {
        SCRIPT.with_borrow_mut(|script| script.finished.clear());
    }
    assert!(stop_table(table, registration, Duration::from_secs(5)).is_ok());
    assert!(!super::disk::attached().contains(bdf));
    if withheld {
        SCRIPT.with_borrow(|script| {
            let register = script
                .submits
                .iter()
                .position(|submit| submit.rc == 0)
                .expect("the Register was accepted");
            let origin = script
                .origins
                .iter()
                .find(|origin| origin.submission == Some(register))
                .expect("the Register's callback ran");
            assert_eq!(
                origin.inside,
                Call::Free,
                "the qpair free ended the Register"
            );
        });
    }
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
}

#[test]
fn a_table_still_unquiesced_at_its_patience_parks_the_table_stop_and_names_the_table() {
    in_child(
        "a_table_still_unquiesced_at_its_patience_parks_the_table_stop_and_names_the_table",
        || {
            let (parking, parked) = std::sync::mpsc::channel();
            let stopping = std::thread::spawn(move || {
                HELD.set(Some(Box::new(move |why: &str| {
                    let _ = parking.send(why.to_owned());
                })));
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let mut registration = registration_tests::ready(&env, &arena);
                let (table, _read) =
                    super::outstanding_tests::scripted_table(&arena, &mut registration);
                drop(stop_table(table, registration, Duration::ZERO));
            });
            assert_eq!(
                parked.recv_timeout(ATTACHED_WITHIN),
                Ok("the fencer's table stayed unquiesced".to_owned()),
                "a table that holds a read the device has not answered parks at its first unproven quiesce"
            );
            assert!(
                !stopping.is_finished(),
                "the table stop returned with its table unquiesced"
            );
        },
    );
}

/// A native connect that returns no controller refuses `ConnectError::Attach(Connect)` with the address released,
/// and the fresh path refuses at its host-ID step with no reservation command and no driver to release.
#[test]
fn a_failed_native_connect_refuses_with_the_address_released() {
    in_child(
        "a_failed_native_connect_refuses_with_the_address_released",
        failed_native_connect,
    );
}

fn failed_native_connect() {
    let bdf = "0000:ab:18.0";
    let setup = bound(bdf);
    SCRIPT.with_borrow_mut(|script| script.controller = None);
    let host = setup.host().clone();
    let store = store(shard_record(0), volume_record());
    let (env, arena) = (
        Environment::detached(),
        crate::storage::gate_fixture::arena(),
    );
    let mut registration = registration_tests::registered(&env, &arena);
    let clock = Ticking::default();
    let mut records = owner_records(&setup);
    let (lock, connect_host, registration_ref) = (&setup.lock, &host, &mut registration);
    let mut fencer = Fencer::new(
        &HostGate::qualified(),
        move || {
            let connected = connect_fresh::<Scripted>(
                connect_host,
                lock,
                &Placement,
                registration_ref,
                CONFIG,
                limits(),
            );
            assert!(
                matches!(
                    connected,
                    Err(ConnectError::Attach(SpdkAttachError::Connect))
                ),
                "{connected:?}"
            );
            connected
        },
        limits(),
        &arena,
        &clock,
    );
    let refused = fresh_of(shard(), holder())
        .run(
            &mut client(&store),
            &mut plane(),
            &mut records,
            &mut fencer,
            &mut Refusals::default(),
        )
        .unwrap_err();
    assert_eq!(
        refused.check,
        crate::failover::fresh::Check::HostId(crate::failover::restart::Failed(None))
    );
    assert!(reservation_calls().is_empty());
    assert!(SCRIPT.with_borrow(|script| script.connected.is_some()));
    assert!(!super::disk::attached().contains(bdf));
    assert!(matches!(fencer.release(), Release::Refused));
}

/// A stop whose detach SPDK refuses returns its error after the proven disable and the unregistration, with the
/// address still attached.
#[test]
fn a_stop_whose_detach_is_refused_reports_the_controller_attached() {
    in_child(
        "a_stop_whose_detach_is_refused_reports_the_controller_attached",
        || {
            let bdf = "0000:ab:17.0";
            let setup = bound(bdf);
            let (env, arena) = (
                Environment::detached(),
                crate::storage::gate_fixture::arena(),
            );
            let mut registration = registration_tests::registered(&env, &arena);
            let (disk, _) = connect_fresh::<Scripted>(
                setup.host(),
                &setup.lock,
                &Placement,
                &mut registration,
                CONFIG,
                limits(),
            )
            .expect("the connect reaches a ready driver");
            SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::ENOMEM));
            assert_eq!(
                stop(disk, registration, Duration::from_secs(5))
                    .err()
                    .as_deref(),
                Some("the controller stayed attached")
            );
            assert!(super::disk::attached().contains(bdf));
        },
    );
}

#[test]
fn a_stop_whose_registers_never_read_disabled_parks_at_its_patience_and_names_the_stop() {
    in_child(
        "a_stop_whose_registers_never_read_disabled_parks_at_its_patience_and_names_the_stop",
        || {
            const BDF: &str = "0000:ab:15.0";
            let (parking, parked) = std::sync::mpsc::channel();
            let stopping = std::thread::spawn(move || {
                HELD.set(Some(Box::new(move |why: &str| {
                    let detaches = (super::disk_tests::calls().iter())
                        .filter(|call| **call == Call::Detach)
                        .count();
                    let _ = parking.send((why.to_owned(), detaches));
                })));
                let setup = bound(BDF);
                let (env, arena) = (
                    Environment::detached(),
                    crate::storage::gate_fixture::arena(),
                );
                let mut registration = registration_tests::registered(&env, &arena);
                let (disk, _) = connect_fresh::<Scripted>(
                    setup.host(),
                    &setup.lock,
                    &Placement,
                    &mut registration,
                    CONFIG,
                    limits(),
                )
                .expect("the connect reaches a ready driver");
                SCRIPT.with_borrow_mut(|script| script.registers.extend([ready_masks(); 4096]));
                drop(stop(disk, registration, Duration::from_micros(1)));
            });
            assert_eq!(
                parked.recv_timeout(ATTACHED_WITHIN),
                Ok(("the controller's stop stayed unproven".to_owned(), 0)),
                "(the park's reason, the detaches made ahead of the park)"
            );
            assert!(
                !stopping.is_finished(),
                "the stop returned with its disable unproven"
            );
            assert!(super::disk::attached().contains(BDF));
        },
    );
}

/// A connect refused while a live driver of this process holds the recorded address returns its refusal, since that
/// attach acquired nothing: an invalid configuration refuses `Config` through either connect, and a valid one
/// `AlreadyAttached`. The live driver then ends through its stop.
///
/// During the zone check, a connect using a second state directory records the live driver's address under a
/// different volume in that directory's mappings file. The second connect returns its `Binding` refusal.
#[test]
fn a_connect_refused_beside_a_live_driver_of_the_address_returns() {
    in_child(
        "a_connect_refused_beside_a_live_driver_of_the_address_returns",
        || {
            let bdf = "0000:ab:14.0";
            let setup = bound(bdf);
            let (env, arena) = (
                Environment::detached(),
                crate::storage::gate_fixture::arena(),
            );
            let mut registration = registration_tests::registered(&env, &arena);
            let (disk, _) = connect_fresh::<Scripted>(
                setup.host(),
                &setup.lock,
                &Placement,
                &mut registration,
                CONFIG,
                limits(),
            )
            .expect("the first connect reaches a ready driver");
            let invalid = SpdkConfig {
                queue_depth: 0,
                ..CONFIG
            };
            for (config, refusal) in [
                (invalid, SpdkAttachError::Config),
                (CONFIG, SpdkAttachError::AlreadyAttached),
            ] {
                let again = connect_fresh::<Scripted>(
                    setup.host(),
                    &setup.lock,
                    &Placement,
                    &mut registration,
                    config,
                    limits(),
                );
                assert!(
                    matches!(&again, Err(ConnectError::Attach(error)) if *error == refusal),
                    "{again:?}"
                );
            }
            let again = connect_restart::<Scripted>(
                setup.host(),
                &setup.lock,
                &mut registration,
                invalid,
                setup.lock.local().unwrap(),
                limits(),
            );
            assert!(
                matches!(again, Err(ConnectError::Attach(SpdkAttachError::Config))),
                "{again:?}"
            );
            let elsewhere = Setup::new();
            let mut rewritten = elsewhere.lock.mappings().unwrap();
            let nvme = rewritten.nvme.as_mut().unwrap();
            assert_ne!(nvme.bdf, bdf);
            (nvme.bdf, nvme.volume) = (bdf.to_owned(), "vol-0fedcba9876543210".to_owned());
            let racing = Remapping {
                path: elsewhere.state.join("mappings"),
                other: rewritten,
            };
            let again = connect_fresh::<Scripted>(
                elsewhere.host(),
                &elsewhere.lock,
                &racing,
                &mut registration,
                CONFIG,
                limits(),
            );
            assert_eq!(
                elsewhere.lock.mappings().unwrap().nvme.unwrap().bdf,
                bdf,
                "the admission's zone request rewrote the mappings file to the live driver's address"
            );
            assert!(
                matches!(
                    again,
                    Err(ConnectError::Attach(SpdkAttachError::Authority(
                        AdmissionError::Binding
                    )))
                ),
                "{again:?}"
            );
            assert!(stop(disk, registration, Duration::from_secs(5)).is_ok());
            assert!(!super::disk::attached().contains(bdf));
        },
    );
}

/// An attach refusal that leaves the recorded address attached parks the connect, the fresh one and the restart's
/// alike: the namespace capture fails after the native connect and SPDK refuses the rollback detach, and
/// [`PARKED_FOR`] later neither connect has returned and both addresses are still attached.
#[test]
fn an_attach_refusal_that_keeps_its_controller_parks_the_connect() {
    in_child(
        "an_attach_refusal_that_keeps_its_controller_parks_the_connect",
        || {
            const FRESH: &str = "0000:ab:16.0";
            const RESTART: &str = "0000:ab:13.0";
            let connects = [FRESH, RESTART].map(|bdf| {
                std::thread::spawn(move || {
                    let setup = bound(bdf);
                    let mappings = setup.state.join("mappings");
                    SCRIPT.with_borrow_mut(|script| {
                        script.namespace_data = None;
                        script.detach.push_back(-libc::ENOMEM);
                        script.detaching = Some(Box::new(move || {
                            std::fs::remove_file(&mappings).unwrap();
                        }));
                    });
                    let (env, arena) = (
                        Environment::detached(),
                        crate::storage::gate_fixture::arena(),
                    );
                    let mut registration = registration_tests::registered(&env, &arena);
                    if bdf == FRESH {
                        drop(connect_fresh::<Scripted>(
                            setup.host(),
                            &setup.lock,
                            &Placement,
                            &mut registration,
                            CONFIG,
                            limits(),
                        ));
                    } else {
                        drop(connect_restart::<Scripted>(
                            setup.host(),
                            &setup.lock,
                            &mut registration,
                            CONFIG,
                            setup.lock.local().unwrap(),
                            limits(),
                        ));
                    }
                })
            });
            let attaching = Instant::now();
            for (connect, bdf) in connects.iter().zip([FRESH, RESTART]) {
                while !super::disk::attached().contains(bdf) {
                    assert!(
                        !connect.is_finished(),
                        "{bdf}: the connect ended before it attached"
                    );
                    assert!(
                        attaching.elapsed() < ATTACHED_WITHIN,
                        "{bdf}: the connect attached nothing"
                    );
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            std::thread::sleep(PARKED_FOR);
            for (connect, bdf) in connects.iter().zip([FRESH, RESTART]) {
                assert!(
                    !connect.is_finished(),
                    "{bdf}: the connect returned with its controller attached"
                );
                assert!(super::disk::attached().contains(bdf), "{bdf}");
            }
        },
    );
}

/// The three signals a parked thread holds blocked.
const WRITE_SIGNALS: [libc::c_int; 3] = [libc::SIGXFSZ, libc::SIGPIPE, libc::SIGTTOU];

/// Which of [`WRITE_SIGNALS`] the thread `task` of this process blocks, as the kernel records it: the `SigBlk`
/// line of the thread's `status` under `/proc`, in which bit `n - 1` stands for the signal of number `n`.
fn blocked(task: &std::ffi::OsStr) -> [bool; 3] {
    let status = std::path::Path::new("/proc/self/task").join(task);
    let status = std::fs::read_to_string(status.join("status")).unwrap();
    let set = status.lines().find_map(|line| line.strip_prefix("SigBlk:"));
    let set = u64::from_str_radix(set.unwrap().trim(), 16).unwrap();
    WRITE_SIGNALS.map(|signal| set & (1 << (signal - 1)) != 0)
}

/// A parked thread holds `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` blocked. A thread that opens the three on itself parks
/// through [`hold`], whose hook answers on that thread behind the notice's attempt, and the supervising thread
/// then reads the parked thread's mask from the kernel's record of it: the three are blocked. The read comes
/// behind the notice, so the case shows the mask the park leaves; that the block stands ahead of the notice rests
/// on the one mask call of [`hold`], which stands ahead of its write. A park that blocks `SIGXFSZ` and `SIGPIPE`
/// alone reads `SIGTTOU` open there: its notice, written from the background of a terminal that has `TOSTOP` set,
/// would stop the process with the custody held.
#[test]
fn a_parked_thread_holds_the_three_write_signals_blocked() {
    in_child(
        "a_parked_thread_holds_the_three_write_signals_blocked",
        || {
            const WHY: &str = "a case parked its thread";
            let (parking, parked) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let mut open = crate::net::serving::only(libc::SIGXFSZ);
                // SAFETY: `open` is an initialized set, and `SIGPIPE` and `SIGTTOU` are signals' numbers; a null
                // old mask is valid, and `pthread_sigmask` changes the mask of this thread alone.
                let opened = unsafe {
                    libc::sigaddset(&mut open, libc::SIGPIPE) == 0
                        && libc::sigaddset(&mut open, libc::SIGTTOU) == 0
                        && libc::pthread_sigmask(libc::SIG_UNBLOCK, &open, std::ptr::null_mut())
                            == 0
                };
                assert!(opened, "the thread opens the three signals on itself");
                let me = std::fs::read_link("/proc/thread-self").unwrap();
                let me = me.file_name().unwrap().to_owned();
                let before = blocked(&me);
                HELD.set(Some(Box::new(move |why: &str| {
                    parking.send((me, before, why.to_owned())).unwrap();
                })));
                hold(WHY);
            });
            let (task, before, why) = parked.recv_timeout(Duration::from_secs(30)).unwrap();
            assert_eq!(why, WHY, "the park's hook answered for the case's park");
            assert_eq!(
                before, [false; 3],
                "premise: the thread entered its park with the three signals open"
            );
            assert_eq!(
                blocked(&task),
                [true; 3],
                "SIGXFSZ, SIGPIPE and SIGTTOU in the parked thread's mask"
            );
        },
    );
}

/// Runs `park`, a call that parks the calling thread, over a scripted stream and wait in the place of standard
/// error and the thread's own wait, and returns the text the stream kept and, for each wait, what it was given
/// and how many bytes the stream had kept by then. `ahead`
/// stands in the place of the lines a caller left for the park. The stream refuses its first write where
/// `refusing` is set and keeps the bytes of every other write. The third wait ends the park by an unwind, which
/// stops here.
pub(crate) fn scripted_park(
    refusing: bool,
    ahead: Option<&str>,
    park: impl FnOnce() + std::panic::UnwindSafe,
) -> (String, Vec<(Option<Duration>, usize)>) {
    use std::cell::RefCell;
    use std::io::Write;
    use std::rc::Rc;

    struct Stream(Rc<RefCell<(bool, Vec<u8>)>>);

    impl Write for Stream {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let (refusing, kept) = &mut *self.0.borrow_mut();
            if std::mem::take(refusing) {
                return Err(std::io::Error::other("refused"));
            }
            kept.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let stream = Rc::new(RefCell::new((refusing, Vec::new())));
    let waits = Rc::new(RefCell::new(Vec::new()));
    let (given, waited, seen) = (Rc::clone(&stream), Rc::clone(&waits), Rc::clone(&stream));
    SCRIPTED_PARK.set(Some((
        ahead.map(str::to_owned),
        Box::new(move || Some(Box::new(Stream(Rc::clone(&given))) as Box<dyn Write>)),
        Box::new(move |period| {
            waited.borrow_mut().push((period, seen.borrow().1.len()));
            if waited.borrow().len() == 3 {
                std::panic::resume_unwind(Box::new(()));
            }
        }),
    )));
    let ended = std::panic::catch_unwind(park);
    assert!(
        ended.is_err_and(|end| end.is::<()>()),
        "the park ended otherwise than at its third wait"
    );
    let kept = std::mem::take(&mut stream.borrow_mut().1);
    (String::from_utf8(kept).unwrap(), waits.take())
}

/// A park of the storage side whose first write of its notice is refused writes the notice again behind each
/// period, in the same words. The park runs over a stream that refuses its first write and a wait that ends the
/// case at its third call: the stream then holds the notice twice, written behind the first and the second period,
/// and each wait was one period of 60 seconds, with no notice, one and two kept by then. A park that makes one
/// attempt leaves the stream empty, and a park
/// that a refused write ends reaches no third wait.
#[test]
fn a_custody_notice_whose_first_write_is_refused_is_written_again_at_the_next_period() {
    const NOTICE: &str = "kestrike: the controller's stop stayed unproven; custody stays held until the host is contained\nkestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n";
    let (kept, waits) = scripted_park(true, None, || hold("the controller's stop stayed unproven"));
    assert_eq!(kept, NOTICE.repeat(2));
    let period = Some(Duration::from_secs(60));
    assert_eq!(
        waits,
        [0, 1, 2].map(|notices| (period, notices * NOTICE.len()))
    );
}

/// The lines left for a park are written once, ahead of its first notice, and no later attempt writes them. Over
/// a stream that keeps every write, a park of the storage side with two lines left for it holds those lines and
/// then the notice three times, once at the park and once behind each of two periods. A park that writes the
/// lines at every attempt holds them three times.
#[test]
fn the_lines_left_for_a_park_are_written_once_ahead_of_its_first_notice() {
    const LINES: &str = "kestrike-soak: the soak recorded no failure ahead of this park\nkestrike-soak: remedy: escalate with these lines";
    const NOTICE: &str = "kestrike: the volume's stop stayed unproven; custody stays held until the host is contained\nkestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n";
    let (kept, _) = scripted_park(false, Some(LINES), || {
        hold("the volume's stop stayed unproven")
    });
    assert_eq!(kept, format!("{LINES}\n{}", NOTICE.repeat(3)));
}

/// The lines left for a park get one attempt, and a stream that refuses it drops them. Over a stream that refuses
/// its first write, which is the write of the lines, a park of the storage side with two lines left for it holds
/// the notice three times and no line of the two: once at the park, behind the refused lines, and once behind
/// each of two periods. A park that keeps the lines for its next attempt holds them behind its first notice. At
/// the three waits the stream had kept one notice, two and three: a park that writes both later notices behind
/// one wait holds the same text at its end and another count at a wait.
#[test]
fn the_lines_left_for_a_park_get_one_attempt_and_a_stream_that_refuses_it_holds_the_notices_alone()
{
    const LINES: &str = "kestrike-soak: the soak recorded no failure ahead of this park\nkestrike-soak: remedy: escalate with these lines";
    const NOTICE: &str = "kestrike: the volume's stop stayed unproven; custody stays held until the host is contained\nkestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n";
    let (kept, waits) = scripted_park(true, Some(LINES), || {
        hold("the volume's stop stayed unproven")
    });
    assert_eq!(kept, NOTICE.repeat(3));
    let kept_at: Vec<usize> = waits.iter().map(|wait| wait.1).collect();
    assert_eq!(kept_at, [1, 2, 3].map(|notices| notices * NOTICE.len()));
}

/// Runs `park`, a call that parks the calling thread, over a scripted stream and returns each slice that the
/// park's first attempt handed the stream, in the order of the writes. The park's first wait ends it by an
/// unwind, which stops here.
fn first_attempt(park: impl FnOnce() + std::panic::UnwindSafe) -> Vec<String> {
    use std::cell::RefCell;
    use std::io::Write;
    use std::rc::Rc;

    struct Slices(Rc<RefCell<Vec<String>>>);

    impl Write for Slices {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let slice = std::str::from_utf8(bytes).expect("a slice of the notice is text");
            self.0.borrow_mut().push(slice.to_owned());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let slices = Rc::new(RefCell::new(Vec::new()));
    let given = Rc::clone(&slices);
    SCRIPTED_PARK.set(Some((
        None,
        Box::new(move || Some(Box::new(Slices(Rc::clone(&given))) as Box<dyn Write>)),
        Box::new(|_| std::panic::resume_unwind(Box::new(()))),
    )));
    let ended = std::panic::catch_unwind(park);
    assert!(
        ended.is_err_and(|end| end.is::<()>()),
        "the park ended otherwise than at its first wait"
    );
    slices.take()
}

/// The short bodies of a notice each reach the stream as one slice: the reason of a table that stayed unquiesced
/// and the PCI pair of a refusal. The park's stream holds no buffer, so each slice is one write, and a body that
/// is written in pieces can be read, or cut by a kill, with half of it out. Over a stream that keeps each write
/// apart, a park behind each of the two reasons hands it five slices, the reason whole among them, for the
/// progress of each kind with every number at its widest, which also holds the bound the reason is formed in;
/// and a park behind a refusal that read a PCI pair of short halves hands the pair as one slice of nine bytes.
/// Each reason is its sentence and the progress as `Debug` writes it. A reason or a pair that its `Debug` or its digits
/// write piece by piece stands in several slices here. The case holds one body to one slice and no notice to
/// one: a notice goes out in its parts, as the park states.
#[test]
fn the_short_bodies_of_a_notice_each_reach_the_stream_as_one_slice() {
    use super::hardware_tests::pair::Unquiesced;
    use crate::storage::{QuiesceProgress, Quiesced};

    const HELD_UNTIL: &str = "; custody stays held until the host is contained\n";
    const ENDS: &str = "kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained";
    let widest = [
        QuiesceProgress::Draining {
            outstanding: u32::MAX,
        },
        QuiesceProgress::Delivering {
            remaining: u32::MAX,
        },
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
        QuiesceProgress::Unproven {
            outstanding: u32::MAX,
            code: Some(i32::MIN),
        },
        QuiesceProgress::Unproven {
            outstanding: 0,
            code: None,
        },
    ];
    // A kind of progress that is added stands in `widest` too: this match names every kind there is.
    match widest[0] {
        QuiesceProgress::Draining { .. }
        | QuiesceProgress::Delivering { .. }
        | QuiesceProgress::Quiesced(Quiesced::AllReturned | Quiesced::DeviceStopped)
        | QuiesceProgress::Unproven { .. } => {}
    }
    for whose in ["the holder's", "the registration's"] {
        for progress in widest {
            let reason = format!("{whose} table stayed unquiesced: {progress:?}");
            let slices = first_attempt(move || hold(&Unquiesced(whose, progress)));
            assert_eq!(
                slices,
                ["kestrike: ", reason.as_str(), HELD_UNTIL, ENDS, "\n"],
                "the slices of the notice of {reason}"
            );
        }
    }
    let refusal = SpdkAttachError::Identity(super::IdentityPart::Pci {
        read: Some((0x000a, 0x00bc)),
    });
    let slices = first_attempt(move || hold(&format_args!("attach: {refusal}")));
    assert_eq!(
        slices.concat(),
        format!(
            "kestrike: attach: SpdkAttachError::Identity part=pci read=000a:00bc{HELD_UNTIL}{ENDS}\n"
        ),
        "the notice of a refusal that read a PCI pair"
    );
    let of_the_pair = |slice: &&String| slice.contains("000a") || slice.contains("00bc");
    assert_eq!(
        slices.iter().filter(of_the_pair).collect::<Vec<_>>(),
        ["000a:00bc"],
        "the slices that hold a half of the pair"
    );
}

/// The notice of an attach that unwound, as each attempt of its park writes it.
const UNWOUND_NOTICE: &str = "kestrike: attach: planted in the attach\nkestrike: the attach unwound with its controller's stop unproven; custody stays held until the host is contained\nkestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n";

/// A park behind an unwind writes the same words at each attempt. The notice of such a park reaches it as parts,
/// the name, the panic's text and two sentences, and each attempt writes them anew: over a stream that keeps
/// every write, the park of an attach that unwound holds its notice three times, once at the park and once behind
/// each of two periods. A park that spends its parts at the first attempt holds other words behind a period.
#[test]
fn a_park_behind_an_unwind_writes_the_same_words_at_each_attempt() {
    let (kept, _) = scripted_park(false, None, || {
        or_hold("attach", || panic!("planted in the attach"))
    });
    assert_eq!(kept, UNWOUND_NOTICE.repeat(3));
}

/// Runs `attach` under [`attach_or_hold`](super::connect::attach_or_hold) in a process that gives its threads no memory, and holds the park behind
/// it to `notice`. `attach` sets the refusal of every allocation of every thread as its last act, and the case
/// lifts it once standard error, led into a pipe, holds as many bytes as `notice` has, or once the attaching
/// thread has ended. The thread then stands in its park. The case gives descriptor 2 back, closes its own end
/// of the pipe for writing and reads the pipe to its end: the pipe holds `notice` and no byte more. A read that
/// a signal interrupts is made again.
///
/// The case's own thread allocates nothing under the refusal: it reads the pipe into an array. The harness's own
/// thread allocates where it begins its wait for the case and not behind it, so the case begins once
/// [`leader_sleeps`] has read it asleep. The panic hook is silent across the attach, so an attach that unwinds
/// writes no line of the hook's into the pipe.
#[cfg(debug_assertions)]
fn parks_where_no_memory_is_given(
    attach: fn(&mut ArenaRegistration<'_>) -> Result<(), SpdkAttachError>,
    notice: &str,
) {
    use std::io::Read;
    use std::os::fd::AsFd;

    leader_sleeps();
    let mut written = [0_u8; 1024];
    assert!(notice.len() < written.len(), "the array holds the notice");
    let (mut reader, writer) = std::io::pipe().expect("a pipe for standard error");
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let read = exact_child::on_standard_error(writer.as_fd(), || {
        let attaching = std::thread::spawn(move || {
            let (env, arena) = (
                Environment::detached(),
                crate::storage::gate_fixture::arena(),
            );
            let mut registration = registration_tests::registered(&env, &arena);
            let _ = super::connect::attach_or_hold(&mut registration, attach);
        });
        let mut kept = 0;
        while kept < notice.len() && !attaching.is_finished() {
            match reader.read(&mut written[kept..]) {
                Ok(read) if read > 0 => kept += read,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                _ => break,
            }
        }
        let parked = !attaching.is_finished();
        crate::instrument::refuse_every(false);
        // The attaching thread is parked for the life of this process.
        std::mem::forget(attaching);
        (kept, parked)
    });
    std::panic::set_hook(hook);
    // Descriptor 2 is the child's own again, and the pipe's last end for writing closes here: the pipe ends
    // behind what the park wrote.
    drop(writer);
    let (mut kept, parked) = read.expect("the read of the pipe");
    let ended = loop {
        match reader.read(&mut written[kept..]) {
            Ok(0) => break kept < written.len(),
            Ok(read) => kept += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break false,
        }
    };
    assert!(parked, "the attaching thread stands in its park");
    assert!(ended, "the pipe read to its end inside the array");
    let written = std::str::from_utf8(&written[..kept]);
    assert_eq!(written, Ok(notice), "the notice, under the refusal");
}

/// An attach that unwinds with its controller leased parks behind its whole notice where the host gives the
/// process no memory. In a child process of the case's own, the attach leases its device and panics, and the
/// test allocator refuses every allocation of every thread from the unwind's first drop on, which stands behind
/// the panic's payload and ahead of the catch. The thread reaches its park alive, and standard error holds the
/// notice with the panic's text, whole. A refused allocation ends a Rust process, and here it would end a process
/// whose controller may still write its memory.
///
/// The case rejects an `or_hold` that builds its notice as a text, and a park that builds one from the parts it
/// is handed: each meets the refusal, which aborts the child.
#[cfg(debug_assertions)]
#[test]
fn an_attach_that_unwinds_with_its_controller_leased_parks_behind_its_whole_notice_with_no_memory_given()
 {
    /// Sets the refusal where the unwind drops it.
    struct Unwinding;

    impl Drop for Unwinding {
        fn drop(&mut self) {
            crate::instrument::refuse_every(true);
        }
    }

    exact_child::run(
        "storage::device::spdk::connect_tests::an_attach_that_unwinds_with_its_controller_leased_parks_behind_its_whole_notice_with_no_memory_given",
        DEADLINE,
        || {
            parks_where_no_memory_is_given(
                |registration| {
                    let _lease = registration.device_attached();
                    let _unwinding = Unwinding;
                    panic!("planted in the attach")
                },
                UNWOUND_NOTICE,
            );
        },
    );
}

/// A refused attach that kept its controller parks behind its whole notice where the host gives the process no
/// memory. In a child process of the case's own, the attach leases its device, keeps it with its stop unproven
/// and refuses, and the test allocator refuses every allocation of every thread from that refusal on. The thread
/// reaches its park alive, and standard error holds the notice with the refusal's code and the kept controller's
/// sentence, whole.
///
/// The case rejects an `attach_or_hold` that builds its notice as a text, and one that builds the refusal's code
/// ahead of the park: each meets the refusal, which aborts the child.
#[cfg(debug_assertions)]
#[test]
fn a_refused_attach_that_kept_its_controller_parks_behind_its_whole_notice_with_no_memory_given() {
    const NOTICE: &str = "kestrike: attach: SpdkAttachError::Capture\nkestrike: the refused attach kept the controller attached with its stop unproven; custody stays held until the host is contained\nkestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n";
    exact_child::run(
        "storage::device::spdk::connect_tests::a_refused_attach_that_kept_its_controller_parks_behind_its_whole_notice_with_no_memory_given",
        DEADLINE,
        || {
            parks_where_no_memory_is_given(
                |registration| {
                    let lease = registration.device_attached();
                    registration.device_kept(lease, crate::native::Kept::Unproven);
                    crate::instrument::refuse_every(true);
                    Err(SpdkAttachError::Capture)
                },
                NOTICE,
            );
        },
    );
}

/// What each attempt of a park writes behind the refusal's text of a refused attach that kept its controller with
/// its stop unproven.
#[cfg(debug_assertions)]
const KEPT_UNPROVEN: &str = "\nkestrike: the refused attach kept the controller attached with its stop unproven; custody stays held until the host is contained\nkestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n";

/// Runs an attach that keeps its controller and refuses with `refusal()` under
/// [`attach_or_hold`](super::connect::attach_or_hold), in a process that refuses memory, and holds the park behind
/// it to two attempts at its notice, each `kestrike: attach: ` with `text` and [`KEPT_UNPROVEN`] behind it. The
/// park's wait is the case's own, so its second attempt follows its first with no period between them, and each
/// attempt writes to descriptor 2, which is led into a pipe, through a stream that counts the bytes it wrote.
/// Where `behind` is unset, the attach sets the refusal of every allocation of every thread as its last act, so
/// both attempts are written under it. Where it is set, the first attempt is written with memory given and the
/// park's first wait sets the refusal, so the second attempt, as a park makes one behind each period, is written
/// under it.
///
/// Each of the park's first two waits keeps what it was given and the bytes written by then: a period of 60
/// seconds behind one notice, and a period of 60 seconds behind two. So each attempt wrote one whole notice,
/// and a park that writes both at its first attempt, or none at its second, reads otherwise. At its second wait
/// the attaching thread reads how many of its requests for memory were refused, lifts the refusal and stays
/// parked. The case awaits that wait under one bound, [`WITHIN`], and then gives descriptor 2 back, closes its
/// own end of the pipe for writing and reads the pipe to its end: the pipe holds the notice twice and no byte
/// behind it, so a park that writes on behind its second notice reads otherwise. A read that a signal
/// interrupts is made again. Neither the attaching thread nor the case's own was refused a request.
///
/// The case's own thread allocates nothing under the refusal: it waits on three atomics and a clock. The
/// harness's own thread allocates where it begins its wait for the case and not behind it, so the case begins
/// once [`leader_sleeps`] has read it asleep. A refusal whose text asks for memory as it is written meets the
/// refusal in an allocation that cannot fail, which ends the child.
#[cfg(debug_assertions)]
fn parks_twice_where_memory_is_refused(refusal: fn() -> SpdkAttachError, text: &str, behind: bool) {
    use std::io::{Read, Write};
    use std::os::fd::AsFd;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    /// How long the case awaits the park's second wait.
    const WITHIN: Duration = Duration::from_secs(60);
    /// The park's waits so far.
    static WAITS: AtomicUsize = AtomicUsize::new(0);
    /// Whether the refusal is set at the park's first wait, and not by the attach.
    static BEHIND: AtomicBool = AtomicBool::new(false);
    /// The bytes the park's stream wrote so far.
    static WROTE: AtomicUsize = AtomicUsize::new(0);
    /// What each of the park's first two waits was given, in nanoseconds, and `u64::MAX` for a wait with no
    /// period, beside the bytes its stream had written by then.
    static PAIRS: [(AtomicU64, AtomicUsize); 2] = [
        (AtomicU64::new(0), AtomicUsize::new(0)),
        (AtomicU64::new(0), AtomicUsize::new(0)),
    ];
    /// The attaching thread's refused requests as its second wait read them.
    static REFUSED: AtomicUsize = AtomicUsize::new(usize::MAX);

    /// Descriptor 2 as a stream with no state of its own, so its box asks for no memory.
    struct Error;

    impl Write for Error {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            // SAFETY: `bytes` gives `bytes.len()` readable bytes, and descriptor 2 is the case's pipe.
            let wrote = unsafe { libc::write(2, bytes.as_ptr().cast(), bytes.len()) };
            let wrote = usize::try_from(wrote).map_err(|_| std::io::Error::last_os_error())?;
            WROTE.fetch_add(wrote, Ordering::SeqCst);
            Ok(wrote)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    leader_sleeps();
    let notice = format!("kestrike: attach: {text}{KEPT_UNPROVEN}");
    let twice = notice.repeat(2);
    let mut written = [0_u8; 8192];
    assert!(
        twice.len() < written.len(),
        "the array holds the notice twice and a byte behind it"
    );
    BEHIND.store(behind, Ordering::SeqCst);
    let (mut reader, writer) = std::io::pipe().expect("a pipe for standard error");
    let parked = exact_child::on_standard_error(writer.as_fd(), || {
        let attaching = std::thread::spawn(move || {
            let (env, arena) = (
                Environment::detached(),
                crate::storage::gate_fixture::arena(),
            );
            let mut registration = registration_tests::registered(&env, &arena);
            SCRIPTED_PARK.set(Some((
                None,
                Box::new(|| Some(Box::new(Error) as Box<dyn Write>)),
                Box::new(|period| {
                    let wait = WAITS.fetch_add(1, Ordering::SeqCst);
                    if let Some((given, wrote)) = PAIRS.get(wait) {
                        let nanoseconds = period.map_or(u64::MAX, |period| {
                            u64::try_from(period.as_nanos()).unwrap_or(u64::MAX - 1)
                        });
                        given.store(nanoseconds, Ordering::SeqCst);
                        wrote.store(WROTE.load(Ordering::SeqCst), Ordering::SeqCst);
                    }
                    if wait == 0 {
                        if BEHIND.load(Ordering::SeqCst) {
                            crate::instrument::refuse_every(true);
                        }
                        return;
                    }
                    REFUSED.store(crate::instrument::refusals(), Ordering::SeqCst);
                    crate::instrument::refuse_every(false);
                    loop {
                        std::thread::park();
                    }
                }),
            )));
            let error = refusal();
            let _ = super::connect::attach_or_hold(&mut registration, move |registration| {
                let lease = registration.device_attached();
                registration.device_kept(lease, crate::native::Kept::Unproven);
                if !BEHIND.load(Ordering::SeqCst) {
                    crate::instrument::refuse_every(true);
                }
                Err::<(), _>(error)
            });
        });
        let until = Instant::now() + WITHIN;
        while REFUSED.load(Ordering::SeqCst) == usize::MAX
            && !attaching.is_finished()
            && Instant::now() < until
        {
            std::thread::yield_now();
        }
        let parked = !attaching.is_finished();
        crate::instrument::refuse_every(false);
        // The attaching thread is parked for the life of this process.
        std::mem::forget(attaching);
        parked
    });
    // Descriptor 2 is the child's own again, and the pipe's last end for writing closes here: the pipe ends
    // behind what the park wrote.
    drop(writer);
    let own = crate::instrument::refusals();
    let mut kept = 0;
    let ended = loop {
        match reader.read(&mut written[kept..]) {
            Ok(0) => break kept < written.len(),
            Ok(read) => kept += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break false,
        }
    };
    assert_eq!(
        parked.ok(),
        Some(true),
        "the attaching thread stands in its park"
    );
    assert!(ended, "the pipe read to its end inside the array");
    let waits = PAIRS
        .each_ref()
        .map(|(given, wrote)| (given.load(Ordering::SeqCst), wrote.load(Ordering::SeqCst)));
    let period =
        u64::try_from(Duration::from_secs(60).as_nanos()).expect("a minute in nanoseconds");
    assert_eq!(
        waits,
        [(period, notice.len()), (period, twice.len())],
        "what each of the park's first two waits was given, in nanoseconds, and the bytes written by then"
    );
    assert_eq!(
        (REFUSED.load(Ordering::SeqCst), own),
        (0, 0),
        "the refused requests for memory of the attaching thread at its second wait, and of the case's own"
    );
    let written = std::str::from_utf8(&written[..kept]);
    assert_eq!(
        written,
        Ok(twice.as_str()),
        "the notice, twice, to the pipe's end"
    );
}

/// A refusal of a controller's identity that names the PCI pair it read.
#[cfg(debug_assertions)]
fn pci_refusal() -> SpdkAttachError {
    SpdkAttachError::Identity(super::IdentityPart::Pci {
        read: Some((0x000a, 0x00bc)),
    })
}

/// The text of [`pci_refusal`]: the pair as four lowercase hexadecimal digits each, a colon between them. The
/// pair's halves are short, so the text holds the width of both.
#[cfg(debug_assertions)]
const PCI_REFUSAL: &str = "SpdkAttachError::Identity part=pci read=000a:00bc";

/// A refusal of a device whose record leaves a supply unsupplied, with that record.
#[cfg(debug_assertions)]
fn record_refusal() -> SpdkAttachError {
    SpdkAttachError::Unsupplied(Box::new(super::attach_tests::unsupplied_record()))
}

/// The text of [`record_refusal`]: the code, and the record on the lines that follow, its PCI pair among them.
#[cfg(debug_assertions)]
const RECORD_REFUSAL: &str = "SpdkAttachError::Unsupplied\naddress=0000:ab:1c.0 kind=hdd serial=AWS1F2E3D4C5B6A79802 nsid=1\nmodel=\"Amazon EC2 NVMe Instance Storage\" pci=1d0f:cd02 sector_size=512 capacity=68719476736\nS1 ProfileRefusal::VolatileWriteCache volatile_write_cache=true\nS2 ProfileRefusal::VolatileWriteCache sector_size=512 awupf=0 nawupf=0 namespace_atomics=false unit=none\nS3 Mechanism::SingleReach extended_host_id=false reservations=false share_fits=true shared_namespace=false attach_facts=identity,vfio-pci,device-lock,connect statement_facts=ready\nS4 SupplyRefusal::NoMechanism reading=nothing-at-attach\nverdict=refused";

/// A park that keeps a controller behind an identity refusal writes the PCI pair the refusal read with no
/// request for memory: at the park and behind a period, in a process that gives its threads none from the
/// attach's return on ([`parks_twice_where_memory_is_refused`]).
///
/// The case rejects a refusal that builds the pair's text as it writes itself: it meets the refusal of memory
/// at the park's first attempt, which ends the child.
#[cfg(debug_assertions)]
#[test]
fn a_kept_controller_s_park_writes_a_read_pci_pair_twice_with_no_memory_given() {
    exact_child::run(
        "storage::device::spdk::connect_tests::a_kept_controller_s_park_writes_a_read_pci_pair_twice_with_no_memory_given",
        DEADLINE,
        || parks_twice_where_memory_is_refused(pci_refusal, PCI_REFUSAL, false),
    );
}

/// The park of [`a_kept_controller_s_park_writes_a_read_pci_pair_twice_with_no_memory_given`] with memory given up
/// to its first wait and refused from there on: the attempt behind a period writes the pair with no request for
/// memory, as the first one did.
///
/// The case rejects a refusal that builds the pair's text as it writes itself, also where the first attempt was
/// given its memory: the second meets the refusal, which ends the child.
#[cfg(debug_assertions)]
#[test]
fn a_kept_controller_s_park_writes_a_read_pci_pair_again_with_memory_refused_behind_its_first_attempt()
 {
    exact_child::run(
        "storage::device::spdk::connect_tests::a_kept_controller_s_park_writes_a_read_pci_pair_again_with_memory_refused_behind_its_first_attempt",
        DEADLINE,
        || parks_twice_where_memory_is_refused(pci_refusal, PCI_REFUSAL, true),
    );
}

/// A park that keeps a controller behind an unsupplied record writes the record, its PCI pair among its lines,
/// with no request for memory: at the park and behind a period, in a process that gives its threads none from
/// the attach's return on ([`parks_twice_where_memory_is_refused`]).
///
/// The case rejects a record that builds the pair's text as it writes itself: it meets the refusal of memory at
/// the park's first attempt, which ends the child.
#[cfg(debug_assertions)]
#[test]
fn a_kept_controller_s_park_writes_an_unsupplied_record_twice_with_no_memory_given() {
    exact_child::run(
        "storage::device::spdk::connect_tests::a_kept_controller_s_park_writes_an_unsupplied_record_twice_with_no_memory_given",
        DEADLINE,
        || parks_twice_where_memory_is_refused(record_refusal, RECORD_REFUSAL, false),
    );
}

/// The park of [`a_kept_controller_s_park_writes_an_unsupplied_record_twice_with_no_memory_given`] with memory
/// given up to its first wait and refused from there on: the attempt behind a period writes the record with no
/// request for memory, as the first one did.
///
/// The case rejects a record that builds the pair's text as it writes itself, also where the first attempt was
/// given its memory: the second meets the refusal, which ends the child.
#[cfg(debug_assertions)]
#[test]
fn a_kept_controller_s_park_writes_an_unsupplied_record_again_with_memory_refused_behind_its_first_attempt()
 {
    exact_child::run(
        "storage::device::spdk::connect_tests::a_kept_controller_s_park_writes_an_unsupplied_record_again_with_memory_refused_behind_its_first_attempt",
        DEADLINE,
        || parks_twice_where_memory_is_refused(record_refusal, RECORD_REFUSAL, true),
    );
}

/// A park of the storage side whose timed wait the host refuses does not unwind: its loop reaches its next
/// wait. A filter answers the two sleep calls and `ppoll` of this thread with `EPERM`, as a host's system call
/// policy can, so each timed wait the park can take fails. The park's hook answers on the parked thread ahead of
/// each wait: ahead of the first it sets the word of [`WAIT`], which returns a wait on that word once, and ahead
/// of the second it ends the case by an unwind of its own. The park ends by that unwind and no other. A park
/// that waits in the standard library's sleep panics at the refused call, and that unwind would end a process
/// with the custody the park keeps. The case shows that no unwind stands between the two waits, and it shows no
/// wait there: a park that takes no wait behind the refusal passes it as well, and the third arm of
/// [`a_park_on_a_thread_the_standard_library_did_not_spawn_makes_no_thread_handle`] shows that wait.
#[test]
fn a_park_whose_wait_the_host_refuses_reaches_its_next_wait_with_no_unwind() {
    struct SecondWait;
    exact_child::run(
        "storage::device::spdk::connect_tests::a_park_whose_wait_the_host_refuses_reaches_its_next_wait_with_no_unwind",
        DEADLINE,
        || {
            refuse(libc::SYS_clock_nanosleep, libc::EPERM);
            refuse(libc::SYS_nanosleep, libc::EPERM);
            refuse(libc::SYS_ppoll, libc::EPERM);
            HELD.set(Some(Box::new(|_: &str| {
                *WAIT.0.lock().unwrap() = true;
                HELD.set(Some(Box::new(|_: &str| {
                    std::panic::resume_unwind(Box::new(SecondWait));
                })));
            })));
            let ended = std::panic::catch_unwind(|| {
                hold("a case parked its thread behind a refused wait");
            });
            let end = ended.expect_err("a park does not return");
            let told = (end.downcast_ref::<String>().map(String::as_str))
                .or_else(|| end.downcast_ref::<&str>().copied());
            assert!(
                end.is::<SecondWait>(),
                "the park unwound ahead of its second wait: {told:?}"
            );
        },
    );
}

/// A park of the storage side whose every wait the host refuses begins one wait and no second: it makes no
/// attempt at its notice behind the first. A filter answers `ppoll` and `futex` of the parking thread with
/// `EPERM`, so the park's timed wait fails and each wait on the condition of [`WAIT`] returns at once. The park's
/// hook counts its calls and sets itself again, so the count is the number of waits the park's loop has begun.
/// Behind the hook's first call the case reads the thread's processor time from its `stat` until that time has
/// risen by two clock ticks: the thread ran for that long, and the count still reads one. A park whose wait
/// returns to its loop with the word unset begins thousands of waits in that time, each behind another notice
/// with no wait between two.
#[test]
fn a_park_whose_every_wait_the_host_refuses_begins_no_second_wait() {
    use std::os::unix::fs::FileExt;
    use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

    /// The parking thread's ID, and zero until the thread has stored it.
    static TASK: AtomicI32 = AtomicI32::new(0);
    /// The calls of the park's hook so far.
    static WAITS: AtomicU32 = AtomicU32::new(0);

    fn counted(_: &str) {
        WAITS.fetch_add(1, Ordering::SeqCst);
        HELD.set(Some(Box::new(counted)));
    }

    exact_child::run(
        "storage::device::spdk::connect_tests::a_park_whose_every_wait_the_host_refuses_begins_no_second_wait",
        DEADLINE,
        || {
            // The thread runs inside its park's wait until this process ends.
            std::thread::spawn(|| {
                refuse(libc::SYS_ppoll, libc::EPERM);
                refuse(libc::SYS_futex, libc::EPERM);
                HELD.set(Some(Box::new(counted)));
                // SAFETY: `gettid` takes no argument and touches no memory of the caller.
                TASK.store(unsafe { libc::gettid() }, Ordering::SeqCst);
                hold("a case parked a thread whose every wait the host refuses");
            });
            let task = loop {
                match TASK.load(Ordering::SeqCst) {
                    0 => std::thread::yield_now(),
                    task => break task,
                }
            };
            let stat = std::fs::File::open(format!("/proc/self/task/{task}/stat"));
            let stat = stat.expect("the parking thread's stat");
            // The thread's processor time in clock ticks, in user and in kernel mode: the twelfth and the
            // thirteenth field behind the closing parenthesis of its name.
            let ticks = || {
                let mut text = [0_u8; 512];
                let read = stat.read_at(&mut text, 0).expect("the stat reads");
                let text = std::str::from_utf8(&text[..read]).expect("the stat is text");
                let fields = text.rsplit_once(')').expect("the name's end").1;
                let times = fields.split_ascii_whitespace().skip(11).take(2);
                times
                    .map(|time| time.parse::<u64>().expect("a count of ticks"))
                    .sum::<u64>()
            };
            while WAITS.load(Ordering::SeqCst) == 0 {
                std::thread::yield_now();
            }
            let began = ticks();
            while ticks() < began + 2 {
                std::thread::yield_now();
            }
            assert_eq!(
                WAITS.load(Ordering::SeqCst),
                1,
                "the waits the park's loop began while its thread ran for two clock ticks"
            );
        },
    );
}

/// Parks a thread of the storage side whose timed wait returns `result`, a value the kernel's `ppoll` gives for no
/// descriptors in no case, with every allocation of every thread refused from ahead of the park's call until the
/// park's loop has begun its second wait, and holds the park to its road through [`WAIT`].
///
/// A listener answers the thread's one `ppoll` with `result` in the kernel's place. The park's hook answers on
/// the parked thread ahead of each wait: ahead of the first it sets the word of [`WAIT`], which returns a wait
/// on that word once, and ahead of the second it reads how many of the thread's requests for memory were
/// refused, lifts the refusal and ends the case by an unwind of its own. So the refusal stands across the first
/// notice, the timed wait with its malformed result, the entry of the wait on [`WAIT`] and the second notice.
/// The park ends by that unwind and no other, one `ppoll` was made, the word reads unset again, which only
/// the wait on [`WAIT`] does to it, and neither the parked thread nor the listener's was refused a request.
///
/// A wait that builds the text of its diagnostic for the malformed result meets the refusal in an allocation
/// that cannot fail, which ends the child. The harness's own thread is the process's leader and allocates where
/// it begins its wait for the case, so the case begins once [`leader_sleeps`] has read it asleep.
#[cfg(debug_assertions)]
fn parks_behind_a_malformed_timed_wait(result: i64) {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct SecondWait;
    /// The parked thread's refused requests as its hook read them ahead of its second wait.
    static REFUSED: AtomicUsize = AtomicUsize::new(usize::MAX);

    leader_sleeps();
    let mut polls = 0_u32;
    let ended = crate::bind::tool_tests::answered_call(
        libc::SYS_ppoll,
        || {
            HELD.set(Some(Box::new(|_: &str| {
                *WAIT.0.lock().unwrap() = true;
                HELD.set(Some(Box::new(|_: &str| {
                    REFUSED.store(crate::instrument::refusals(), Ordering::SeqCst);
                    crate::instrument::refuse_every(false);
                    std::panic::resume_unwind(Box::new(SecondWait));
                })));
            })));
            crate::instrument::refuse_every(true);
            let ended = std::panic::catch_unwind(|| {
                hold("a case parked its thread behind a malformed timed wait");
            });
            crate::instrument::refuse_every(false);
            ended
        },
        |_| {
            polls += 1;
            Some(Ok(result))
        },
    );
    let listener = crate::instrument::refusals();
    let end = ended.expect_err("a park does not return");
    let told = (end.downcast_ref::<String>().map(String::as_str))
        .or_else(|| end.downcast_ref::<&str>().copied());
    assert!(
        end.is::<SecondWait>(),
        "the park unwound ahead of its second wait: {told:?}"
    );
    assert_eq!(polls, 1, "the `ppoll` calls of the park's one timed wait");
    assert!(
        !*WAIT.0.lock().unwrap(),
        "the word of the wait that the park took behind its timed wait"
    );
    assert_eq!(
        (REFUSED.load(Ordering::SeqCst), listener),
        (0, 0),
        "the refused requests for memory of the parked thread and of the listener's"
    );
}

/// A park of the storage side whose timed wait returns a count above its descriptors reaches its wait on
/// [`WAIT`] and its second notice with no memory given: the `ppoll` of a wait with no descriptor returns 5.
/// [`parks_behind_a_malformed_timed_wait`] states the case and what it rejects.
#[cfg(debug_assertions)]
#[test]
fn a_park_whose_timed_wait_returns_a_count_above_its_descriptors_waits_on_with_no_memory_given() {
    exact_child::run(
        "storage::device::spdk::connect_tests::a_park_whose_timed_wait_returns_a_count_above_its_descriptors_waits_on_with_no_memory_given",
        DEADLINE,
        || parks_behind_a_malformed_timed_wait(5),
    );
}

/// A park of the storage side whose timed wait returns a value below every error number reaches its wait on
/// [`WAIT`] and its second notice with no memory given: the `ppoll` returns -5000, which is neither a count nor
/// -1 beside an error number of the kernel's. [`parks_behind_a_malformed_timed_wait`] states the case and what
/// it rejects.
#[cfg(debug_assertions)]
#[test]
fn a_park_whose_timed_wait_returns_a_value_below_every_error_number_waits_on_with_no_memory_given()
{
    exact_child::run(
        "storage::device::spdk::connect_tests::a_park_whose_timed_wait_returns_a_value_below_every_error_number_waits_on_with_no_memory_given",
        DEADLINE,
        || parks_behind_a_malformed_timed_wait(-5000),
    );
}

/// A park leaves the bytes that the system allocator holds in use as they were, from its call to its wait, on a
/// thread that the standard library did not spawn: so it makes no thread handle there, which would stay in use
/// for the thread's life. `std::thread::park` asks for the calling thread's handle, which such a thread lacks
/// until its first call that asks for one; the library then makes the handle out of the system allocator, past
/// the global one, and a refused allocation there would end the process with the custody the park keeps.
///
/// In a child of the case's own, each arm starts a thread by the C library's `pthread_create`. The thread stores
/// its ID, sets the park's hook, waits for the case's word, reads the bytes the C library's allocator holds in
/// use, `uordblks` of `mallinfo2`, and parks. The thread sets `HELD` ahead of that count: the library registers
/// a thread-local's destructor at the thread's first use of it, in a block of the C library's, and the park
/// takes the hook from that slot; a build without `cfg(test)` holds no such slot. The
/// hook captures nothing, so its box holds no block; it sets a second hook, which captures nothing either, and
/// sets a flag as its last act. Behind the flag the case reads the thread's state, from the `stat` it opened
/// ahead of its word and into an array on its stack, until the state is `S`: nothing between the hook and the
/// park's wait sleeps, so that state is the wait. The second hook raises a flag of its own where the park's
/// loop begins another wait, and that flag is unset behind the `S`: the thread sleeps in the wait behind the
/// hook, and not in the write of a later notice to a stream that takes no more. The case then reads the count
/// again, and the two counts are equal. The case allocates nothing between them, and the harness's own thread
/// waits by then ([`leader_sleeps`]).
///
/// The arms are the park of the hosted client, the park of the storage side in its timed wait, and the park of
/// the storage side behind a timed wait that the host refuses, with `ppoll` answered `EPERM` on that thread.
/// The first and the third reject a wait in `std::thread::park` and the second a period waited in
/// `std::thread::park_timeout`: each makes the handle between the two counts, as a call for the handle anywhere
/// in the park ahead of its wait does. The third rejects as well a park that takes no wait behind the refusal:
/// its loop begins another wait at once.
///
/// A control runs ahead of each arm, on a thread that takes the arm's road to its park: its hook asks for
/// `std::thread::current()`, and the count behind that call is above the count ahead of the park's call. The
/// control fails where the count does not show the handle's block and where the road made the handle ahead of
/// the count, so no arm passes on a count that could not have risen.
///
/// The case is built for glibc, whose `mallinfo2` it reads, and without the address sanitizer. Under the thread
/// sanitizer it prints a line that opens `not run:` and returns at once. Each sanitizer's allocator stands in the C
/// library's place, so `mallinfo2` counts none of the blocks the case compares.
#[cfg(all(target_env = "gnu", not(kestrike_asan)))]
#[test]
fn a_park_on_a_thread_the_standard_library_did_not_spawn_makes_no_thread_handle() {
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};

    /// The roads to a park, by the number a thread is started with.
    const ROADS: [&str; 3] = [
        "the park of the hosted client",
        "the park of the storage side in its timed wait",
        "the park of the storage side behind a refused timed wait",
    ];
    /// The started thread's ID, and zero until the thread has stored it.
    static TASK: AtomicI32 = AtomicI32::new(0);
    /// The case's word to the started thread: park.
    static WORD: AtomicBool = AtomicBool::new(false);
    /// The count the thread read ahead of the park's call, and in a control the count its hook read behind its
    /// call for the handle.
    static COUNTS: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
    /// Set as the hook's last act.
    static HOOKED: AtomicBool = AtomicBool::new(false);
    /// Set by the second hook of the thread that `TASK` names, where its park's loop begins another wait.
    static AGAIN: AtomicBool = AtomicBool::new(false);

    fn in_use() -> usize {
        // SAFETY: `mallinfo2` takes no argument and reads the allocator's own counters.
        unsafe { libc::mallinfo2() }.uordblks
    }

    /// The second hook of a started thread. A thread of an earlier arm reaches it too, behind its period, and
    /// raises nothing.
    fn again(_: &str) {
        // SAFETY: `gettid` takes no argument and touches no memory of the caller.
        if TASK.load(Ordering::SeqCst) == unsafe { libc::gettid() } {
            AGAIN.store(true, Ordering::SeqCst);
        }
    }

    /// The start routine of a thread that the C library makes. `road` holds no address: it is twice the road's
    /// index in `ROADS`, and one more for a control.
    extern "C" fn parks(road: *mut libc::c_void) -> *mut libc::c_void {
        const WHY: &str = "a case parked a thread of the C library's making";
        let (road, control) = (road.addr() / 2, road.addr() % 2 == 1);
        if road == 2 {
            refuse(libc::SYS_ppoll, libc::EPERM);
        }
        // SAFETY: `gettid` takes no argument and touches no memory of the caller.
        TASK.store(unsafe { libc::gettid() }, Ordering::SeqCst);
        HELD.set(Some(if control {
            Box::new(|_: &str| {
                drop(std::thread::current());
                COUNTS[1].store(in_use(), Ordering::SeqCst);
                HELD.set(Some(Box::new(again)));
                HOOKED.store(true, Ordering::SeqCst);
            })
        } else {
            Box::new(|_: &str| {
                HELD.set(Some(Box::new(again)));
                HOOKED.store(true, Ordering::SeqCst);
            })
        }));
        while !WORD.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        COUNTS[0].store(in_use(), Ordering::SeqCst);
        if road == 0 { hold_once(WHY) } else { hold(WHY) }
    }

    if cfg!(kestrike_tsan) {
        eprintln!(
            "not run: ThreadSanitizer's allocator stands in the C library's place, so `mallinfo2` counts none of \
             the blocks the case compares"
        );
        return;
    }
    exact_child::run(
        "storage::device::spdk::connect_tests::a_park_on_a_thread_the_standard_library_did_not_spawn_makes_no_thread_handle",
        DEADLINE,
        || {
            leader_sleeps();
            for (road, name) in ROADS.iter().enumerate() {
                for control in [true, false] {
                    TASK.store(0, Ordering::SeqCst);
                    WORD.store(false, Ordering::SeqCst);
                    HOOKED.store(false, Ordering::SeqCst);
                    AGAIN.store(false, Ordering::SeqCst);
                    let number = std::ptr::without_provenance_mut(road * 2 + usize::from(control));
                    let mut thread = std::mem::MaybeUninit::uninit();
                    // SAFETY: `thread` is writable storage for one thread handle, the attributes are the
                    // defaults, and `parks` reads its argument as a number and never returns.
                    let made = unsafe {
                        libc::pthread_create(thread.as_mut_ptr(), std::ptr::null(), parks, number)
                    };
                    assert_eq!(made, 0, "premise: the thread starts");
                    let task = loop {
                        match TASK.load(Ordering::SeqCst) {
                            0 => std::thread::yield_now(),
                            task => break task,
                        }
                    };
                    let stat = std::fs::File::open(format!("/proc/self/task/{task}/stat"));
                    let stat = stat.expect("the started thread's stat");
                    WORD.store(true, Ordering::SeqCst);
                    while !HOOKED.load(Ordering::SeqCst) {
                        std::thread::yield_now();
                    }
                    while !AGAIN.load(Ordering::SeqCst) && !sleeps(&stat) {
                        std::thread::yield_now();
                    }
                    assert!(
                        !AGAIN.load(Ordering::SeqCst),
                        "{name}: the park's loop began another wait behind its hook and did not stay in its wait"
                    );
                    let ahead = COUNTS[0].load(Ordering::SeqCst);
                    if control {
                        let handled = COUNTS[1].load(Ordering::SeqCst);
                        assert!(
                            handled > ahead,
                            "{name}, the control: the count shows no block of a handle made in the hook: {ahead} ahead of the park's call and {handled} behind the hook's call for a handle"
                        );
                    } else {
                        assert_eq!(
                            in_use(),
                            ahead,
                            "{name}: the bytes in use at the park's wait and ahead of its call"
                        );
                    }
                }
            }
        },
    );
}

/// A park on a cold thread leaves the bytes that the C library's allocator holds in use as they were, from its
/// call to its first wait: a thread that the standard library did not spawn, that set no hook of the cases and
/// asked the C library for no memory before. The park looks at its two hooks of a test build, `SCRIPTED_PARK` and
/// `HELD`, which are thread-locals with a destructor: the standard library registers such a destructor at the
/// thread's first use of the slot, through the C library, in a block of the C library's allocator and past the
/// global one, and a cold thread's first block brings the thread's share of that allocator with it. A refusal
/// there ends the process with the custody the park keeps, and no case that refuses the global allocator sees
/// it.
///
/// In a child of the case's own, with descriptor 2 led into a pipe, each arm starts a thread by the C library's
/// `pthread_create`. The thread stores its ID, waits for the case's word, reads the bytes the C library's
/// allocator holds in use, `uordblks` of `mallinfo2`, and parks; it touches no thread-local with a destructor
/// and sets no hook. The case reads the pipe until it ends with the arm's whole notice, and then reads the
/// thread's state, from the `stat` it opened ahead of its word, until the state is `S`: nothing between the
/// notice's last write and the park's wait sleeps, so that state is the wait. The state is a sample and no
/// handshake, since a cold thread has no hook to answer with. The case then reads the count again, and the two
/// counts are equal. The case allocates nothing between them, and the harness's own thread waits by then
/// ([`leader_sleeps`]).
///
/// The arms are the park of the hosted client and the park of the storage side in its timed wait. Each rejects
/// a park that looks at a hook's slot on a thread that set none: the slot's first use registers its destructor
/// between the two counts.
///
/// A control runs ahead of the arms: a thread of the same making reads the count, uses a thread-local with a
/// destructor of the case's own for the first time and reads the count again, and the second count is above the
/// first. The control fails where the count does not show the block of a registration, so no arm passes on a
/// count that could not have risen.
///
/// The case is built for glibc, whose `mallinfo2` it reads, and without the address sanitizer. Under the thread
/// sanitizer it is listed as ignored with its reason. Each sanitizer's allocator stands in the C library's
/// place, so `mallinfo2` counts none of the blocks the case compares.
#[cfg(all(target_env = "gnu", not(kestrike_asan)))]
#[cfg_attr(
    kestrike_tsan,
    ignore = "ThreadSanitizer's allocator stands in the C library's place, so mallinfo2 counts none of the blocks the case compares"
)]
#[test]
fn a_park_on_a_cold_thread_that_set_no_hook_takes_no_block_of_the_c_library_up_to_its_first_wait() {
    use std::io::Read;
    use std::os::fd::AsFd;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};

    /// The roads to a park, by the number a thread is started with, and what each parks behind.
    const ROADS: [(&str, &str); 2] = [
        (
            "the park of the hosted client",
            "a case parked a cold thread as the hosted client parks",
        ),
        (
            "the park of the storage side in its timed wait",
            "a case parked a cold thread as the storage side parks",
        ),
    ];
    /// The control's number.
    const CONTROL: usize = ROADS.len();
    /// The started thread's ID, and zero until the thread has stored it.
    static TASK: AtomicI32 = AtomicI32::new(0);
    /// The case's word to the started thread: go on.
    static WORD: AtomicBool = AtomicBool::new(false);
    /// The count the thread read ahead of the park's call, and in the control the count behind its first use of
    /// `PLANTED`.
    static COUNTS: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

    thread_local! {
        /// The control's slot: a thread-local with a destructor, as the park's two hooks are.
        static PLANTED: std::cell::RefCell<Option<Box<u8>>> = const { std::cell::RefCell::new(None) };
    }

    fn in_use() -> usize {
        // SAFETY: `mallinfo2` takes no argument and reads the allocator's own counters.
        unsafe { libc::mallinfo2() }.uordblks
    }

    /// The start routine of a thread that the C library makes. `road` holds no address: it is the road's index
    /// in `ROADS`, or `CONTROL`. The control returns; a road's thread parks for the life of the process.
    extern "C" fn parks(road: *mut libc::c_void) -> *mut libc::c_void {
        // SAFETY: `gettid` takes no argument and touches no memory of the caller.
        TASK.store(unsafe { libc::gettid() }, Ordering::SeqCst);
        while !WORD.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        COUNTS[0].store(in_use(), Ordering::SeqCst);
        match road.addr() {
            CONTROL => {
                drop(PLANTED.take());
                COUNTS[1].store(in_use(), Ordering::SeqCst);
                std::ptr::null_mut()
            }
            0 => hold_once(ROADS[0].1),
            road => hold(ROADS[road].1),
        }
    }

    /// Starts a thread of the C library's making on `road` and returns its handle once it has stored its ID.
    fn started(road: usize) -> libc::pthread_t {
        TASK.store(0, Ordering::SeqCst);
        WORD.store(false, Ordering::SeqCst);
        let mut thread = std::mem::MaybeUninit::uninit();
        let number = std::ptr::without_provenance_mut(road);
        // SAFETY: `thread` is writable storage for one thread handle, the attributes are the defaults, and
        // `parks` reads its argument as a number.
        let made =
            unsafe { libc::pthread_create(thread.as_mut_ptr(), std::ptr::null(), parks, number) };
        assert_eq!(made, 0, "premise: the thread starts");
        while TASK.load(Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }
        // SAFETY: `pthread_create` returned 0, so it wrote the handle.
        unsafe { thread.assume_init() }
    }

    exact_child::run(
        "storage::device::spdk::connect_tests::a_park_on_a_cold_thread_that_set_no_hook_takes_no_block_of_the_c_library_up_to_its_first_wait",
        DEADLINE,
        || {
            leader_sleeps();
            let control = started(CONTROL);
            WORD.store(true, Ordering::SeqCst);
            // SAFETY: `control` is the handle of a joinable thread that nothing else joins, and a null second
            // argument asks for no return value.
            let joined = unsafe { libc::pthread_join(control, std::ptr::null_mut()) };
            assert_eq!(joined, 0, "premise: the control's thread ends");
            let (ahead, behind) = (
                COUNTS[0].load(Ordering::SeqCst),
                COUNTS[1].load(Ordering::SeqCst),
            );
            assert!(
                behind > ahead,
                "the control: the count shows no block of a thread-local's registration: {ahead} ahead of the slot's first use and {behind} behind it"
            );
            let notices = ROADS.map(|(_, why)| {
                format!(
                    "kestrike: {why}; custody stays held until the host is contained\nkestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n"
                )
            });
            let (mut reader, writer) = std::io::pipe().expect("a pipe for standard error");
            let read = exact_child::on_standard_error(writer.as_fd(), || {
                let mut counts = [(0, 0, false); ROADS.len()];
                for (road, notice) in notices.iter().enumerate() {
                    let thread = started(road);
                    // SAFETY: `thread` is the handle of a joinable thread that nothing else joins or detaches.
                    let detached = unsafe { libc::pthread_detach(thread) };
                    assert_eq!(detached, 0, "premise: the thread is detached");
                    let task = TASK.load(Ordering::SeqCst);
                    let stat = std::fs::File::open(format!("/proc/self/task/{task}/stat"));
                    let stat = stat.expect("the started thread's stat");
                    let mut written = [0_u8; 4096];
                    let mut kept = 0;
                    WORD.store(true, Ordering::SeqCst);
                    while !written[..kept].ends_with(notice.as_bytes()) && kept < written.len() {
                        match reader.read(&mut written[kept..]) {
                            Ok(read) if read > 0 => kept += read,
                            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                            _ => break,
                        }
                    }
                    let noticed = written[..kept].ends_with(notice.as_bytes());
                    while noticed && !sleeps(&stat) {
                        std::thread::yield_now();
                    }
                    counts[road] = (COUNTS[0].load(Ordering::SeqCst), in_use(), noticed);
                }
                counts
            });
            let counts = read.expect("the arms ran");
            for ((name, _), (ahead, at_wait, noticed)) in ROADS.iter().zip(counts) {
                assert!(
                    noticed,
                    "{name}: descriptor 2 holds the park's whole notice"
                );
                assert_eq!(
                    at_wait, ahead,
                    "{name}: the bytes in use at the park's first wait and ahead of its call"
                );
            }
        },
    );
}

/// Instance metadata that rewrites the mappings file to `other` when asked for the availability zone, which the
/// admission reads after it took the mapped volume from the file.
struct Remapping {
    path: PathBuf,
    other: Mappings,
}

impl Metadata for Remapping {
    fn get(&self, path: &str) -> std::io::Result<String> {
        if path == "placement/availability-zone" {
            self.other.write(&self.path)?;
        }
        Placement.get(path)
    }
}

#[derive(Clone, Copy, Debug)]
enum Locks {
    Held,
    Free,
}

type Rewrite = (&'static str, fn(&mut NvmeBinding));

const VOLUME: Rewrite = ("volume with its serial", |nvme| {
    nvme.volume = "vol-0fedcba9876543210".into();
    nvme.serial = "vol0fedcba9876543210".into();
});

const VOLUME_ALONE: Rewrite = ("volume", |nvme| {
    nvme.volume = "vol-0fedcba9876543210".into();
});

const INSTANCE_PAIR: Rewrite = ("hdd on 1d0f:cd02", |nvme| {
    (nvme.kind, nvme.pci) = (crate::bind::DeviceKind::Hdd, (0x1d0f, 0xcd02));
});

const FIELDS: [Rewrite; 7] = [
    ("address", |nvme| nvme.bdf = "0000:ab:10.2".into()),
    ("nsid", |nvme| nvme.nsid += 1),
    ("sector size", |nvme| nvme.sector_size = 4096),
    ("capacity", |nvme| nvme.capacity += 4096),
    ("serial", |nvme| nvme.serial = "AWS1234567890ABCDEF0".into()),
    ("original driver", |nvme| {
        nvme.original_driver = "nvme-other".into();
    }),
    ("original override", |nvme| {
        nvme.original_override = Some("nvme".into());
    }),
];

pub(super) fn held_device_lock(setup: &Setup, bdf: &str) -> crate::bind::DeviceLock {
    let locks = setup
        .host()
        .under_root(std::path::Path::new(crate::bind::DEVICE_LOCKS));
    crate::bind::DeviceLock::acquire(&locks, bdf).expect("the test holds the device lock")
}

pub(super) fn lock_entry_stands(setup: &Setup, bdf: &str) -> bool {
    let entry = setup
        .host()
        .under_root(std::path::Path::new(crate::bind::DEVICE_LOCKS))
        .join(format!("{bdf}.lock"));
    match std::fs::symlink_metadata(&entry) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => panic!("{}: {error}", entry.display()),
    }
}

fn fresh_over(
    setup: &Setup,
    other: Mappings,
    registration: &mut ArenaRegistration<'_>,
) -> Result<(), SpdkAttachError> {
    let racing = Remapping {
        path: setup.state.join("mappings"),
        other,
    };
    let connected = connect_fresh::<Scripted>(
        setup.host(),
        &setup.lock,
        &racing,
        registration,
        CONFIG,
        limits(),
    );
    match connected {
        Ok(_) => Ok(()),
        Err(ConnectError::Attach(refusal)) => Err(refusal),
        Err(other) => panic!("the fresh connect: {other:?}"),
    }
}

fn restart_over(
    setup: &Setup,
    other: Mappings,
    registration: &mut ArenaRegistration<'_>,
) -> Result<(), SpdkAttachError> {
    let record = setup.lock.local().unwrap();
    let path = setup.state.join("mappings");
    BETWEEN_RESTART_READS.set(Some(Box::new(move || other.write(&path).unwrap())));
    let refused = SpdkDisk::<Scripted>::attach_restart(
        setup.host(),
        &setup.lock,
        registration,
        CONFIG,
        record,
        limits(),
    )
    .map(drop);
    let left = BETWEEN_RESTART_READS.take();
    assert!(
        left.is_none(),
        "the restart ran the rewrite between its two reads"
    );
    refused
}

fn rewritten_refuses_binding(
    setup: &Setup,
    locks: Locks,
    (name, rewrite): Rewrite,
    connect: fn(&Setup, Mappings, &mut ArenaRegistration<'_>) -> Result<(), SpdkAttachError>,
) {
    let admitted = setup.lock.mappings().unwrap().nvme.unwrap();
    let mut other = setup.lock.mappings().unwrap();
    rewrite(other.nvme.as_mut().unwrap());
    let expected = other.nvme.clone().unwrap();
    assert_ne!(admitted, expected, "{name}: the rewrite changes the entry");
    let mut addresses = vec![admitted.bdf.clone()];
    if expected.bdf != admitted.bdf {
        bind_driver(setup.host(), &expected.bdf, crate::bind::VFIO);
        addresses.push(expected.bdf.clone());
    }
    let held: Vec<crate::bind::DeviceLock> = match locks {
        Locks::Held => addresses
            .iter()
            .map(|address| held_device_lock(setup, address))
            .collect(),
        Locks::Free => {
            for address in &addresses {
                assert!(
                    !lock_entry_stands(setup, address),
                    "{name}: {address} has a lock entry before the connect"
                );
            }
            Vec::new()
        }
    };
    let (env, arena) = (
        Environment::detached(),
        crate::storage::gate_fixture::arena(),
    );
    let mut registration = registration_tests::registered(&env, &arena);
    let refused = connect(setup, other, &mut registration);
    assert_eq!(
        setup.lock.mappings().unwrap().nvme.unwrap(),
        expected,
        "{name}: the mappings file holds the rewritten entry at the connect's read"
    );
    assert_eq!(
        refused,
        Err(SpdkAttachError::Authority(AdmissionError::Binding)),
        "{name} {locks:?}: the refusal precedes the device lock"
    );
    assert!(
        SCRIPT.with_borrow(|script| script.connected.is_none()),
        "{name} {locks:?}: the refusal precedes the native connect"
    );
    for address in &addresses {
        assert!(
            !super::disk::attached().contains(address),
            "{name} {locks:?}: {address} stays out of the attached set"
        );
    }
    drop(held);
    if let Locks::Free = locks {
        for address in &addresses {
            assert!(
                !lock_entry_stands(setup, address),
                "{name}: the connect made {address}'s lock entry ahead of its refusal"
            );
            drop(held_device_lock(setup, address));
            assert!(
                lock_entry_stands(setup, address),
                "{name}: an acquisition of {address} makes the entry the case looks for"
            );
        }
    }
}

fn instance_bound(bdf: &str) -> Setup {
    let nvme = (crate::bind::DeviceKind::Nvme, (0x1d0f, 0xcd01));
    bound_as(bdf, None, Some(nvme))
}

/// If the mapped volume changes after admission, `connect_fresh` returns `Binding` before taking the device lock or
/// attempting the native connect.
#[test]
fn a_mappings_file_rewritten_after_the_admission_refuses_binding_before_the_connect() {
    in_child(
        "a_mappings_file_rewritten_after_the_admission_refuses_binding_before_the_connect",
        || {
            for locks in [Locks::Held, Locks::Free] {
                let setup = bound("0000:ab:15.0");
                rewritten_refuses_binding(&setup, locks, VOLUME, fresh_over);
            }
        },
    );
}

#[test]
fn a_mappings_file_remapped_to_another_reach_after_the_admission_refuses_binding_before_the_connect()
 {
    in_child(
        "a_mappings_file_remapped_to_another_reach_after_the_admission_refuses_binding_before_the_connect",
        || {
            let _selected = crate::storage::device::assume_label(crate::bind::DeviceKind::Nvme);
            let reaches: [Rewrite; 4] = [
                ("ebs on 1d0f:8061", |nvme| {
                    (nvme.kind, nvme.pci) = (crate::bind::DeviceKind::Ebs, (0x1d0f, 0x8061));
                }),
                ("hdd on 1d0f:8061", |nvme| {
                    (nvme.kind, nvme.pci) = (crate::bind::DeviceKind::Hdd, (0x1d0f, 0x8061));
                }),
                ("kind", |nvme| nvme.kind = crate::bind::DeviceKind::Hdd),
                ("pci", |nvme| nvme.pci = (0x1d0f, 0xcd02)),
            ];
            for rewrite in reaches {
                for locks in [Locks::Held, Locks::Free] {
                    let setup = instance_bound("0000:ab:10.0");
                    rewritten_refuses_binding(&setup, locks, rewrite, fresh_over);
                }
            }
        },
    );
}

#[test]
fn a_mappings_file_remapped_to_another_device_of_the_same_reach_refuses_binding_before_the_connect()
{
    in_child(
        "a_mappings_file_remapped_to_another_device_of_the_same_reach_refuses_binding_before_the_connect",
        || {
            let _selected = crate::storage::device::assume_label(crate::bind::DeviceKind::Nvme);
            for rewrite in [VOLUME_ALONE, INSTANCE_PAIR].into_iter().chain(FIELDS) {
                for locks in [Locks::Held, Locks::Free] {
                    let setup = instance_bound("0000:ab:10.1");
                    rewritten_refuses_binding(&setup, locks, rewrite, fresh_over);
                }
            }
        },
    );
}

/// If the device entry changes between the restart's read and the connect's read, the connect returns `Binding`
/// before taking the device lock or attempting the native connect.
#[test]
fn a_mappings_file_rewritten_after_the_restart_read_refuses_binding_before_the_connect() {
    in_child(
        "a_mappings_file_rewritten_after_the_restart_read_refuses_binding_before_the_connect",
        || {
            let _selected = crate::storage::device::assume_label(crate::bind::DeviceKind::Nvme);
            let entry: [Rewrite; 2] = [
                VOLUME,
                ("nvme on 1d0f:cd01", |nvme| {
                    (nvme.kind, nvme.pci) = (crate::bind::DeviceKind::Nvme, (0x1d0f, 0xcd01));
                }),
            ];
            for rewrite in entry.into_iter().chain(FIELDS) {
                for locks in [Locks::Held, Locks::Free] {
                    let setup = bound("0000:ab:10.3");
                    rewritten_refuses_binding(&setup, locks, rewrite, restart_over);
                }
            }
            for rewrite in [VOLUME_ALONE, INSTANCE_PAIR] {
                for locks in [Locks::Held, Locks::Free] {
                    let setup = instance_bound("0000:ab:10.4");
                    rewritten_refuses_binding(&setup, locks, rewrite, restart_over);
                }
            }
        },
    );
}

#[test]
fn a_restart_over_a_mappings_file_of_another_instance_or_boot_refuses_stale_before_the_connect() {
    in_child(
        "a_restart_over_a_mappings_file_of_another_instance_or_boot_refuses_stale_before_the_connect",
        || {
            type Aged = (&'static str, fn(&mut Mappings));
            let stale: [Aged; 2] = [
                ("instance", |mappings| {
                    mappings.instance = "i-0fedcba9876543210".into();
                }),
                ("boot", |mappings| {
                    mappings.boot = "6f2a9a1c-0000-4000-8000-000000000002".into();
                }),
            ];
            for (name, age) in stale {
                let bdf = "0000:ab:10.5";
                let setup = bound(bdf);
                let record = setup.lock.local().unwrap();
                let mut written = setup.lock.mappings().unwrap();
                let current = written.clone();
                age(&mut written);
                assert_ne!(written, current, "{name}");
                written.write(&setup.state.join("mappings")).unwrap();
                let _held = held_device_lock(&setup, bdf);
                let (env, arena) = (
                    Environment::detached(),
                    crate::storage::gate_fixture::arena(),
                );
                let mut registration = registration_tests::registered(&env, &arena);
                let refused = SpdkDisk::<Scripted>::attach_restart(
                    setup.host(),
                    &setup.lock,
                    &mut registration,
                    CONFIG,
                    record,
                    limits(),
                )
                .map(drop);
                assert_eq!(
                    refused,
                    Err(SpdkAttachError::Stale),
                    "{name}: the restart's own read refuses a stale mappings file as the connect's read does"
                );
                assert!(
                    SCRIPT.with_borrow(|script| script.connected.is_none()),
                    "{name}: the refusal precedes the native connect"
                );
                assert!(!super::disk::attached().contains(bdf), "{name}");
            }
        },
    );
}
