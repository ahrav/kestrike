//! The withheld attach, the install of an authority on it and the stop of what an end hands back, over the
//! scripted native layer and a state directory of the case's own.
//!
//! Each case binds a scripted controller (`connect_tests::bound`): a state directory with a host key, a signed
//! assignment, a mappings file and the fresh owner's local record, and a controller that reads ready once. The
//! case attaches it withheld from the inventory it read, maps and verifies the registration as the dataplane's
//! start does behind the caller's attach, and runs the stage's check. The scripted controller holds the identifier
//! a Set Features gave it, so a Get Features behind an install reads what the install set.

use std::path::Path;
use std::time::Duration;

use super::attach_tests::CONFIG;
use super::checks::ListVerdict;
use super::connect::{ConnectError, Unready};
use super::connect_tests::{bound, reservation_calls};
use super::disk::{BoundClaim, HostIdFailure, SpdkAttachError, SpdkConfig, SpdkDisk, attached};
use super::disk_tests::{Call, SCRIPT, Scripted, calls, ready_masks};
use super::withheld::{Handed, Pending, StopCause};
use crate::bind::authority_tests::{Placement, Setup};
use crate::bind::{DEVICE_LOCKS, DeviceLock, INSTANCE_MARK, InstanceMark};
use crate::failover::admission::AdmissionError;
use crate::failover::evidence::Pair;
use crate::failover::record::LocalRecord;
use crate::failover::restart::LocalSource;
use crate::native::{ArenaRegistration, Environment, registration_tests};
use crate::storage::device::disk::{CommandToken, DmaRange};
use crate::storage::gate_fixture::{Ticking, foreign, limits};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    BufferArena, DeviceRange, Disk, Fenced, PoolKind, QuiesceStatus, RefusalReason,
    ReservationCommand, SubmitRefusal,
};

const PATIENCE: Duration = Duration::from_secs(5);

/// The mark of the bound instance that each case's device entry carries and its host shows for the function.
const MARK: u64 = 0x5eed;

/// Writes the mark the scripted host shows for the function at `bdf`.
fn stamp_mark(host: &crate::bind::Host, bdf: &str, mark: u64) {
    std::fs::write(host.pci(bdf).join(INSTANCE_MARK), format!("{mark}\n")).unwrap();
}

/// A bound scripted controller with the environment and the arena of one case.
struct Rig {
    setup: Setup,
    env: Environment,
    arena: BufferArena<TestPlatform>,
}

fn rig(bdf: &str) -> Rig {
    let setup = bound(bdf);
    stamp_mark(setup.host(), bdf, MARK);
    SCRIPT.with_borrow_mut(|script| {
        script.feature_host_id = [0; 16];
        script.registers.push_back(ready_masks());
    });
    Rig {
        setup,
        env: Environment::detached(),
        arena: crate::storage::gate_fixture::arena(),
    }
}

impl Rig {
    /// The bound claim of the device entry the locked mappings file holds, whose bind recorded `mark`: what the
    /// caller's stage takes ahead of its environment and gives its attach.
    fn claim(&self, mark: Option<InstanceMark>) -> Result<BoundClaim, SpdkAttachError> {
        let entry = self.setup.lock.mappings().unwrap().nvme.unwrap();
        BoundClaim::acquire(self.setup.host(), &entry, mark)
    }

    /// The withheld attach from the inventory the locked mappings file holds, under the bound claim of its entry,
    /// whose mark the case's host shows, over `registration`.
    fn attach<'l>(
        &'l self,
        registration: &mut ArenaRegistration<'_>,
    ) -> Result<Pending<'l, Scripted>, SpdkAttachError> {
        self.attach_under(registration, CONFIG)
    }

    /// [`attach`](Self::attach) under `config`, which the install's commands run under as well.
    fn attach_under<'l>(
        &'l self,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
    ) -> Result<Pending<'l, Scripted>, SpdkAttachError> {
        let claim = self.claim(Some(InstanceMark::of(MARK)))?;
        let inventory = self.setup.lock.mappings().unwrap();
        let host = self.setup.host();
        Pending::attach(
            host,
            &self.setup.lock,
            registration,
            config,
            &inventory,
            (limits(), claim),
        )
    }

    /// The attach, the registration's map and verify behind it, and the stage's check.
    fn checked<'l>(&'l self, registration: &mut ArenaRegistration<'_>) -> Pending<'l, Scripted> {
        self.checked_under(registration, CONFIG)
    }

    /// [`checked`](Self::checked) with the attach under `config`.
    fn checked_under<'l>(
        &'l self,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
    ) -> Pending<'l, Scripted> {
        let mut pending = self.attach_under(registration, config).unwrap();
        registration.map().unwrap();
        registration.verify().unwrap();
        pending.check(registration).unwrap();
        pending
    }

    /// The local record the state directory holds.
    fn local(&self) -> LocalRecord {
        self.setup.lock.local().unwrap()
    }
}

/// Stops what was handed back, gives the proof to `registration`, undoes it and detaches the controller: the
/// proven release, in the order the dataplane's release runs its stages.
fn released(handed: Handed<'_, '_, Scripted>, mut registration: ArenaRegistration<'_>) {
    let mut stopped = handed
        .stop(PATIENCE)
        .unwrap_or_else(|unproven| panic!("the stop stayed unproven: {}", unproven.cause));
    let proof = stopped.proof().expect("a proven stop holds its proof once");
    assert!(stopped.proof().is_none(), "the proof is handed over once");
    registration.device_stopped(proof).unwrap();
    let undone = registration_tests::undone(registration);
    assert!(stopped.detach(&undone).is_ok());
}

/// The read of 4 KiB at the volume's start that `disk` answers, by its refusal's reason.
fn read(disk: &mut SpdkDisk<'_, Scripted>, memory: DmaRange) -> Result<(), RefusalReason> {
    let device = DeviceRange::new(0, memory.byte_len()).unwrap();
    // SAFETY: a refused command keeps the buffer with the caller, and the scripted layer never touches an accepted
    // one's memory outside its medium model; the buffer outlives the driver's stop.
    unsafe { disk.submit_read(CommandToken::from_raw(7), device, memory) }
        .map_err(|refusal| refusal.reason)
}

fn write(disk: &mut SpdkDisk<'_, Scripted>, memory: DmaRange) -> Result<(), RefusalReason> {
    let device = DeviceRange::new(0, memory.byte_len()).unwrap();
    // SAFETY: as for `read`.
    unsafe { disk.submit_write(CommandToken::from_raw(8), device, memory) }
        .map_err(|refusal| refusal.reason)
}

/// Whether the scripted layer logged a command that carries a host identifier, a reservation command or a submit
/// on the I/O queue.
fn commanded() -> bool {
    let barred = [
        Call::GetFeature,
        Call::SetFeature,
        Call::Register,
        Call::Report,
        Call::Acquire,
        Call::Submit,
        Call::LogPage,
        Call::ChangedList,
    ];
    calls().iter().any(|call| barred.contains(call))
}

#[test]
fn the_withheld_attach_connects_with_both_host_identifiers_zero_and_commands_nothing_behind_the_connect()
 {
    let rig = rig("0000:b7:01.0");
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    let connected = SCRIPT.with_borrow(|script| {
        let extended = script.connected.as_ref().map(|(extended, _)| *extended);
        (script.connected_host_id, extended)
    });
    assert_eq!(connected, (Some([0; 8]), Some([0; 16])));
    assert_eq!(
        calls()
            .iter()
            .filter(|call| **call == Call::Connect)
            .count(),
        1
    );
    assert!(
        calls().contains(&Call::AllocQpair) && !commanded(),
        "the attach allocates its qpair and sends no identifier, reservation or medium command: {:?}",
        calls()
    );
    assert_eq!(pending.acceptance().identity().address, "0000:b7:01.0");
    assert_eq!(registration.devices(), 1, "one controller lease");
    let entry = rig.setup.lock.mappings().unwrap().nvme.unwrap();
    assert!(
        matches!(
            super::disk::DeviceClaim::acquire(rig.setup.host(), &entry),
            Err(SpdkAttachError::DeviceLock(_))
        ),
        "the pending controller holds its address's device lock"
    );
    let disk = pending.into_disk();
    assert!(disk.medium_withheld());
    let ([data, reservations], pair) = disk.gates();
    assert_eq!(
        (data, reservations, pair),
        (None, Some(registration.range()), false),
        "the check recorded the registration's range for the reservation gate, and nothing else"
    );
    released(Handed::Driver(disk), registration);
    assert!(!attached().contains("0000:b7:01.0"));
    assert!(
        super::disk::DeviceClaim::acquire(rig.setup.host(), &entry).is_ok(),
        "the detach released the device lock"
    );
}

/// The recorded address holds another device: the device ID the host reads there is not the recorded one, as
/// where another function bound to `vfio-pci` took the address of a volume that went away, with the mappings
/// file unchanged. The withheld attach's claim, which its caller takes ahead of its environment, and the
/// standing attach under an authority, which claims at its connect, each refuse with the pair the host read,
/// under the device lock: the call log holds no connect, the address is not marked attached, and the device
/// lock is free behind the refusal. A compare that came behind the connect would have reset the other device
/// first.
#[test]
fn an_attach_at_an_address_that_another_device_took_refuses_ahead_of_its_connect() {
    use super::attach_tests::stamp_pci;
    use crate::storage::IdentityPart;
    const CHANGED_DEVICE: u16 = 0x0011;
    for (bdf, withheld) in [("0000:b9:01.0", true), ("0000:b9:02.0", false)] {
        let rig = rig(bdf);
        let entry = rig.setup.lock.mappings().unwrap().nvme.unwrap();
        let other = (entry.pci.0, CHANGED_DEVICE);
        assert_ne!(entry.pci, other, "premise: another device ID");
        let locks = rig.setup.host().under_root(Path::new(DEVICE_LOCKS));
        stamp_pci(rig.setup.host(), bdf, other);
        let mut registration = match withheld {
            true => registration_tests::registered(&rig.env, &rig.arena),
            false => registration_tests::ready(&rig.env, &rig.arena),
        };
        let refused = if withheld {
            rig.attach(&mut registration).err()
        } else {
            SpdkDisk::<Scripted>::attach(
                rig.setup.host(),
                &rig.setup.lock,
                &Placement,
                &mut registration,
                CONFIG,
                limits(),
            )
            .err()
        };
        assert_eq!(
            refused,
            Some(SpdkAttachError::Identity(IdentityPart::Pci {
                read: Some(other)
            })),
            "{bdf}"
        );
        assert!(
            !calls().contains(&Call::Connect),
            "{bdf}: no connect: {:?}",
            calls()
        );
        assert!(!attached().contains(bdf), "{bdf}");
        assert_eq!(registration.devices(), 0, "{bdf}: no controller lease");
        assert!(
            DeviceLock::acquire(&locks, bdf).is_ok(),
            "{bdf}: the refusal released the device lock"
        );
    }
}

/// The withheld attach's claim holds the function at the recorded address to the instance its entry's bind bound,
/// ahead of the environment and of every probe, reset and connect. Under an unchanged mapping, instance, boot,
/// address and PCI pair the function is another volume of the same model, as where a volume was replaced at its
/// address within one boot: the host shows another mark for it, and its controller would answer the Identify
/// with another serial. The claim refuses with `Identity(Instance)`: the serial's check stands behind the
/// connect, which would have reset the other volume's controller first. A function that shows no mark is
/// refused the same way, and an entry that carries no mark, as every entry read from a mappings file does, is
/// refused ahead of the device lock. Behind each refusal the scripted layer logged no call, the address is not
/// marked attached and the device lock is free; the withheld attach takes no other claim, so no attach follows.
/// An entry whose mark the function shows is claimed and connects, as every other case of this file does.
#[test]
fn the_withheld_attach_refuses_a_function_it_cannot_hold_to_the_bound_instance() {
    use super::attach_tests::script_controller;
    use crate::storage::IdentityPart;
    /// The serial of the volume that took the address.
    const REPLACEMENT: &str = "vol0fedcba9876543210";
    /// A row: the address, its name, the mark the entry carries, the mark the host shows, and the refusal.
    type Row = (
        &'static str,
        &'static str,
        Option<u64>,
        Option<u64>,
        IdentityPart,
    );
    let rows: [Row; 3] = [
        (
            "0000:b9:03.0",
            "another volume at the address",
            Some(MARK),
            Some(MARK + 1),
            IdentityPart::Instance,
        ),
        (
            "0000:b9:04.0",
            "a function that shows no mark",
            Some(MARK),
            None,
            IdentityPart::Instance,
        ),
        (
            "0000:b9:05.0",
            "an entry that carries no mark",
            None,
            Some(MARK),
            IdentityPart::Unmarked,
        ),
    ];
    for (bdf, what, recorded, shown, part) in rows {
        let rig = rig(bdf);
        let entry = rig.setup.lock.mappings().unwrap().nvme.unwrap();
        match shown {
            Some(mark) => stamp_mark(rig.setup.host(), bdf, mark),
            None => std::fs::remove_file(rig.setup.host().pci(bdf).join(INSTANCE_MARK)).unwrap(),
        }
        script_controller(REPLACEMENT, 9);
        let refused = rig.claim(recorded.map(InstanceMark::of)).err();
        assert_eq!(refused, Some(SpdkAttachError::Identity(part)), "{what}");
        assert!(
            calls().is_empty(),
            "{what}: no probe, no reset and no connect: {:?}",
            calls()
        );
        assert!(!attached().contains(bdf), "{what}");
        assert!(
            super::disk::DeviceClaim::acquire(rig.setup.host(), &entry).is_ok(),
            "{what}: the device lock is free behind the refusal"
        );
    }
}

#[test]
fn a_pending_driver_refuses_every_read_ahead_of_the_native_layer() {
    let rig = rig("0000:b7:02.0");
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let mut disk = rig.checked(&mut registration).into_disk();
    let buffer = rig.arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(buffer.range(4096).unwrap());
    assert!(
        disk.gates().0[0].is_some(),
        "premise: with a data range recorded, the withheld medium alone stands ahead of the native layer"
    );
    let logged = calls().len();
    assert_eq!(
        read(&mut disk, buffer.range(4096).unwrap()),
        Err(RefusalReason::NotVerified)
    );
    assert_eq!(calls().len(), logged, "the refusal makes no native call");
    released(Handed::Driver(disk), registration);
}

#[test]
fn a_pending_driver_refuses_every_write_ahead_of_the_native_layer() {
    let rig = rig("0000:b7:03.0");
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let mut disk = rig.checked(&mut registration).into_disk();
    let buffer = rig.arena.acquire(PoolKind::ReceiveWrite).unwrap();
    disk.mark_verified(buffer.range(4096).unwrap());
    assert!(
        disk.gates().0[0].is_some(),
        "premise: with a data range recorded, the withheld medium alone stands ahead of the native layer"
    );
    let logged = calls().len();
    assert_eq!(
        write(&mut disk, buffer.range(4096).unwrap()),
        Err(RefusalReason::NotVerified)
    );
    assert_eq!(calls().len(), logged, "the refusal makes no native call");
    assert!(SCRIPT.with_borrow(|script| script.media.is_empty()));
    released(Handed::Driver(disk), registration);
}

#[test]
fn a_pending_driver_refuses_every_reservation_command_a_report_included() {
    let rig = rig("0000:b7:04.0");
    let own = rig.local().pair();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let mut disk = rig.checked(&mut registration).into_disk();
    let mut buffer = rig.arena.acquire(PoolKind::Reservation).unwrap();
    let commands = [
        ReservationCommand::Report { not_before: 0 },
        ReservationCommand::Register { new: own.key },
        ReservationCommand::Acquire { current: own.key },
    ];
    let logged = calls().len();
    for command in commands {
        if !matches!(command, ReservationCommand::Report { .. }) {
            let len = command.len(limits()) as usize;
            command.encode(&mut buffer.bytes_mut()[..len]);
        }
        let page = buffer.range(4096).unwrap();
        let memory = DmaRange::new(page.addr(), buffer.offset(), command.len(limits()));
        // SAFETY: a refused command keeps the buffer with the caller, and the buffer outlives the driver's stop.
        let refused =
            unsafe { disk.submit_reservation(CommandToken::from_raw(9), command, memory) };
        assert_eq!(
            refused.map_err(|refusal| refusal.reason),
            Err(RefusalReason::NotVerified),
            "{command:?}"
        );
    }
    assert_eq!(calls().len(), logged, "no refusal makes a native call");
    released(Handed::Driver(disk), registration);
}

#[test]
fn a_gate_pass_for_the_record_s_pair_leaves_a_pending_driver_s_medium_withheld() {
    let rig = rig("0000:b7:05.0");
    let own = rig.local().pair();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let mut disk = rig.checked(&mut registration).into_disk();
    for pair in [own, foreign()] {
        disk.admit_medium(&Fenced::assumed_for(pair));
        assert!(disk.medium_withheld(), "{pair:?}");
        assert_eq!(disk.gates().0[0], None, "{pair:?}: no data range");
    }
    let buffer = rig.arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(buffer.range(4096).unwrap());
    assert!(
        disk.gates().0[0].is_some() && disk.medium_withheld(),
        "premise: with a data range recorded, the withheld medium alone stands ahead of the native layer"
    );
    let logged = calls().len();
    assert_eq!(
        read(&mut disk, buffer.range(4096).unwrap()),
        Err(RefusalReason::NotVerified)
    );
    assert_eq!(calls().len(), logged, "the refusal makes no native call");
    released(Handed::Driver(disk), registration);
}

/// What a refused install handed back: the refusal, and the driver with no authority, no pair, no data range and
/// the medium withheld. The driver then refuses a Register for `own` ahead of the native layer, and its stop is
/// proven.
fn handed_back(
    refused: ConnectError<SpdkDisk<'_, Scripted>>,
    registration: ArenaRegistration<'_>,
    own: Pair,
    arena: &BufferArena<TestPlatform>,
) -> Option<Unready> {
    let (mut disk, unready) = match refused {
        ConnectError::Unready(disk, unready) => (*disk, Some(unready)),
        ConnectError::Controller(disk) => (*disk, None),
        ConnectError::Attach(error) => panic!("an install hands its driver back: {error}"),
    };
    assert!(disk.medium_withheld(), "{unready:?}");
    assert_eq!(disk.authority_pair(), None, "{unready:?}");
    assert_eq!(
        disk.pair(),
        None,
        "{unready:?}: a handed-back driver holds no pair, and says so without a panic"
    );
    let ([data, _], pair) = disk.gates();
    assert_eq!((data, pair), (None, false), "{unready:?}");
    let mut buffer = arena.acquire(PoolKind::Reservation).unwrap();
    let register = ReservationCommand::Register { new: own.key };
    register.encode(&mut buffer.bytes_mut()[..16]);
    let memory = DmaRange::new(buffer.range(4096).unwrap().addr(), buffer.offset(), 16);
    let logged = calls().len();
    // SAFETY: the refused command keeps the buffer with the caller, and the buffer outlives the driver's stop.
    let register = unsafe { disk.submit_reservation(CommandToken::from_raw(3), register, memory) };
    assert_eq!(
        register.map_err(|refusal| refusal.reason),
        Err(RefusalReason::NotVerified),
        "{unready:?}"
    );
    assert_eq!(calls().len(), logged, "{unready:?}");
    released(Handed::Driver(disk), registration);
    unready
}

/// The attach refusal an install's `Unready::Install` carries.
fn install_refusal(unready: Option<Unready>) -> SpdkAttachError {
    match unready {
        Some(Unready::Install(error)) => error,
        other => panic!("the install refused with {other:?}"),
    }
}

#[test]
fn a_restart_s_install_sets_and_confirms_the_record_s_identifier_on_the_one_attachment() {
    let rig = rig("0000:b7:06.0");
    let record = rig.local();
    let own = record.pair();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    let attached_calls = calls().len();
    let (mut disk, pair) = pending
        .install_restart(&registration, record)
        .unwrap_or_else(|error| panic!("the install: {error:?}"));
    assert_eq!(pair, own, "the pair is the record's in every field");
    assert_eq!(disk.authority_pair(), Some(own));
    assert_eq!((disk.pair(), disk.own()), (Some(own), own));
    assert_eq!(
        SCRIPT.with_borrow(|script| (script.set_host_ids.clone(), script.feature_host_id)),
        (vec![own.exhid.bytes()], own.exhid.bytes()),
        "one Set Features of the record's identifier, which the controller then holds"
    );
    let install: Vec<Call> = calls()[attached_calls..]
        .iter()
        .copied()
        .filter(|call| [Call::Connect, Call::SetFeature, Call::GetFeature].contains(call))
        .collect();
    assert_eq!(
        install,
        [Call::SetFeature, Call::GetFeature],
        "no second connect, and the confirmation follows the set"
    );
    assert!(
        reservation_calls().is_empty(),
        "no reservation command precedes the confirmation"
    );
    let ([data, reservations], held) = disk.gates();
    assert_eq!(
        (data, reservations, held),
        (None, Some(registration.range()), true)
    );
    assert!(
        disk.medium_withheld(),
        "reads and writes still need the fence"
    );
    let mut buffer = rig.arena.acquire(PoolKind::Reservation).unwrap();
    let register = ReservationCommand::Register { new: own.key };
    register.encode(&mut buffer.bytes_mut()[..16]);
    let memory = DmaRange::new(buffer.range(4096).unwrap().addr(), buffer.offset(), 16);
    // SAFETY: the scripted layer reads the 16 payload bytes inside the submit, and the buffer outlives the stop.
    unsafe { disk.submit_reservation(CommandToken::from_raw(3), register, memory) }
        .expect("the installed driver admits its own pair's Register");
    assert_eq!(reservation_calls(), [(Call::Register, 0)]);
    released(Handed::Driver(disk), registration);
}

/// The wrong fence: an installed driver keeps its medium withheld through a gate pass for another pair, and opens
/// it at the gate pass for its own.
#[test]
fn an_installed_driver_refuses_reads_and_writes_until_a_gate_pass_for_its_own_pair() {
    let rig = rig("0000:b7:07.0");
    let record = rig.local();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    let (mut disk, own) = pending.install_restart(&registration, record).unwrap();
    let first = rig.arena.acquire(PoolKind::ReadResponse).unwrap();
    let second = rig.arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let (reading, writing) = (first.range(4096).unwrap(), second.range(4096).unwrap());
    disk.mark_verified(reading);
    assert!(
        disk.gates().0[0].is_some() && disk.medium_withheld(),
        "premise: with a data range recorded, the withheld medium alone stands ahead of the native layer"
    );
    let other = [0x5a; 16];
    assert_ne!(other, own.exhid.bytes(), "premise: another identifier");
    let commanded_behind_the_install = |disk: &mut SpdkDisk<'_, Scripted>| {
        let logged = calls().len();
        let withheld = disk.medium_withheld();
        let gates = disk.gates();
        for command in [Some(other), None] {
            assert_eq!(
                disk.host_id_command(command, Duration::from_secs(1)),
                Err(HostIdFailure::Submit(-libc::ENXIO)),
                "{command:?}: an installed driver refuses every Host Identifier command"
            );
        }
        assert_eq!(calls().len(), logged, "no refusal makes a native call");
        assert_eq!(
            SCRIPT.with_borrow(|script| (script.set_host_ids.clone(), script.feature_host_id)),
            (vec![own.exhid.bytes()], own.exhid.bytes()),
            "the controller holds the identifier the install set, and no other was sent"
        );
        assert_eq!((disk.pair(), disk.authority_pair()), (Some(own), Some(own)));
        assert_eq!((disk.gates(), disk.medium_withheld()), (gates, withheld));
    };
    commanded_behind_the_install(&mut disk);
    let refused = (
        Err(RefusalReason::NotVerified),
        Err(RefusalReason::NotVerified),
    );
    assert_eq!(
        (read(&mut disk, reading), write(&mut disk, writing)),
        refused
    );
    disk.admit_medium(&Fenced::assumed_for(foreign()));
    assert!(disk.medium_withheld(), "another pair's gate opens nothing");
    assert_eq!(
        (read(&mut disk, reading), write(&mut disk, writing)),
        refused
    );
    assert!(!calls().contains(&Call::Submit));
    disk.admit_medium(&Fenced::assumed_for(own));
    assert!(!disk.medium_withheld());
    commanded_behind_the_install(&mut disk);
    assert_eq!(
        (read(&mut disk, reading), write(&mut disk, writing)),
        (Ok(()), Ok(()))
    );
    released(Handed::Driver(disk), registration);
}

/// A fresh volume holds no local record at the attach, and the attach needs none. An install ahead of the fresh
/// path's record refuses at the admission: it draws no record, guesses no pair and sends no identifier.
#[test]
fn a_fresh_install_ahead_of_the_persisted_record_refuses_at_the_admission_and_sends_no_identifier()
{
    let rig = rig("0000:b7:08.0");
    let own = rig.local().pair();
    std::fs::remove_file(rig.setup.state.join("authority")).unwrap();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    let refused = pending
        .install_fresh(&Placement, &registration)
        .expect_err("no local record stands");
    assert!(!calls().contains(&Call::SetFeature));
    let error = install_refusal(handed_back(refused, registration, own, &rig.arena));
    assert_eq!(
        error,
        SpdkAttachError::Authority(AdmissionError::Record),
        "the admission refuses the absent record"
    );
}

/// A metadata provider that unwinds inside the fresh install's admission: the install contains the unwind and
/// ends refused with the admission's refusal of a metadata service that does not answer, with the driver handed
/// back, no identifier sent, no authority and the medium withheld. The teardown then runs as behind every
/// refusal: the stop gives its proof, the registration takes it and is undone, which retires the controller's
/// lease, and the controller detaches. An unwind that passed through the install would drop the driver with its
/// controller attached and its lease counted, where no stop can take a proof.
#[test]
fn a_fresh_install_whose_metadata_provider_unwinds_hands_the_driver_back_for_its_stop() {
    struct Unwinding;
    impl crate::bind::Metadata for Unwinding {
        fn get(&self, path: &str) -> std::io::Result<String> {
            panic!("the metadata provider unwinds at {path}")
        }
    }
    handed_back_behind_an_unwind("0000:ba:08.0", &Unwinding);
}

/// A metadata provider that unwinds with a payload whose own drop unwinds: the install contains the disposal of
/// the payload it caught as it contains the admission, and ends as behind any unwind of the provider. A payload
/// dropped outside the containment would unwind out of the install's frame, which holds the only driver.
#[test]
fn a_fresh_install_contains_the_drop_of_an_unwinding_payload_and_hands_the_driver_back() {
    struct Payload;
    impl Drop for Payload {
        fn drop(&mut self) {
            panic!("the payload unwinds at its drop");
        }
    }
    struct Unwinding;
    impl crate::bind::Metadata for Unwinding {
        fn get(&self, _: &str) -> std::io::Result<String> {
            std::panic::panic_any(Payload)
        }
    }
    handed_back_behind_an_unwind("0000:b8:16.0", &Unwinding);
}

/// The fresh install at `bdf` over `unwinding`, a provider that unwinds inside the admission: refused with
/// `Authority(AdmissionError::Instance)`, no identifier sent, and the pairless driver handed back and released
/// through its proven stop, its registration's undo and its detach.
fn handed_back_behind_an_unwind(bdf: &str, unwinding: &dyn crate::bind::Metadata) {
    let rig = rig(bdf);
    let own = rig.local().pair();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    assert_eq!(registration.devices(), 1, "premise: one controller lease");
    let refused = pending
        .install_fresh(unwinding, &registration)
        .expect_err("the provider unwound");
    assert!(!calls().contains(&Call::SetFeature));
    assert!(attached().contains(bdf), "the driver is held");
    let error = install_refusal(handed_back(refused, registration, own, &rig.arena));
    assert_eq!(
        error,
        SpdkAttachError::Authority(AdmissionError::Instance),
        "the refusal of a metadata service that does not answer"
    );
    assert!(
        !attached().contains(bdf),
        "the proven stop detached the controller"
    );
    let Rig { arena, .. } = rig;
    assert!(arena.release().is_ok(), "the lease is retired");
}

/// The changed binding: a mappings file rewritten behind the attach, to another device entry or as another boot's,
/// refuses the install ahead of every command. The rows of another entry pass the admission, which holds the
/// volume alone, and the install's own read of the file, and refuse where the install holds the entry it read
/// to the one the attach connected for; the row of another boot refuses inside the restart's admission. The
/// refusal of the install's own read of the file has a case of its own, over an authority formed before the
/// file changed.
#[test]
fn an_install_over_a_mappings_file_changed_behind_the_attach_refuses_and_hands_the_driver_back_withheld()
 {
    type Change = fn(&mut crate::bind::Mappings);
    let changes: [(&str, Change, SpdkAttachError); 3] = [
        (
            "0000:b7:09.0",
            |mappings| mappings.nvme.as_mut().unwrap().capacity += 1 << 20,
            SpdkAttachError::Authority(AdmissionError::Binding),
        ),
        (
            "0000:b7:0a.0",
            |mappings| mappings.nvme.as_mut().unwrap().bdf = "0000:b8:1f.0".into(),
            SpdkAttachError::Authority(AdmissionError::Binding),
        ),
        (
            "0000:b7:0b.0",
            |mappings| mappings.boot = "6f2a9a1c-0000-4000-8000-000000000002".into(),
            SpdkAttachError::Authority(AdmissionError::Binding),
        ),
    ];
    for (bdf, change, expected) in changes {
        let rig = rig(bdf);
        let record = rig.local();
        let own = record.pair();
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked(&mut registration);
        let mut mappings = rig.setup.lock.mappings().unwrap();
        change(&mut mappings);
        mappings.write(&rig.setup.state.join("mappings")).unwrap();
        let logged = calls().len();
        let refused = pending
            .install_restart(&registration, record)
            .expect_err("the file changed behind the attach");
        assert_eq!(
            calls().len(),
            logged,
            "{bdf}: the refusal precedes every native call"
        );
        let error = install_refusal(handed_back(refused, registration, own, &rig.arena));
        assert_eq!(error, expected, "{bdf}");
    }
}

/// The wrong identifier: a controller that refuses the set, that takes it and keeps another identifier, or whose
/// confirming read fails gives the driver no authority.
#[test]
fn an_install_whose_controller_does_not_hold_the_identifier_set_refuses_ahead_of_any_reservation_command()
 {
    type Fault = fn(&mut super::disk_tests::Script);
    let faults: [(&str, Fault, SpdkAttachError); 4] = [
        (
            "0000:b7:0c.0",
            |script| script.set_feature_status = 4,
            SpdkAttachError::HostIdUnconfirmed(HostIdFailure::Status(4)),
        ),
        (
            "0000:b7:0d.0",
            |script| script.set_feature_ignored = true,
            SpdkAttachError::HostIdMismatch,
        ),
        (
            "0000:b7:0e.0",
            |script| script.feature_status = 4,
            SpdkAttachError::HostIdUnconfirmed(HostIdFailure::Status(4)),
        ),
        (
            "0000:b7:0f.0",
            |script| script.set_feature_rc = -12,
            SpdkAttachError::HostIdUnconfirmed(HostIdFailure::Submit(-12)),
        ),
    ];
    for (bdf, fault, expected) in faults {
        let rig = rig(bdf);
        let record = rig.local();
        let own = record.pair();
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked(&mut registration);
        SCRIPT.with_borrow_mut(fault);
        let refused = pending
            .install_restart(&registration, record)
            .expect_err("the controller does not hold the identifier");
        assert!(reservation_calls().is_empty(), "{bdf}");
        let error = install_refusal(handed_back(refused, registration, own, &rig.arena));
        assert_eq!(error, expected, "{bdf}");
    }
}

/// The arena: an install refuses a registration whose range the stage's check did not record, and one that is not
/// the registration the attach leased from.
#[test]
fn an_install_refuses_a_registration_the_check_did_not_record_or_that_is_not_the_attach_s() {
    for (bdf, foreign_registration) in [("0000:b7:10.0", false), ("0000:b7:11.0", true)] {
        let rig = rig(bdf);
        let record = rig.local();
        let own = record.pair();
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let mut pending = rig.attach(&mut registration).unwrap();
        registration.map().unwrap();
        registration.verify().unwrap();
        let (other_env, other_arena) = (Environment::detached(), registration_tests::new_arena());
        let other = registration_tests::ready(&other_env, &other_arena);
        let refused = if foreign_registration {
            assert_eq!(
                pending.check(&other).map_err(|refusal| refusal.reason),
                Err(RefusalReason::NotVerified),
                "the check refuses another registration"
            );
            pending.check(&registration).unwrap();
            pending.install_restart(&other, record)
        } else {
            pending.install_restart(&registration, record)
        }
        .expect_err("the registration is unrecorded or another's");
        assert!(!calls().contains(&Call::SetFeature), "{bdf}");
        let unready = handed_back(refused, registration, own, &rig.arena);
        assert!(
            matches!(&unready, Some(Unready::Reservations(refusal)) if refusal.reason == RefusalReason::NotVerified),
            "{bdf}: {unready:?}"
        );
    }
    let rig = rig("0000:b8:0a.0");
    let record = rig.local();
    let own = record.pair();
    let (mut registration, stale) = registration_tests::ready_until_stale(&rig.env, &rig.arena);
    let mut pending = rig.attach(&mut registration).unwrap();
    pending.check(&registration).unwrap();
    stale();
    registration
        .recheck()
        .expect_err("the first page's translation changed");
    assert!(
        !registration.is_ready(),
        "premise: the failed recheck revoked the readiness behind the check"
    );
    let refused = pending
        .install_restart(&registration, record)
        .expect_err("the registration is no longer verified");
    assert!(!calls().contains(&Call::SetFeature));
    let unready = handed_back(refused, registration, own, &rig.arena);
    assert!(
        matches!(&unready, Some(Unready::Reservations(refusal)) if refusal.reason == RefusalReason::NotVerified),
        "a revoked readiness: {unready:?}"
    );
}

/// A namespace that changes behind the install is seen where the running driver polls its admin queue: a
/// notice that a statistics poll serves, and behind which SPDK reads the namespace again with another sector
/// size, turns the driver gone though the poll succeeded and the failure flag reads clear. The driver sizes its
/// commands from the geometry its attach accepted, so the next read and the next write are refused ahead of
/// the native layer.
#[test]
fn a_namespace_notice_at_a_statistics_poll_turns_an_installed_driver_gone_ahead_of_its_next_read_and_write()
 {
    use crate::storage::device::ControllerEvent;
    let rig = rig("0000:b8:10.0");
    let record = rig.local();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    let (mut disk, own) = pending.install_restart(&registration, record).unwrap();
    disk.admit_medium(&Fenced::assumed_for(own));
    assert!(!disk.medium_withheld(), "premise: the medium is open");
    let first = rig.arena.acquire(PoolKind::ReadResponse).unwrap();
    let second = rig.arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let (reading, writing) = (first.range(4096).unwrap(), second.range(4096).unwrap());
    let handle = disk.statistics();
    handle.request();
    disk.service();
    assert!(
        calls().contains(&Call::LogPage) && !disk.lost(),
        "premise: the statistics command is outstanding on a running driver"
    );
    super::disk_tests::notice_at_next_admin_poll(|script| {
        script.facts.as_mut().unwrap().sector_size = 4096;
    });
    disk.service();
    assert!(
        SCRIPT.with_borrow(|script| script.failed.is_empty()),
        "premise: the failure flag read clear"
    );
    assert!(disk.lost(), "the changed namespace ends the incarnation");
    assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
    let logged = calls().len();
    assert_eq!(
        (read(&mut disk, reading), write(&mut disk, writing)),
        (
            Err(RefusalReason::DeviceGone),
            Err(RefusalReason::DeviceGone)
        )
    );
    assert_eq!(calls().len(), logged, "no refusal makes a native call");
    released(Handed::Driver(disk), registration);
}

/// Behind a statistics poll the running driver holds every member of the namespace facts its attach accepted,
/// and keeps the handle that read validated. A notice that the poll serves, behind which SPDK reports a metadata
/// size, a protection type, an inactive namespace or another queue size while the sector size, the capacity, the
/// largest transfer, the boundary and the Identify pages read as they were, turns the driver gone: the attach
/// refuses a namespace that carries metadata or protection information, so a driver that went on would submit
/// under a format no attach takes. The next read and the next write are refused ahead of the native layer.
/// Behind a poll whose notice changes nothing the driver runs on, and its next read goes through the handle the
/// last poll's lookup returned: the scripted layer answers each lookup with a handle of its own, so a driver that kept
/// the install's handle would submit through an older one. It runs on the same way behind a notice whose refresh
/// changed the namespace's count of used blocks alone, with no controller event: that count moves while a volume
/// is written and no command is sized from it, so a driver that held the whole Identify pages would end its
/// incarnation over a device that kept every fact the attach accepted. The notices of those two rows name another
/// namespace of the controller, behind which SPDK reads every namespace again, so the driver's read of the
/// Changed Namespace List behind the page spares its namespace and the driver still runs. The read of those rows
/// stands behind that verdict: from the page's poll to it the driver withholds every command.
#[test]
fn a_statistics_poll_holds_every_accepted_namespace_fact_and_keeps_the_handle_it_validated() {
    use super::disk_tests::{Script, namespace_handle};
    use crate::storage::device::ControllerEvent;
    type Change = fn(&mut Script);
    let rows: [(&str, &str, Change, bool); 6] = [
        (
            "0000:ba:01.0",
            "a metadata size",
            |script| script.facts.as_mut().unwrap().metadata_size = 8,
            false,
        ),
        (
            "0000:ba:02.0",
            "a protection type",
            |script| script.facts.as_mut().unwrap().protection_type = 1,
            false,
        ),
        (
            "0000:ba:03.0",
            "an inactive namespace",
            |script| script.facts.as_mut().unwrap().active = false,
            false,
        ),
        (
            "0000:ba:04.0",
            "another queue size",
            |script| script.facts.as_mut().unwrap().max_queue_size /= 2,
            false,
        ),
        ("0000:ba:05.0", "no change", |_| {}, true),
        (
            "0000:ba:06.0",
            "the count of used blocks alone",
            |script| script.namespace_data.as_mut().unwrap().nuse += 8,
            true,
        ),
    ];
    for (bdf, what, change, serves_on) in rows {
        let rig = rig(bdf);
        super::disk_tests::advertise_notices();
        let record = rig.local();
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked(&mut registration);
        let (mut disk, own) = pending.install_restart(&registration, record).unwrap();
        disk.admit_medium(&Fenced::assumed_for(own));
        let first = rig.arena.acquire(PoolKind::ReadResponse).unwrap();
        let second = rig.arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let (reading, writing) = (first.range(4096).unwrap(), second.range(4096).unwrap());
        let handle = disk.statistics();
        handle.request();
        disk.service();
        assert!(
            calls().contains(&Call::LogPage) && !disk.lost(),
            "{what}: premise: the statistics command is outstanding on a running driver"
        );
        let lookups = || SCRIPT.with_borrow(|script| script.lookups.clone());
        let installed = lookups();
        if serves_on {
            super::disk_tests::notice_of_at_next_admin_poll(&[2], change);
        } else {
            super::disk_tests::notice_at_next_admin_poll(change);
        }
        disk.service();
        assert!(
            SCRIPT.with_borrow(|script| script.failed.is_empty()),
            "{what}: premise: the failure flag read clear"
        );
        let polled = lookups();
        let nsid = *polled.last().expect("the attach looked the namespace up");
        assert!(
            polled.len() > installed.len(),
            "{what}: premise: the poll looked the namespace up again"
        );
        if serves_on {
            assert!(!disk.lost(), "{what}: the driver runs on");
            assert_eq!(disk.controller_event(), None, "{what}");
            disk.service();
            assert!(
                !disk.lost() && SCRIPT.with_borrow(|script| script.changed.is_empty()),
                "{what}: the list the driver read names another namespace alone"
            );
            assert_eq!(read(&mut disk, reading), Ok(()), "{what}");
            let last = lookups().iter().filter(|looked| **looked == nsid).count() - 1;
            assert_eq!(
                SCRIPT.with_borrow(|script| script.submits.last().map(|submit| submit.ns)),
                Some(namespace_handle(nsid) + last),
                "{what}: the read goes through the handle the last poll validated"
            );
            released(Handed::Driver(disk), registration);
            continue;
        }
        assert!(
            disk.lost(),
            "{what}: the changed namespace ends the incarnation"
        );
        assert_eq!(
            disk.controller_event(),
            Some(ControllerEvent::Reset),
            "{what}"
        );
        let logged = calls().len();
        assert_eq!(
            (read(&mut disk, reading), write(&mut disk, writing)),
            (
                Err(RefusalReason::DeviceGone),
                Err(RefusalReason::DeviceGone)
            ),
            "{what}"
        );
        assert_eq!(
            calls().len(),
            logged,
            "{what}: no refusal makes a native call"
        );
        released(Handed::Driver(disk), registration);
    }
}

/// The reads of the Changed Namespace List the scripted layer has logged.
fn listed() -> usize {
    let logged = calls();
    logged
        .iter()
        .filter(|call| **call == Call::ChangedList)
        .count()
}

/// An installed driver with its medium open, a statistics request made and its command outstanding: the next
/// service call polls the admin queue, where a scripted notice is served.
fn polling<'a, 'l>(
    rig: &'l Rig,
    registration: &mut ArenaRegistration<'a>,
) -> SpdkDisk<'l, Scripted> {
    polling_under(rig, registration, CONFIG)
}

/// [`polling`] with the attach under `config`, whose admin timeout bounds the driver's hold of submissions.
fn polling_under<'a, 'l>(
    rig: &'l Rig,
    registration: &mut ArenaRegistration<'a>,
    config: SpdkConfig,
) -> SpdkDisk<'l, Scripted> {
    let pending = rig.checked_under(registration, config);
    let (mut disk, own) = pending.install_restart(registration, rig.local()).unwrap();
    disk.admit_medium(&Fenced::assumed_for(own));
    disk.statistics().request();
    disk.service();
    assert!(
        calls().contains(&Call::LogPage) && !disk.lost(),
        "premise: the statistics command is outstanding on a running driver"
    );
    disk
}

/// A notice the driver cleared lets the controller report the next one. SPDK leaves the Changed Namespace List
/// unread, and a controller reports an uncleared notice at most once: behind a first notice that left the
/// namespace as accepted, a later change of its format would raise no notice, SPDK's cache would keep the old
/// sector size, and every compare of the cache would pass while commands were sized from it. The driver reads the
/// list by a request of its own behind each statistics page. Here the first notice names another namespace and
/// its refresh brings a new count of used blocks alone: the list spares the driver's namespace, the read clears
/// the notice and the driver serves on. The driver's namespace then changes its sector size: the controller
/// reports it, SPDK's refresh brings it, and the driver is gone ahead of its next read and write, with no command
/// issued against the stale geometry. Reads of the list that stand ahead of the statistics request found it empty
/// and are not counted here.
#[test]
fn a_notice_the_driver_cleared_lets_a_later_change_of_its_namespace_end_the_incarnation() {
    use crate::storage::device::ControllerEvent;
    let rig = rig("0000:b8:18.0");
    super::disk_tests::advertise_notices();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let mut disk = polling(&rig, &mut registration);
    let installed = listed();
    let first = rig.arena.acquire(PoolKind::ReadResponse).unwrap();
    let second = rig.arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let (reading, writing) = (first.range(4096).unwrap(), second.range(4096).unwrap());
    super::disk_tests::notice_of_at_next_admin_poll(&[2], |script| {
        script.namespace_data.as_mut().unwrap().nuse += 8;
    });
    disk.service();
    assert_eq!(
        SCRIPT.with_borrow(|script| (script.notices.served, script.changed.clone())),
        (1, vec![2]),
        "premise: the poll served the notice of the other namespace"
    );
    disk.service();
    assert!(!disk.lost(), "the list spares the driver's namespace");
    assert_eq!(disk.controller_event(), None);
    assert_eq!(
        read(&mut disk, reading),
        Ok(()),
        "service goes on behind the cleared notice"
    );
    disk.statistics().request();
    disk.service();
    super::disk_tests::notice_at_next_admin_poll(|script| {
        script.facts.as_mut().unwrap().sector_size = 4096;
    });
    disk.service();
    assert!(
        disk.lost(),
        "the changed format ends the incarnation: behind an uncleared first notice the change is hidden from the cache and the driver serves on over the old sector size"
    );
    assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
    let logged = calls().len();
    assert_eq!(
        (read(&mut disk, reading), write(&mut disk, writing)),
        (
            Err(RefusalReason::DeviceGone),
            Err(RefusalReason::DeviceGone)
        ),
        "no command is issued against the stale geometry"
    );
    assert_eq!(calls().len(), logged, "no refusal makes a native call");
    assert_eq!(
        SCRIPT.with_borrow(|script| script.notices.served),
        2,
        "the controller reported the change of the driver's namespace"
    );
    assert_eq!(
        listed() - installed,
        1,
        "one read of the list, behind the first page"
    );
    released(Handed::Driver(disk), registration);
}

/// What the driver's read of the Changed Namespace List decides. A list that names the driver's namespace, behind
/// a notice whose refresh left the namespace as accepted, ends the use of the connection: SPDK refreshed its cache
/// ahead of the read and the driver cannot refresh behind it, so a change between the two would stay hidden. So
/// does a list that names every namespace, a read the controller fails and a read SPDK refuses, which carries
/// SPDK's code. An empty list leaves the driver serving. Behind each end the next read and the next write are
/// refused ahead of the native layer, and a statistics request answers that the device is gone.
#[test]
fn the_driver_s_read_of_the_changed_namespace_list_ends_a_connection_whose_namespace_it_names() {
    use super::disk_tests::{notice_at_next_admin_poll, notice_of_at_next_admin_poll};
    use super::statistics::StatisticsFailure;
    use crate::storage::device::ControllerEvent;
    const INVALID_FIELD: u16 = 0x0002 << 1;
    /// A row: the address, its name, what is scripted behind the outstanding page, and the code the driver is
    /// gone with, where the row ends the connection.
    type Row = (&'static str, &'static str, fn(), Option<Option<i32>>);
    let rows: [Row; 5] = [
        ("0000:b8:19.0", "an empty list", || {}, None),
        (
            "0000:b8:1a.0",
            "a list that names the driver's namespace",
            || notice_at_next_admin_poll(|_| {}),
            Some(None),
        ),
        (
            "0000:b8:1b.0",
            "a list that names every namespace",
            || notice_of_at_next_admin_poll(&[u32::MAX], |_| {}),
            Some(None),
        ),
        (
            "0000:b8:1c.0",
            "a read the controller fails",
            || SCRIPT.with_borrow_mut(|script| script.list_status.push_back(INVALID_FIELD)),
            Some(None),
        ),
        (
            "0000:b8:1d.0",
            "a read SPDK refuses",
            || SCRIPT.with_borrow_mut(|script| script.list_rc.push_back(-libc::ENOMEM)),
            Some(Some(libc::ENOMEM)),
        ),
    ];
    for (bdf, what, scripted, gone) in rows {
        let rig = rig(bdf);
        super::disk_tests::advertise_notices();
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let mut disk = polling(&rig, &mut registration);
        let first = rig.arena.acquire(PoolKind::ReadResponse).unwrap();
        let second = rig.arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let (reading, writing) = (first.range(4096).unwrap(), second.range(4096).unwrap());
        let installed = listed();
        scripted();
        disk.service();
        assert_eq!(
            listed() - installed,
            1,
            "{what}: premise: the driver read the list behind the page"
        );
        disk.service();
        let Some(code) = gone else {
            assert!(!disk.lost(), "{what}: the driver serves on");
            assert_eq!(disk.controller_event(), None, "{what}");
            assert_eq!(read(&mut disk, reading), Ok(()), "{what}");
            released(Handed::Driver(disk), registration);
            continue;
        };
        assert!(disk.lost(), "{what}: the use of the connection ends");
        assert_eq!(
            disk.controller_event(),
            Some(ControllerEvent::Reset),
            "{what}"
        );
        let logged = calls().len();
        assert_eq!(
            (read(&mut disk, reading), write(&mut disk, writing)),
            (
                Err(RefusalReason::DeviceGone),
                Err(RefusalReason::DeviceGone)
            ),
            "{what}"
        );
        assert_eq!(
            calls().len(),
            logged,
            "{what}: no refusal makes a native call"
        );
        let handle = disk.statistics();
        handle.request();
        disk.service();
        assert_eq!(
            handle.latest().map(|reading| reading.outcome),
            Some(Err(StatisticsFailure::DeviceGone(code))),
            "{what}"
        );
        released(Handed::Driver(disk), registration);
    }
}

/// A controller that does not advertise Namespace Attribute Notices raises no such notice, so none stands
/// uncleared to mask a later one, and it need not answer the Changed Namespace List. The scripted controller here
/// clears the bit, as every scripted controller does until a case sets it, and answers log page 04h with Invalid
/// Log Page: a list read would fail and end the connection. The driver issues none: the statistics command's
/// reading is published, no list read is submitted in that service call or the next ones, and the driver serves
/// its next read.
#[test]
fn a_controller_that_advertises_no_namespace_notices_gets_no_list_read_and_serves_on() {
    const INVALID_LOG_PAGE: u16 = 0x0009 << 1;
    let rig = rig("0000:ba:07.0");
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let mut disk = polling(&rig, &mut registration);
    let first = rig.arena.acquire(PoolKind::ReadResponse).unwrap();
    let reading = first.range(4096).unwrap();
    SCRIPT.with_borrow_mut(|script| script.list_status.push_back(INVALID_LOG_PAGE));
    let handle = disk.statistics();
    for _ in 0..3 {
        disk.service();
    }
    assert_eq!(
        handle.latest().map(|reading| reading.sequence),
        Some(1),
        "the statistics command's reading is published"
    );
    assert!(
        !calls().contains(&Call::ChangedList),
        "no list read is submitted to a controller that advertises no notices"
    );
    assert!(!disk.lost(), "the driver serves on");
    assert_eq!(disk.controller_event(), None);
    assert_eq!(read(&mut disk, reading), Ok(()));
    released(Handed::Driver(disk), registration);
}

/// An attach configuration whose admin timeout, the bound of the driver's hold of submissions, no case reaches.
const UNREACHED: SpdkConfig = SpdkConfig {
    timeout_admin_us: 600_000_000,
    ..CONFIG
};

/// What a submission answers while the driver's hold stands inside its bound: a refusal its caller answers by
/// submitting again.
const HELD: SubmitRefusal = SubmitRefusal {
    reason: RefusalReason::QueueFull,
    code: Some(libc::EAGAIN),
};

/// From the admin poll of a statistics request, which can serve a namespace notice, to the verdict of the
/// driver's read of the Changed Namespace List, no read, write or reservation command reaches the native layer:
/// a command sized from the accepted geometry could otherwise be issued on a namespace whose change the
/// library's cache does not show yet. The case submits through the command table, the driver's caller. The
/// scripted poll of the page serves a notice of another namespace, and the list read behind the page is
/// outstanding. A read, a write and a Register of the driver's own key are each refused with the temporary
/// refusal, twice: the table hands each data buffer back, owns no command, the driver accepted none, the
/// scripted layer logged no call, and a poll delivers no terminal. Behind the verdict that spares the namespace
/// the same three are accepted, each reaches the native layer once, and each ends with one terminal: none is
/// lost and none was acknowledged ahead of its submit. A driver without the admission submits all three inside
/// the hold.
#[test]
fn a_statistics_poll_withholds_each_command_until_the_list_read_spares_the_namespace() {
    use crate::storage::{CommandTable, EngineBudget, Refusal};
    let rig = rig("0000:bc:01.0");
    super::disk_tests::advertise_notices();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let disk = polling_under(&rig, &mut registration, UNREACHED);
    let (handle, key) = (disk.statistics(), disk.own().key);
    let register = ReservationCommand::Register { new: key };
    let range = DeviceRange::new(0, 4096).unwrap();
    let mut table =
        CommandTable::new(disk, &rig.arena, 8, &mut EngineBudget::new(usize::MAX)).unwrap();
    super::disk_tests::notice_of_at_next_admin_poll(&[2], |script| {
        script.namespace_data.as_mut().unwrap().nuse += 8;
    });
    let installed = (
        listed(),
        SCRIPT.with_borrow(|script| script.submits.len()),
        reservation_calls().len(),
    );
    table.service_disk();
    assert_eq!(
        (
            SCRIPT.with_borrow(|script| script.notices.served),
            listed() - installed.0,
            handle.list_read_outstanding(),
            table.lost(),
        ),
        (1, 1, true, false),
        "premise: the page's poll served a notice, and the list read behind the page is outstanding"
    );
    let mut reading = rig.arena.acquire(PoolKind::ReadResponse).unwrap();
    let mut writing = rig.arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let mut out = Vec::with_capacity(8);
    let logged = calls().len();
    for attempt in 1..=2 {
        let rejected = table.submit_read(reading, range).unwrap_err();
        assert_eq!(rejected.refusal, Refusal::Device(HELD), "read {attempt}");
        reading = rejected.buffer;
        let rejected = table.submit_write(writing, range).unwrap_err();
        assert_eq!(rejected.refusal, Refusal::Device(HELD), "write {attempt}");
        writing = rejected.buffer;
        assert_eq!(
            table.submit_reservation(register, 1).unwrap_err(),
            Refusal::Device(HELD),
            "Register {attempt}"
        );
        table.poll(&mut out);
        assert_eq!(
            (
                table.report().pending,
                table.driver_witness().accepted,
                out.len()
            ),
            (0, 0, 0),
            "attempt {attempt}: the table owns no command, the driver accepted none, and none ended"
        );
    }
    assert_eq!(
        calls().len(),
        logged,
        "no withheld command makes a native call"
    );
    table.service_disk();
    assert!(
        !handle.list_read_outstanding() && !table.lost(),
        "the list read named another namespace alone, and the driver serves on"
    );
    let mut tokens = vec![
        table.submit_read(reading, range).unwrap(),
        table.submit_write(writing, range).unwrap(),
        table.submit_reservation(register, 1).unwrap(),
    ];
    assert_eq!(
        SCRIPT.with_borrow(|script| {
            let submitted = script.submits[installed.1..].iter();
            submitted.map(|submit| submit.write).collect::<Vec<_>>()
        }),
        [false, true, false],
        "the read, the write and the Register each reached the native layer once"
    );
    assert_eq!(
        reservation_calls()[installed.2..]
            .iter()
            .map(|(call, _)| *call)
            .collect::<Vec<_>>(),
        [Call::Register]
    );
    table.poll(&mut out);
    let mut ended: Vec<_> = out.iter().map(crate::storage::Terminal::token).collect();
    tokens.sort_by_key(|token| token.raw());
    ended.sort_by_key(|token| token.raw());
    assert_eq!(ended, tokens, "one terminal for each accepted command");
    drop(out);
    released(Handed::Table(table), registration);
}

/// The buffers of a read, a write and a Register of `key`, each with the memory its submit names; the Register's
/// holds the command's encoding.
fn each_memory(
    arena: &BufferArena<TestPlatform>,
    key: crate::failover::identity::Key,
) -> ([crate::storage::Buffer<'_>; 3], [DmaRange; 3]) {
    let register = ReservationCommand::Register { new: key };
    let len = register.len(limits());
    let mut buffers = [
        arena.acquire(PoolKind::ReadResponse).unwrap(),
        arena.acquire(PoolKind::ReceiveWrite).unwrap(),
        arena.acquire(PoolKind::Reservation).unwrap(),
    ];
    register.encode(&mut buffers[2].bytes_mut()[..len as usize]);
    let page = buffers[2].range(4096).unwrap();
    let memory = [
        buffers[0].range(4096).unwrap(),
        buffers[1].range(4096).unwrap(),
        DmaRange::new(page.addr(), buffers[2].offset(), len),
    ];
    (buffers, memory)
}

/// Submits a read and a write of 4 KiB at the volume's start and a Register of `key`, the driver's own, through
/// the driver's seam, over the memory of [`each_memory`], and returns each answer.
fn submit_each(
    disk: &mut SpdkDisk<'_, Scripted>,
    memory: [DmaRange; 3],
    key: crate::failover::identity::Key,
) -> [Result<(), SubmitRefusal>; 3] {
    let device = DeviceRange::new(0, 4096).unwrap();
    let register = ReservationCommand::Register { new: key };
    // SAFETY: a refused command keeps its buffer with the caller, the scripted layer never touches an accepted
    // one's memory outside its medium model, and each buffer outlives the driver's stop.
    unsafe {
        [
            disk.submit_read(CommandToken::from_raw(7), device, memory[0]),
            disk.submit_write(CommandToken::from_raw(8), device, memory[1]),
            disk.submit_reservation(CommandToken::from_raw(9), register, memory[2]),
        ]
    }
}

/// A hold ends in a submission only behind a verdict that spares the namespace. The scripted poll of the page
/// serves a notice of another namespace, behind which the driver's own namespace changes with no notice raised
/// and SPDK's cache unchanged: the compare of the cache passes, and the change stands in the Changed Namespace
/// List alone. The read, the write and the Register that arrive ahead of the list's completion are withheld, so
/// none of them is sized from the geometry the change replaced. The list then names the namespace: the use of
/// the connection ends, each of the three is refused as on a gone driver, and the scripted layer logged no
/// submit and no reservation command from the page's poll on.
#[test]
fn a_list_read_that_names_the_namespace_ends_the_connection_and_no_withheld_command_is_submitted() {
    use crate::storage::device::ControllerEvent;
    let rig = rig("0000:bc:02.0");
    super::disk_tests::advertise_notices();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let mut disk = polling_under(&rig, &mut registration, UNREACHED);
    let key = disk.own().key;
    let (_buffers, memory) = each_memory(&rig.arena, key);
    SCRIPT.with_borrow_mut(|script| {
        script.polling = Some(Box::new(|| super::disk_tests::serve_masked_change(&[2])));
    });
    let installed = (
        SCRIPT.with_borrow(|script| script.submits.len()),
        reservation_calls().len(),
    );
    disk.service();
    assert!(
        !disk.lost() && disk.statistics().list_read_outstanding(),
        "premise: the cache reads as accepted behind the page's poll, and the list read is outstanding"
    );
    assert_eq!(submit_each(&mut disk, memory, key), [Err(HELD); 3]);
    disk.service();
    assert!(disk.lost(), "the list names the driver's namespace");
    assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
    let gone = SubmitRefusal {
        reason: RefusalReason::DeviceGone,
        code: None,
    };
    assert_eq!(submit_each(&mut disk, memory, key), [Err(gone); 3]);
    assert_eq!(
        (
            SCRIPT.with_borrow(|script| script.submits.len()),
            reservation_calls().len(),
            disk.witness().accepted,
        ),
        (installed.0, installed.1, 0),
        "no read, write or reservation command reached the native layer from the page's poll on"
    );
    released(Handed::Driver(disk), registration);
}

/// The wait for the list read's verdict is bounded by the admin timeout of the attach, counted from ahead of the
/// first admin poll of the statistics request, and at the bound the driver fails closed. The scripted controller
/// leaves the driver's list read, or in the last row the statistics page itself, unanswered, under an admin
/// timeout of one microsecond, and the case waits past it. With no further statistics request and no service
/// call, the next submission ends the use of the connection: the read, the write and the Register are each
/// refused as on a gone driver, and no call reaches the native layer. In the second row a service call past the
/// bound ends it the same way and polls nothing. Nothing is freed at the bound: the outstanding request stays
/// with SPDK and stays allocated until the detach, whose drop frees the slots and the request. A statistics
/// page that was outstanding at the bound is answered that the device is gone; a published page keeps its
/// reading. A driver that read the bound at its admin polls alone would answer the first row's submissions with
/// the temporary refusal for as long as nobody serviced it.
#[test]
fn a_verdict_still_open_at_the_bound_ends_the_connection_at_the_next_submission_or_service_call() {
    use super::statistics::StatisticsFailure;
    use crate::storage::device::ControllerEvent;
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Open {
        List,
        Page,
    }
    /// A row: its address, its name, the request the controller leaves unanswered, and whether a service call
    /// stands ahead of the submissions.
    type Row = (&'static str, &'static str, Open, bool);
    let rows: [Row; 3] = [
        (
            "0000:bc:03.0",
            "a submission past the bound",
            Open::List,
            false,
        ),
        (
            "0000:bc:04.0",
            "a service call past the bound",
            Open::List,
            true,
        ),
        (
            "0000:bc:05.0",
            "a page open at the bound",
            Open::Page,
            false,
        ),
    ];
    let config = SpdkConfig {
        timeout_admin_us: 1,
        ..CONFIG
    };
    for (bdf, name, open, serviced) in rows {
        let rig = rig(bdf);
        super::disk_tests::advertise_notices();
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let mut disk = polling_under(&rig, &mut registration, config);
        let (handle, key) = (disk.statistics(), disk.own().key);
        let (_buffers, memory) = each_memory(&rig.arena, key);
        SCRIPT.with_borrow_mut(|script| match open {
            Open::List => script.driver_list_held = true,
            Open::Page => script.log_page_held = true,
        });
        let freed = super::disk::FREED.get();
        disk.service();
        assert_eq!(
            (
                disk.lost(),
                handle.list_read_outstanding(),
                handle.latest().map(|reading| reading.sequence)
            ),
            (false, open == Open::List, (open == Open::List).then_some(1)),
            "{name}: premise: the poll left the request outstanding on a running driver"
        );
        let published = handle.latest();
        std::thread::sleep(Duration::from_millis(2));
        let logged = calls().len();
        if serviced {
            disk.service();
        }
        let gone = SubmitRefusal {
            reason: RefusalReason::DeviceGone,
            code: None,
        };
        assert_eq!(
            submit_each(&mut disk, memory, key),
            [Err(gone); 3],
            "{name}"
        );
        assert!(disk.lost(), "{name}: the use of the connection ends");
        assert_eq!(
            disk.controller_event(),
            Some(ControllerEvent::Reset),
            "{name}"
        );
        assert_eq!(
            calls().len(),
            logged,
            "{name}: past the bound no call reaches the native layer"
        );
        match open {
            Open::List => assert_eq!(
                handle.latest(),
                published,
                "{name}: the published page keeps its reading"
            ),
            Open::Page => assert_eq!(
                handle.latest().map(|reading| reading.outcome),
                Some(Err(StatisticsFailure::DeviceGone(None))),
                "{name}: the outstanding page is answered"
            ),
        }
        assert_eq!(
            (
                handle.list_read_outstanding(),
                disk.witness().accepted,
                super::disk::FREED.get() - freed
            ),
            (false, 0, 0),
            "{name}: the driver waits for no read, accepted nothing and freed nothing"
        );
        if open == Open::List {
            assert_eq!(
                SCRIPT.with_borrow(|script| script.lists.len()),
                1,
                "{name}: the read is still SPDK's"
            );
        }
        released(Handed::Driver(disk), registration);
        assert_eq!(
            super::disk::FREED.get() - freed,
            2,
            "{name}: the drop behind the detach frees the slots and the request"
        );
    }
}

/// Outside a hold a submission stands as it stood. A controller that advertises no namespace notices gets no
/// list read, so no verdict is owed and no hold opens: behind the admin poll of its statistics page the read,
/// the write and the Register are accepted. A driver on which nobody requests a statistics page polls no admin
/// queue, on a controller that advertises notices as well, and accepts the three. In both rows the three
/// submissions make the native calls a submission made before the hold existed, each its one submit with the
/// read of the failure flag behind it. The second row then holds the submission path's allocations: the least
/// of eight accepted reads allocates nothing, the fixture's call log aside, which can grow under a measured
/// call, and with the fixture's medium model set aside. A driver that held on every controller would withhold
/// the first row's commands for ever, since no list read ends its hold.
#[test]
fn a_controller_without_namespace_notices_and_a_driver_with_no_statistics_request_withhold_nothing()
{
    use crate::storage::{Completion, CompletionSink};
    /// A row: its address, its name, whether the controller advertises notices and whether a statistics page
    /// is requested and polled.
    type Row = (&'static str, &'static str, bool, bool);
    let rows: [Row; 2] = [
        ("0000:bc:06.0", "no notices advertised", false, true),
        ("0000:bc:07.0", "no statistics request", true, false),
    ];
    for (bdf, name, advertises, requests) in rows {
        let rig = rig(bdf);
        if advertises {
            super::disk_tests::advertise_notices();
        }
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked(&mut registration);
        let (mut disk, own) = pending.install_restart(&registration, rig.local()).unwrap();
        disk.admit_medium(&Fenced::assumed_for(own));
        let handle = disk.statistics();
        if requests {
            handle.request();
        }
        let serviced = calls().len();
        for _ in 0..2 {
            disk.service();
        }
        let polled = commands(&calls()[serviced..]);
        assert_eq!(
            (
                polled.contains(&Call::Admin),
                handle.latest().map(|reading| reading.sequence),
                handle.list_read_outstanding(),
            ),
            (requests, requests.then_some(1), false),
            "{name}: premise: the page was polled and published where it was requested: {polled:?}"
        );
        let (_buffers, memory) = each_memory(&rig.arena, own.key);
        let logged = calls().len();
        assert_eq!(
            submit_each(&mut disk, memory, own.key),
            [Ok(()); 3],
            "{name}"
        );
        // The scripted layer logs a reservation command by its kind and by its submit on the I/O queue.
        assert_eq!(
            calls()[logged..],
            [
                Call::Submit,
                Call::Failed,
                Call::Submit,
                Call::Failed,
                Call::Register,
                Call::Submit,
                Call::Failed
            ],
            "{name}: each submission's native calls"
        );
        let mut out: Vec<Completion> = Vec::with_capacity(8);
        disk.pick_completions(&mut CompletionSink::new(&mut out, 8));
        assert_eq!(out.len(), 3, "{name}: premise: the three commands ended");
        if !requests {
            // The scripted medium allocates a sector for each read it models, so the measure runs without it.
            SCRIPT.with_borrow_mut(|script| script.medium = false);
            let device = DeviceRange::new(0, 4096).unwrap();
            let mut least = (usize::MAX, usize::MAX);
            for token in 10..18 {
                let before = (
                    crate::instrument::allocations(),
                    crate::instrument::allocated_bytes(),
                );
                // SAFETY: as for `submit_each`; the read before it ended at the pick below.
                let submitted =
                    unsafe { disk.submit_read(CommandToken::from_raw(token), device, memory[0]) };
                let made = (
                    crate::instrument::allocations() - before.0,
                    crate::instrument::allocated_bytes().wrapping_sub(before.1),
                );
                assert_eq!(submitted, Ok(()), "{name}: read {token}");
                least = least.min(made);
                out.clear();
                disk.pick_completions(&mut CompletionSink::new(&mut out, 8));
                assert_eq!(out.len(), 1, "{name}: premise: read {token} ended");
            }
            assert_eq!(
                least,
                (0, 0),
                "{name}: allocations and bytes of one accepted read"
            );
        }
        released(Handed::Driver(disk), registration);
    }
}

/// The statistics handle shows whether the driver's own read of the Changed Namespace List stands outstanding,
/// to a caller that holds no driver: `false` while the statistics page alone is outstanding, `true` from the
/// service call that issued the read, through each call that leaves it open, and `false` from the service call
/// that took its completion. Another thread's clone reads the same. A second request's read reads `true` again,
/// and `false` once the driver left the running state under a failed admin poll: the read is then SPDK's still,
/// but the driver abandoned it and waits for nothing.
#[test]
fn the_statistics_handle_reads_the_list_read_outstanding_from_its_issue_to_its_completion() {
    let rig = rig("0000:bc:08.0");
    super::disk_tests::advertise_notices();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let mut disk = polling_under(&rig, &mut registration, UNREACHED);
    let handle = disk.statistics();
    let held = |held| SCRIPT.with_borrow_mut(|script| script.driver_list_held = held);
    let installed = listed();
    assert!(
        !handle.list_read_outstanding(),
        "an outstanding statistics page is no list read"
    );
    held(true);
    disk.service();
    assert_eq!(
        (listed() - installed, handle.list_read_outstanding()),
        (1, true),
        "from the service call that issued the read"
    );
    let other = handle.clone();
    let read = std::thread::spawn(move || other.list_read_outstanding());
    assert!(read.join().unwrap(), "another thread's clone reads it");
    disk.service();
    assert_eq!(
        (listed() - installed, handle.list_read_outstanding()),
        (1, true),
        "through a service call that leaves the read open"
    );
    held(false);
    disk.service();
    assert!(
        !handle.list_read_outstanding() && !disk.lost(),
        "to the service call that took its completion"
    );
    handle.request();
    disk.service();
    held(true);
    disk.service();
    assert_eq!(
        (listed() - installed, handle.list_read_outstanding()),
        (2, true),
        "the second request's read"
    );
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    disk.service();
    assert_eq!(
        (
            disk.lost(),
            SCRIPT.with_borrow(|script| script.lists.len()),
            handle.list_read_outstanding()
        ),
        (true, 1, false),
        "a read the driver abandoned is SPDK's still and none the driver waits for"
    );
    released(Handed::Driver(disk), registration);
}

/// The native calls of `log` but the reads of the failure flag, which stand behind each call outside a poll.
fn commands(log: &[Call]) -> Vec<Call> {
    let kept = log.iter().filter(|call| **call != Call::Failed);
    kept.copied().collect()
}

/// A row of an install's read of the Changed Namespace List: its address, its name, what is scripted behind the
/// attach, and the verdict the install refuses with, where it refuses.
type InstallListed = (&'static str, &'static str, fn(), Option<ListVerdict>);

/// An install resolves a namespace notice that its admin polls may have served, by the driver's own read of the
/// Changed Namespace List behind the confirming Get Features and ahead of its second read of the cache, of its
/// readiness sample and of the authority, with no statistics request made. The first row is the masked change:
/// the poll of the Set Features serves a notice that names another namespace, which changes nothing in SPDK's
/// cache and stands uncleared, and the driver's own namespace then changes. The controller raises no notice for
/// that change, the cache keeps the accepted sector size, and the install's second read would pass. The list
/// names the namespace, so the install ends refused and hands the driver back with no authority, no pair and the
/// medium withheld, gone as the statistics road leaves a driver whose list does not spare its namespace, and no
/// reservation command was issued. It ends the same way where the list names every namespace, where the
/// controller fails the read and where SPDK refuses it.
///
/// Behind a list that names another namespace alone, and behind an empty one, the install goes on, and its
/// native calls are those of the same install on a controller that advertises no notices with one submit of the
/// list and one admin poll behind the confirmation's poll: one admin round trip more.
#[test]
fn an_install_resolves_a_notice_of_its_admin_polls_by_the_changed_namespace_list_ahead_of_its_authority()
 {
    use super::disk_tests::{advertise_notices, notice_of_at_next_admin_poll, serve_masked_change};
    use crate::storage::device::ControllerEvent;
    const INVALID_FIELD: u16 = 0x0002 << 1;
    let quiet = {
        let rig = rig("0000:bb:01.0");
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked(&mut registration);
        let attached = calls().len();
        let (disk, _) = pending.install_restart(&registration, rig.local()).unwrap();
        let log = commands(&calls()[attached..]);
        released(Handed::Driver(disk), registration);
        log
    };
    assert!(
        !quiet.contains(&Call::ChangedList),
        "a controller that advertises no notices gets no read of the list: {quiet:?}"
    );
    let rows: [InstallListed; 6] = [
        (
            "0000:bb:02.0",
            "a notice of another namespace, then a masked change of the driver's own",
            || {
                SCRIPT.with_borrow_mut(|script| {
                    script.polling = Some(Box::new(|| serve_masked_change(&[2])));
                });
            },
            Some(ListVerdict::Named),
        ),
        (
            "0000:bb:03.0",
            "a notice that names every namespace",
            || notice_of_at_next_admin_poll(&[u32::MAX], |_| {}),
            Some(ListVerdict::Every),
        ),
        (
            "0000:bb:04.0",
            "a read the controller fails",
            || SCRIPT.with_borrow_mut(|script| script.list_status.push_back(INVALID_FIELD)),
            Some(ListVerdict::Unread),
        ),
        (
            "0000:bb:05.0",
            "a read SPDK refuses",
            || SCRIPT.with_borrow_mut(|script| script.list_rc.push_back(-libc::ENOMEM)),
            Some(ListVerdict::Unread),
        ),
        (
            "0000:bb:06.0",
            "a notice of another namespace alone",
            || notice_of_at_next_admin_poll(&[2], |_| {}),
            None,
        ),
        ("0000:bb:07.0", "no notice", || {}, None),
    ];
    for (bdf, name, scripted, refusal) in rows {
        let rig = rig(bdf);
        advertise_notices();
        let record = rig.local();
        let own = record.pair();
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked(&mut registration);
        let attached = calls().len();
        scripted();
        let installed = pending.install_restart(&registration, record);
        let log = commands(&calls()[attached..]);
        let sector =
            SCRIPT.with_borrow(|script| script.facts.as_ref().map(|facts| facts.sector_size));
        let lists = log.iter().filter(|call| **call == Call::ChangedList);
        assert_eq!(lists.count(), 1, "{name}: one read of the list: {log:?}");
        assert!(
            !log.contains(&Call::LogPage) && reservation_calls().is_empty(),
            "{name}: no statistics request and no reservation command: {log:?}"
        );
        assert_eq!(sector, Some(512), "{name}: the cache shows no change");
        match (installed, refusal) {
            (Err(ConnectError::Unready(disk, Unready::Install(error))), Some(verdict)) => {
                assert_eq!(error, SpdkAttachError::ChangedList(verdict), "{name}");
                assert!(disk.medium_withheld() && disk.lost(), "{name}");
                assert_eq!(
                    disk.controller_event(),
                    Some(ControllerEvent::Reset),
                    "{name}"
                );
                assert_eq!(
                    (disk.authority_pair(), disk.pair(), disk.gates().1),
                    (None, None, false),
                    "{name}: no authority and no pair"
                );
                released(Handed::Driver(*disk), registration);
            }
            (Ok((disk, pair)), None) => {
                assert_eq!(pair, own, "{name}");
                let mut expected = quiet.clone();
                let confirmed = quiet.iter().rposition(|call| *call == Call::Admin);
                let behind = confirmed.expect("the install polled for its commands") + 1;
                expected.splice(behind..behind, [Call::ChangedList, Call::Admin]);
                assert_eq!(log, expected, "{name}: one admin round trip more");
                released(Handed::Driver(disk), registration);
            }
            (installed, refusal) => panic!("{name}: {installed:?} where {refusal:?} stands"),
        }
    }
}

/// A list read that does not answer inside the install's budget ends the install refused with the request kept.
/// The scripted controller holds the driver's read of the list. The install ends with the verdict of an open
/// read and hands the driver back gone, with no authority, no pair and the medium withheld, and with no
/// reservation command issued. The read is still outstanding and its request is not freed: it stays with the
/// driver until the detach of the hand-back's stop completes it, and the drop behind that detach frees it with
/// the slots.
///
/// The rows: a read still open at the admin deadline; a read under which an admin poll fails, which is gone
/// with the poll's code; and the budget, where the poll of the confirming Get Features outlasts the admin
/// timeout, the command completes in it, and the list read, which waits inside the same timeout, is polled once
/// and no more. A read that took a timeout of its own would be polled until that timeout passed.
#[test]
fn an_install_whose_list_read_stays_open_ends_refused_and_keeps_the_request_until_the_detach() {
    use super::disk_tests::advertise_notices;
    use super::statistics::StatisticsFailure;
    const SPENT: Duration = Duration::from_millis(60);
    /// A row: its address, its name, the admin timeout, what is scripted behind the attach, and the code the
    /// driver is gone with.
    type Row = (&'static str, &'static str, u64, fn(), Option<i32>);
    let rows: [Row; 3] = [
        (
            "0000:bb:08.0",
            "a read still open at the admin deadline",
            1,
            || {},
            None,
        ),
        (
            "0000:bb:09.0",
            "a failed admin poll under the read",
            CONFIG.timeout_admin_us,
            || SCRIPT.with_borrow_mut(|script| script.admin_rc.extend([1, 1, -libc::ENXIO])),
            Some(libc::ENXIO),
        ),
        (
            "0000:bb:0a.0",
            "a confirmation that spent the budget",
            50_000,
            || {
                // The next admin poll is the Set Features'; the one behind it is the confirming Get Features'.
                SCRIPT.with_borrow_mut(|script| {
                    script.polling = Some(Box::new(|| {
                        SCRIPT.with_borrow_mut(|script| {
                            script.polling = Some(Box::new(|| std::thread::sleep(SPENT)));
                        });
                    }));
                });
            },
            None,
        ),
    ];
    for (bdf, name, timeout_admin_us, scripted, code) in rows {
        let rig = rig(bdf);
        let config = SpdkConfig {
            timeout_admin_us,
            ..CONFIG
        };
        advertise_notices();
        let record = rig.local();
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked_under(&mut registration, config);
        let attached = calls().len();
        SCRIPT.with_borrow_mut(|script| script.driver_list_held = true);
        scripted();
        let freed = super::disk::FREED.get();
        let refused = pending
            .install_restart(&registration, record)
            .expect_err("the list read stayed open");
        let log = commands(&calls()[attached..]);
        let ConnectError::Unready(disk, Unready::Install(error)) = refused else {
            panic!("{name}: {refused:?}");
        };
        let mut disk = *disk;
        assert_eq!(
            error,
            SpdkAttachError::ChangedList(ListVerdict::Open),
            "{name}"
        );
        assert!(disk.medium_withheld() && disk.lost(), "{name}");
        assert_eq!(
            (disk.authority_pair(), disk.pair(), disk.gates().1),
            (None, None, false),
            "{name}: no authority and no pair"
        );
        assert!(
            !log.contains(&Call::LogPage) && reservation_calls().is_empty(),
            "{name}: no statistics request and no reservation command: {log:?}"
        );
        let listed = log.iter().position(|call| *call == Call::ChangedList);
        let polled = listed.map_or(&[][..], |at| &log[at + 1..]);
        assert!(
            !polled.is_empty() && polled.iter().all(|call| *call == Call::Admin),
            "{name}: admin polls alone behind the read's submit, and no second read of the cache: {log:?}"
        );
        if timeout_admin_us > 1 {
            assert_eq!(
                polled.len(),
                1,
                "{name}: the list read is polled once: {log:?}"
            );
        }
        let logged = calls().len();
        let handle = disk.statistics();
        handle.request();
        disk.service();
        assert_eq!(
            handle.latest().map(|reading| reading.outcome),
            Some(Err(StatisticsFailure::DeviceGone(code))),
            "{name}"
        );
        assert_eq!(
            calls().len(),
            logged,
            "{name}: a gone driver's statistics request makes no native call"
        );
        assert_eq!(
            (
                SCRIPT.with_borrow(|script| script.lists.len()),
                super::disk::FREED.get() - freed
            ),
            (1, 0),
            "{name}: the read is outstanding and nothing of the driver is freed"
        );
        released(Handed::Driver(disk), registration);
        assert_eq!(
            (
                SCRIPT.with_borrow(|script| script.lists.len()),
                super::disk::FREED.get() - freed
            ),
            (0, 2),
            "{name}: the detach completes the read, and the drop frees the slots and the request"
        );
    }
}

/// The withheld attach sends no Host Identifier, and its connect's own polls can serve a namespace notice. On a
/// controller that advertises notices it reads the Changed Namespace List ahead of its queue pair, through the
/// driver's one submit, and takes the second read of the cache behind the read's poll. The scripted connect of
/// the first row serves a notice that names another namespace, and the attach's own namespace then changes with
/// no notice raised and the cache unchanged: the attach ends refused with no queue pair, no lease and its address
/// and device lock free. With an empty list the attach goes on, and its native calls are those of the attach to a
/// controller that advertises no notices with the list's submit, one admin poll and the second read ahead of the
/// queue pair.
#[test]
fn the_withheld_attach_resolves_a_notice_of_its_connect_by_the_changed_namespace_list_ahead_of_its_queue_pair()
 {
    use super::disk_tests::{advertise_notices, serve_masked_change};
    let quiet = {
        let rig = rig("0000:bb:0b.0");
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked(&mut registration);
        let log = calls();
        released(Handed::Pending(pending), registration);
        log
    };
    let allocated = quiet.iter().position(|call| *call == Call::AllocQpair);
    let allocated = allocated.expect("the quiet attach allocated its queue pair");
    let first = &quiet[2..allocated];
    assert_eq!(
        quiet[..2],
        [Call::ConnectOptions, Call::Connect],
        "premise: the first read of the cache stands between the connect and the queue pair"
    );
    {
        let rig = rig("0000:bb:0c.0");
        advertise_notices();
        Scripted::on_connect(Box::new(|| serve_masked_change(&[2])));
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let refused = rig.attach(&mut registration).err();
        let log = calls();
        assert_eq!(
            refused,
            Some(SpdkAttachError::ChangedList(ListVerdict::Named)),
            "{log:?}"
        );
        let (served, sector) = SCRIPT.with_borrow(|script| {
            let sector = script.facts.map(|facts| facts.sector_size);
            (script.notices.served, sector)
        });
        assert_eq!(
            (served, sector),
            (1, Some(512)),
            "the connect served one notice, and the cache shows no change"
        );
        let mut expected = quiet[..allocated].to_vec();
        expected.extend([Call::ChangedList, Call::Admin, Call::Detach]);
        assert_eq!(
            log, expected,
            "no Host Identifier, no second read and no queue pair"
        );
        assert_eq!(registration.devices(), 0, "a refused attach leases nothing");
        let entry = rig.setup.lock.mappings().unwrap().nvme.unwrap();
        assert!(
            !attached().contains("0000:bb:0c.0")
                && super::disk::DeviceClaim::acquire(rig.setup.host(), &entry).is_ok(),
            "the refused attach left its address and its device lock free"
        );
    }
    let rig = rig("0000:bb:0d.0");
    advertise_notices();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    let mut expected = quiet[..allocated].to_vec();
    expected.extend([Call::ChangedList, Call::Admin]);
    expected.extend(first.iter().filter(|call| **call != Call::Pci));
    expected.extend(&quiet[allocated..]);
    assert_eq!(
        calls(),
        expected,
        "one admin round trip and the second read more"
    );
    released(Handed::Pending(pending), registration);
}

#[test]
fn an_install_refuses_a_controller_that_reads_not_ready_ahead_of_every_command() {
    let rig = rig("0000:b7:12.0");
    let record = rig.local();
    let own = record.pair();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    SCRIPT.with_borrow_mut(|script| script.registers.clear());
    let refused = pending
        .install_restart(&registration, record)
        .expect_err("the registers read a disabled controller");
    assert!(matches!(refused, ConnectError::Controller(_)));
    assert!(
        !commanded(),
        "the refusal stands ahead of every command: {:?}",
        calls()
    );
    assert!(handed_back(refused, registration, own, &rig.arena).is_none());
}

/// A namespace that changes behind the attach refuses the install at its second read: ahead of the identifier where
/// the change stands before the install, and behind the confirmation where a notice of the confirming polls brings
/// it, with the authority still withheld. The rows with no notice change the scripted layer's cache itself, a
/// state SPDK's cache reaches only through an admin poll: they hold each term of the install's compare, and not a
/// change a device makes with no notice, which a read of the cache does not see.
#[test]
fn an_install_refuses_a_namespace_that_changed_behind_the_attach_or_under_its_own_admin_polls() {
    use super::super::identify_tests::SERIAL;
    use crate::storage::IdentityPart;
    type Change = fn(&mut super::disk_tests::Script);
    let shrink: Change = |script| script.facts.as_mut().unwrap().sectors -= 8;
    let namespace = || SpdkAttachError::Identity(IdentityPart::Namespace);
    let serial = SpdkAttachError::Identity(IdentityPart::Serial {
        read: Some(format!("X{}", &SERIAL[1..])),
    });
    let rows: [(&str, Change, bool, SpdkAttachError); 6] = [
        ("0000:b7:13.0", shrink, false, SpdkAttachError::Geometry),
        ("0000:b7:14.0", shrink, true, SpdkAttachError::Geometry),
        (
            "0000:b8:04.0",
            |script| script.controller.as_mut().unwrap().sn[0] = b'X' as i8,
            false,
            serial,
        ),
        (
            "0000:b8:05.0",
            |script| script.list_namespaces(&[], 1),
            false,
            namespace(),
        ),
        (
            "0000:b8:06.0",
            |script| script.namespace_data.as_mut().unwrap().nuse += 1,
            false,
            namespace(),
        ),
        (
            "0000:b8:07.0",
            |script| script.facts.as_mut().unwrap().max_queue_size = 128,
            false,
            namespace(),
        ),
    ];
    for (bdf, change, noticed, expected) in rows {
        let rig = rig(bdf);
        let record = rig.local();
        let own = record.pair();
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked(&mut registration);
        if noticed {
            super::disk_tests::notice_at_next_admin_poll(change);
        } else {
            SCRIPT.with_borrow_mut(change);
        }
        let refused = pending
            .install_restart(&registration, record)
            .expect_err("the controller or its namespace changed");
        assert_eq!(
            calls().contains(&Call::SetFeature),
            noticed,
            "{bdf}: a change that stands before the install refuses ahead of the identifier"
        );
        let error = install_refusal(handed_back(refused, registration, own, &rig.arena));
        assert_eq!(error, expected, "{bdf}");
    }
}

/// The limits the attach derived do not hold every fact they were derived from: a namespace whose largest
/// transfer changes above the driver's largest command, or whose boundary moves within one command's split,
/// derives the same limits. The install holds the transfer facts the attach kept to the ones it reads: it
/// refuses a change that stands before the install ahead of the identifier, and one that a notice of its own
/// admin polls brings at its second read. The rows with no notice change the scripted layer's cache itself, as
/// in the case above: they hold the compare's two terms.
#[test]
fn an_install_refuses_a_transfer_fact_that_changed_under_equal_derived_limits() {
    use crate::storage::IdentityPart;
    type Change = fn(&mut super::disk_tests::Script);
    let larger: Change = |script| script.facts.as_mut().unwrap().max_transfer = 1024 << 10;
    let moved: Change = |script| script.facts.as_mut().unwrap().boundary = 513;
    let rows: [(&str, Change, bool); 4] = [
        ("0000:b8:0c.0", larger, false),
        ("0000:b8:11.0", moved, false),
        ("0000:b8:12.0", larger, true),
        ("0000:b8:13.0", moved, true),
    ];
    for (bdf, change, noticed) in rows {
        let rig = rig(bdf);
        let record = rig.local();
        let own = record.pair();
        SCRIPT.with_borrow_mut(|script| {
            let facts = script.facts.as_mut().unwrap();
            (facts.max_transfer, facts.boundary) = (512 << 10, 512);
        });
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked(&mut registration);
        let mut changed = super::disk_tests::Script::default();
        changed.facts = SCRIPT.with_borrow(|script| script.facts);
        let attached = changed.facts.unwrap().limits(CONFIG.queue_depth);
        change(&mut changed);
        assert_eq!(
            changed.facts.unwrap().limits(CONFIG.queue_depth),
            attached,
            "{bdf}: premise: the changed fact derives the limits the attach derived"
        );
        if noticed {
            super::disk_tests::notice_at_next_admin_poll(change);
        } else {
            SCRIPT.with_borrow_mut(change);
        }
        let refused = pending
            .install_restart(&registration, record)
            .expect_err("a transfer fact of the namespace changed behind the attach");
        assert_eq!(calls().contains(&Call::SetFeature), noticed, "{bdf}");
        let error = install_refusal(handed_back(refused, registration, own, &rig.arena));
        assert_eq!(
            error,
            SpdkAttachError::Identity(IdentityPart::Namespace),
            "{bdf}"
        );
    }
}

#[test]
fn an_install_under_an_authority_formed_before_the_mappings_file_changed_refuses_at_its_own_read() {
    use super::disk::InstallRefusal;
    type Change = fn(&mut crate::bind::Mappings);
    let rows: [(&str, Change, SpdkAttachError); 2] = [
        (
            "0000:b8:08.0",
            |mappings| mappings.boot = "6f2a9a1c-0000-4000-8000-000000000002".into(),
            SpdkAttachError::Stale,
        ),
        (
            "0000:b8:09.0",
            |mappings| mappings.nvme.as_mut().unwrap().capacity += 1 << 20,
            SpdkAttachError::Authority(AdmissionError::Binding),
        ),
    ];
    for (bdf, change, expected) in rows {
        let rig = rig(bdf);
        let record = rig.local();
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked(&mut registration);
        let (host, lock) = (rig.setup.host(), &rig.setup.lock);
        let entry = lock.mappings().unwrap().nvme.unwrap();
        let authority = super::disk::restart_authority(host, lock, record, None)
            .expect("the admission passes over the file as attached");
        let mut mappings = lock.mappings().unwrap();
        change(&mut mappings);
        mappings.write(&rig.setup.state.join("mappings")).unwrap();
        let mut disk = pending.into_disk();
        let logged = calls().len();
        let error = match disk.install(host, lock, &registration, (&entry, CONFIG), authority) {
            Err(InstallRefusal::Unready(Unready::Install(error))) => error,
            Err(InstallRefusal::Unready(other)) => panic!("{bdf}: the install refused {other:?}"),
            Err(InstallRefusal::Controller) => panic!("{bdf}: the install refused the controller"),
            Ok(pair) => panic!("{bdf}: the install gave the authority of {pair:?}"),
        };
        assert_eq!(error, expected, "{bdf}");
        assert_eq!(
            calls().len(),
            logged,
            "{bdf}: the refusal precedes every native call"
        );
        assert!(disk.medium_withheld(), "{bdf}");
        assert_eq!(disk.authority_pair(), None, "{bdf}");
        released(Handed::Driver(disk), registration);
        assert!(!attached().contains(bdf));
    }
}

/// The records and the inputs of a restart over `local`, the state directory's record: a shard record that names
/// the volume active and a volume record that enrolls the record's pair for this host.
fn restart_records(
    local: &LocalRecord,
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
    let shard = ShardRecord {
        active: volume,
        ..restart_tests::shard_record(1)
    };
    let records = restart_tests::store(shard, enrolled);
    let inputs = crate::host::inputs::Inputs::new(
        crate::storage::store_tests::shard(),
        holder,
        bounds,
        limits(),
        4,
    )
    .unwrap();
    (records, inputs)
}

/// The restart: its sequence checks the store's records, the binding and the enrollment, and its first device
/// call runs the install on the one attachment the stage made ahead of those records.
#[test]
fn a_restart_reaches_its_fencing_boundary_through_the_install_on_the_withheld_attachment() {
    use crate::host::HostGate;
    use crate::host::fencer::{Fencer, Release};
    use crate::host::inputs::restart;
    use crate::storage::store_tests::client;
    let rig = rig("0000:b7:15.0");
    let local = rig.local();
    let own = local.pair();
    let (records, inputs) = restart_records(&local);
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let slot = std::cell::RefCell::new(Some(rig.checked(&mut registration)));
    let clock = Ticking::default();
    let (held, leased) = (&slot, &registration);
    let connect = move || {
        let pending = held.borrow_mut().take().expect("the connect runs once");
        pending.install_restart(leased, local)
    };
    let mut fencer = Fencer::new(
        &HostGate::qualified(),
        connect,
        limits(),
        &rig.arena,
        &clock,
    );
    let restarted = restart(&inputs, &[]).run(&mut client(&records), &rig.setup.lock, &mut fencer);
    assert_eq!(restarted.unwrap().session().target().attempts, 2);
    assert_eq!(
        reservation_calls(),
        [(Call::Report, 0), (Call::Acquire, 2), (Call::Report, 0)]
    );
    assert_eq!(
        calls()
            .iter()
            .filter(|call| **call == Call::Connect)
            .count(),
        1,
        "the sequence ran over the one attachment"
    );
    assert_eq!(
        SCRIPT.with_borrow(|script| script.set_host_ids.clone()),
        [own.exhid.bytes()]
    );
    let Release::Driver(disk) = fencer.release() else {
        panic!("the restart left nothing outstanding");
    };
    assert!(slot.borrow().is_none() && disk.medium_withheld());
    released(Handed::Driver(disk), registration);
    assert!(!attached().contains("0000:b7:15.0"));
}

/// The wrong pair: a connect that installs under another record than the one the state directory holds, of
/// another host identifier or of the same identifier under another key, refuses at the install, ahead of every
/// command. A fencer compares the connected pair's identifier alone, so the second record would pass its step:
/// the install's own compare ends the sequence with no identifier set, no reservation command sent and no
/// attempt spent, and the fencer hands the driver back withheld.
#[test]
fn a_restart_whose_connect_installs_another_record_than_the_stored_one_refuses_at_the_install() {
    use crate::failover::fresh::tests::shard_now;
    use crate::failover::identity::{Epoch, Key};
    use crate::host::HostGate;
    use crate::host::fencer::{Fencer, Release};
    use crate::host::inputs::restart;
    use crate::storage::store_tests::client;
    for (bdf, same_identifier) in [("0000:b7:16.0", false), ("0000:b8:0e.0", true)] {
        let rig = rig(bdf);
        let local = rig.local();
        let stored = local.pair();
        let (records, inputs) = restart_records(&local);
        let attempts = shard_now(&records).attempts;
        let other = if same_identifier {
            let epoch = Epoch::new(stored.key.epoch().get() + 1).unwrap();
            let key = Key::new(epoch, stored.key.incarnation());
            LocalRecord::fresh(local.binding().clone(), key, || Some(stored.exhid.bytes()))
        } else {
            LocalRecord::fresh(local.binding().clone(), stored.key, || Some([7; 16]))
        }
        .unwrap();
        assert_ne!(other.pair(), stored, "premise: the pairs differ");
        assert_eq!(other.pair().exhid == stored.exhid, same_identifier);
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let slot = std::cell::RefCell::new(Some(rig.checked(&mut registration)));
        let clock = Ticking::default();
        let at_install = std::cell::Cell::new(false);
        let (held, leased, seen) = (&slot, &registration, &at_install);
        let connect = move || {
            let pending = held.borrow_mut().take().expect("the connect runs once");
            let connected = pending.install_restart(leased, other);
            let record = SpdkAttachError::Authority(AdmissionError::Record);
            seen.set(matches!(
                &connected,
                Err(ConnectError::Unready(_, Unready::Install(error))) if *error == record
            ));
            connected
        };
        let mut fencer = Fencer::new(
            &HostGate::qualified(),
            connect,
            limits(),
            &rig.arena,
            &clock,
        );
        let refused = restart(&inputs, &[])
            .run(&mut client(&records), &rig.setup.lock, &mut fencer)
            .expect_err("the connect installed another record than the stored one");
        assert!(
            at_install.get(),
            "{bdf}: the install refuses the record: {:?}",
            refused.check
        );
        assert!(
            !commanded(),
            "{bdf}: no identifier and no reservation command: {:?}",
            calls()
        );
        assert_eq!(
            shard_now(&records).attempts,
            attempts,
            "{bdf}: no attempt is spent"
        );
        let Release::Driver(disk) = fencer.release() else {
            panic!("{bdf}: the refused restart hands its driver back");
        };
        assert!(disk.medium_withheld() && disk.pair().is_none(), "{bdf}");
        released(Handed::Driver(disk), registration);
    }
}

/// The controller's readiness is read again behind the two commands: a controller whose registers read ready
/// ahead of the install and disabled behind the confirming read gets no authority, though both commands
/// completed.
#[test]
fn an_install_whose_controller_reads_not_ready_behind_the_confirming_read_gives_no_authority() {
    let rig = rig("0000:b8:0d.0");
    let record = rig.local();
    let own = record.pair();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    SCRIPT.with_borrow_mut(|script| {
        script.registers.clear();
        script.registers.push_back(ready_masks());
    });
    let refused = pending
        .install_restart(&registration, record)
        .expect_err("the registers read a disabled controller behind the commands");
    assert!(matches!(refused, ConnectError::Controller(_)));
    assert_eq!(
        SCRIPT.with_borrow(|script| script.feature_host_id),
        own.exhid.bytes(),
        "premise: both commands completed"
    );
    assert!(reservation_calls().is_empty());
    assert!(handed_back(refused, registration, own, &rig.arena).is_none());
}

/// A controller that reports Controller Fatal Status gets no authority at either readiness sample of the install,
/// though its registers read enabled and ready: at the first sample the refusal stands ahead of every command, and
/// at the second both commands completed. The second row serves the first sample a healthy register pair.
#[test]
fn an_install_whose_controller_reports_a_fatal_status_at_either_sample_gives_no_authority() {
    const CSTS_CFS: u32 = 1 << 1;
    for (bdf, early) in [("0000:b8:14.0", true), ("0000:b8:15.0", false)] {
        let rig = rig(bdf);
        let record = rig.local();
        let own = record.pair();
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked(&mut registration);
        let (en, rdy) = ready_masks();
        assert_eq!(rdy & CSTS_CFS, 0, "premise: the ready mask is another bit");
        SCRIPT.with_borrow_mut(|script| {
            script.registers.clear();
            if !early {
                script.registers.push_back((en, rdy));
            }
            script.registers.push_back((en, rdy | CSTS_CFS));
        });
        let refused = pending
            .install_restart(&registration, record)
            .expect_err("the registers read a fatal status");
        assert!(matches!(refused, ConnectError::Controller(_)), "{bdf}");
        assert!(
            SCRIPT.with_borrow(|script| script.registers.is_empty()),
            "{bdf}: premise: the install read the fatal sample"
        );
        if early {
            assert!(!commanded(), "{bdf}: ahead of every command: {:?}", calls());
        } else {
            assert_eq!(
                SCRIPT.with_borrow(|script| script.feature_host_id),
                own.exhid.bytes(),
                "{bdf}: premise: both commands completed"
            );
        }
        assert!(reservation_calls().is_empty(), "{bdf}");
        assert!(
            handed_back(refused, registration, own, &rig.arena).is_none(),
            "{bdf}"
        );
    }
}

/// The fresh sequence of `connect_tests`' fixtures over `rig`, whose connect installs on the handle `slot` holds:
/// the sequence's result, and what its fencer released.
fn fresh_through<'a, 'l>(
    rig: &'a Rig,
    clock: &'a Ticking,
    store: &crate::storage::store::sim::Shared,
    slot: &std::cell::RefCell<Option<Pending<'l, Scripted>>>,
    registration: &ArenaRegistration<'_>,
    stall_register: bool,
) -> (
    Result<crate::failover::fresh::Activated, crate::failover::fresh::Refused>,
    crate::host::fencer::Release<'a, SpdkDisk<'l, Scripted>>,
) {
    use crate::bind::authority_tests::owner_records;
    use crate::failover::fresh::Refusals;
    use crate::failover::fresh::tests::{fresh_of, holder, plane, shard_now};
    use crate::host::HostGate;
    use crate::host::fencer::Fencer;
    use crate::storage::store_tests::{client, shard};
    let mut records = owner_records(&rig.setup);
    let authority = rig.setup.state.join("authority");
    let lock = &rig.setup.lock;
    let connect = move || {
        assert_eq!(
            shard_now(store).attempts,
            1,
            "the install follows the acknowledged bump"
        );
        assert!(
            authority.exists(),
            "the fresh path persisted its local record ahead of the install"
        );
        let own = lock.local().unwrap().pair();
        super::connect_tests::script_holder(own);
        SCRIPT.with_borrow_mut(|script| script.feature_host_id = [0; 16]);
        let pending = slot.borrow_mut().take().expect("the connect runs once");
        let connected = pending.install_fresh(&Placement, registration);
        if stall_register {
            SCRIPT.with_borrow_mut(|script| script.finished.extend([0; 1 << 12]));
        }
        connected
    };
    let mut fencer = Fencer::new(&HostGate::qualified(), connect, limits(), &rig.arena, clock);
    let outcome = fresh_of(shard(), holder()).run(
        &mut client(store),
        &mut plane(),
        &mut records,
        &mut fencer,
        &mut Refusals::default(),
    );
    (outcome, fencer.release())
}

/// The cold promotion: a fresh volume holds no local record when the stage attaches its controller. The fresh
/// path persists its record, enrolls and bumps `E`, and its connect then installs the record's pair on the one
/// attachment: the identifier the controller holds is the one the install set, with no second connect.
#[test]
fn a_fresh_volume_attached_with_no_local_record_is_promoted_behind_its_acknowledged_bump() {
    use crate::failover::fresh::tests::{
        local_record, shard_now, shard_record, store, volume_record,
    };
    use crate::host::fencer::Release;
    let rig = rig("0000:b7:17.0");
    std::fs::remove_file(rig.setup.state.join("authority")).unwrap();
    let store = store(shard_record(0), volume_record());
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let slot = std::cell::RefCell::new(Some(rig.checked(&mut registration)));
    assert!(!commanded(), "the attach sent no identifier");
    let clock = Ticking::default();
    let (activated, released_by) = fresh_through(&rig, &clock, &store, &slot, &registration, false);
    let activated = activated.unwrap();
    assert_eq!(activated.session().target().attempts, 1);
    assert_eq!(shard_now(&store).attempts, 1);
    let own = rig.local().pair();
    assert_eq!(own.key, local_record().pair().key);
    assert_eq!(
        SCRIPT.with_borrow(|script| (script.set_host_ids.clone(), script.connected.clone())),
        (
            vec![own.exhid.bytes()],
            Some(([0; 16], "0000:b7:17.0".to_owned()))
        ),
        "the one connect sent no identifier, and the install set the persisted record's"
    );
    assert_eq!(
        calls()
            .iter()
            .filter(|call| **call == Call::Connect)
            .count(),
        1
    );
    assert_eq!(
        reservation_calls(),
        [(Call::Register, 0), (Call::Acquire, 0), (Call::Report, 0)]
    );
    let Release::Driver(disk) = released_by else {
        panic!("the activated sequence left nothing outstanding");
    };
    assert!(
        !disk.medium_withheld(),
        "the fresh fencer's gate pass for the own pair admitted the activation unit"
    );
    released(Handed::Driver(disk), registration);
    assert!(!attached().contains("0000:b7:17.0"));
}

/// The rejected compare-and-swap, and the one of unknown outcome: a fresh sequence whose bump the store refuses,
/// or answers with a timeout behind a commit, never runs its connect. The handle stays with the stage, no
/// identifier reaches the controller, and the unused connect ends through the proven release.
#[test]
fn a_fresh_sequence_whose_bump_is_refused_never_installs_and_leaves_the_handle_for_its_stop() {
    use crate::failover::fresh::Check;
    use crate::failover::fresh::tests::{shard_now, shard_record, store, volume_record};
    use crate::host::fencer::Release;
    use crate::storage::store::sim::Arm;
    let bumps = [
        ("0000:b7:18.0", Arm::Unsent, 0),
        ("0000:b8:01.0", Arm::Timeout { commit: true }, 1),
    ];
    for (bdf, bump, attempts) in bumps {
        let rig = rig(bdf);
        std::fs::remove_file(rig.setup.state.join("authority")).unwrap();
        let store = store(shard_record(0), volume_record());
        for arm in [Arm::Pass, Arm::Pass, Arm::Pass, bump] {
            store.schedule(arm);
        }
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let slot = std::cell::RefCell::new(Some(rig.checked(&mut registration)));
        let clock = Ticking::default();
        let (refused, released_by) =
            fresh_through(&rig, &clock, &store, &slot, &registration, false);
        let refused = refused.expect_err("the bump was refused or its outcome is unknown");
        assert!(
            matches!(refused.check, Check::Bump(_)),
            "{:?}",
            refused.check
        );
        assert_eq!(shard_now(&store).attempts, attempts, "{bdf}");
        assert!(matches!(released_by, Release::Unconnected));
        assert!(!commanded(), "no identifier and no reservation command");
        let pending = slot
            .borrow_mut()
            .take()
            .expect("the handle stayed with the stage");
        released(Handed::Pending(pending), registration);
        assert!(!attached().contains(bdf));
    }
}

/// A fencer's table that still owns a command is handed back as it is: its stop quiesces the table, proves the
/// controller's stop and releases the driver for the detach.
#[test]
fn a_table_that_owns_a_command_is_handed_back_and_its_stop_is_proven() {
    use crate::failover::fresh::tests::{shard_record, store, volume_record};
    use crate::host::fencer::Release;
    let rig = rig("0000:b7:19.0");
    let store = store(shard_record(0), volume_record());
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let slot = std::cell::RefCell::new(Some(rig.checked(&mut registration)));
    let clock = Ticking::default();
    let (refused, released_by) = fresh_through(&rig, &clock, &store, &slot, &registration, true);
    assert_eq!(
        refused.unwrap_err().check,
        crate::failover::fresh::Check::Register(crate::failover::restart::Failed(None))
    );
    let Release::Outstanding(table) = released_by else {
        panic!("a Register that never completes keeps its table");
    };
    released(Handed::Table(table), registration);
    assert!(!attached().contains("0000:b7:19.0"));
}

#[test]
fn a_table_whose_command_the_controller_still_owns_stays_unproven_with_no_patience_and_is_handed_back()
 {
    use crate::failover::fresh::tests::{shard_record, store, volume_record};
    use crate::host::fencer::Release;
    let rig = rig("0000:b8:02.0");
    let store = store(shard_record(0), volume_record());
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let slot = std::cell::RefCell::new(Some(rig.checked(&mut registration)));
    let clock = Ticking::default();
    let (_, released_by) = fresh_through(&rig, &clock, &store, &slot, &registration, true);
    let Release::Outstanding(table) = released_by else {
        panic!("a Register that never completes keeps its table");
    };
    SCRIPT.with_borrow_mut(|script| script.registers.extend([ready_masks(); 8]));
    let unproven = Handed::Table(table)
        .stop(Duration::ZERO)
        .err()
        .expect("the controller still owns the table's command");
    assert_eq!(unproven.cause, StopCause::Table);
    assert_eq!(
        unproven.cause.to_string(),
        "the fencer's table stayed unquiesced"
    );
    assert!(
        matches!(unproven.held, Handed::Table(_)),
        "the table comes back with its command"
    );
    assert!(attached().contains("0000:b8:02.0"));
    assert!(!calls().contains(&Call::Detach));
    assert_eq!(
        registration.devices(),
        1,
        "the lease stays counted, and the undo refuses while a device is counted"
    );
    released(unproven.held, registration);
    assert!(!attached().contains("0000:b8:02.0"));
}

#[test]
fn a_driver_whose_stop_proof_an_earlier_stop_took_reports_the_missing_proof_and_comes_back() {
    let rig = rig("0000:b8:03.0");
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let mut disk = rig.checked(&mut registration).into_disk();
    while disk.quiesce() != QuiesceStatus::Stopped {}
    let proof = disk.stop_proof().expect("the first stop gives the proof");
    let unproven = Handed::Driver(disk)
        .stop(PATIENCE)
        .err()
        .expect("the stopped driver holds no proof");
    assert_eq!(unproven.cause, StopCause::Proof);
    assert_eq!(
        unproven.cause.to_string(),
        "the controller gave no stop proof"
    );
    let Handed::Driver(disk) = unproven.held else {
        panic!("the stop hands the driver back");
    };
    assert!(attached().contains("0000:b8:03.0"));
    registration.device_stopped(proof).unwrap();
    let undone = registration_tests::undone(registration);
    assert!(disk.detach(&undone).is_ok());
    assert!(!attached().contains("0000:b8:03.0"));
}

/// The withheld attach is for a kind whose ownership mechanism is NVMe reservations. A locked mappings file that
/// records a device of another kind, read as it stands and claimed by its stage, refuses ahead of every native
/// call: no controller is connected, no lease is taken and the refusal drops the claim, so the device lock is
/// free.
#[test]
fn the_withheld_attach_refuses_a_kind_that_does_not_reserve_ahead_of_every_lock_and_native_call() {
    const BDF: &str = "0000:b7:1a.0";
    let local = (crate::bind::DeviceKind::Nvme, (0x1d0f, 0xcd01));
    let rig = Rig {
        setup: super::connect_tests::bound_as(BDF, Some(false), Some(local)),
        env: Environment::detached(),
        arena: crate::storage::gate_fixture::arena(),
    };
    super::attach_tests::stamp_pci(rig.setup.host(), BDF, local.1);
    stamp_mark(rig.setup.host(), BDF, MARK);
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let refused = rig.attach(&mut registration).map(|_| ());
    assert_eq!(
        refused,
        Err(SpdkAttachError::Authority(AdmissionError::Binding))
    );
    assert!(calls().is_empty(), "the refusal precedes every native call");
    assert_eq!(registration.devices(), 0, "a refused attach leases nothing");
    assert!(!attached().contains(BDF));
    let entry = rig.setup.lock.mappings().unwrap().nvme.unwrap();
    assert!(
        super::disk::DeviceClaim::acquire(rig.setup.host(), &entry).is_ok(),
        "the refusal dropped the claim, and the device lock is free"
    );
}

/// The checked inventory: an inventory that differs from the locked mappings file, in its boot or in its device
/// entry, refuses by the check the standing connect runs, and one that records no device entry refuses as a
/// record with none, each ahead of every native call. The inventory the file holds then attaches.
#[test]
fn the_withheld_attach_refuses_an_inventory_the_locked_file_differs_from() {
    let rig = rig("0000:b7:1f.0");
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let host = rig.setup.host();
    let attach = |registration: &mut ArenaRegistration<'_>, inventory: &crate::bind::Mappings| {
        let lock = &rig.setup.lock;
        let claim = rig.claim(Some(InstanceMark::of(MARK))).unwrap();
        let claimed = (limits(), claim);
        Pending::<Scripted>::attach(host, lock, registration, CONFIG, inventory, claimed)
            .map(|_| ())
    };
    let held = rig.setup.lock.mappings().unwrap();
    let mut moved = held.clone();
    moved.nvme.as_mut().unwrap().capacity += 1 << 20;
    let mut stale = held.clone();
    stale.boot = "6f2a9a1c-0000-4000-8000-000000000002".into();
    let mut absent = held.clone();
    absent.nvme = None;
    let binding = SpdkAttachError::Authority(AdmissionError::Binding);
    let record = SpdkAttachError::Identity(crate::storage::IdentityPart::Record);
    for (inventory, expected) in [(&moved, &binding), (&stale, &binding), (&absent, &record)] {
        assert_eq!(attach(&mut registration, inventory).as_ref(), Err(expected));
        assert!(calls().is_empty(), "the refusal precedes every native call");
        assert_eq!(registration.devices(), 0, "a refused attach leases nothing");
    }
    assert!(!attached().contains("0000:b7:1f.0"));
    let pending = rig.checked(&mut registration);
    released(Handed::Pending(pending), registration);
}

/// A controller whose failure flag reads set behind the confirming read left the running state: the install
/// gives it no authority though both commands succeeded. The script's first answer is the install's first
/// readiness sample, which reads the flag clear.
#[test]
fn an_install_whose_controller_fails_under_its_admin_commands_gives_no_authority() {
    let rig = rig("0000:b7:1b.0");
    let record = rig.local();
    let own = record.pair();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    SCRIPT.with_borrow_mut(|script| script.failed.extend([false, false, true]));
    let refused = pending
        .install_restart(&registration, record)
        .expect_err("the controller failed");
    assert!(matches!(refused, ConnectError::Controller(_)));
    assert_eq!(
        SCRIPT.with_borrow(|script| script.feature_host_id),
        own.exhid.bytes(),
        "premise: both commands completed"
    );
    let ConnectError::Controller(disk) = refused else {
        unreachable!("matched above")
    };
    assert!(disk.medium_withheld() && disk.lost());
    assert_eq!((disk.authority_pair(), disk.gates().1), (None, false));
    released(Handed::Driver(*disk), registration);
}

/// A controller whose failure flag reads set behind the Set Features left the running state under the set: the
/// install answers for the controller and sends no confirming read. The script's first answer is the install's
/// first readiness sample, which reads the flag clear.
#[test]
fn an_install_whose_controller_fails_under_the_set_answers_for_the_controller_and_sends_no_read() {
    let rig = rig("0000:b8:0f.0");
    let record = rig.local();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    SCRIPT.with_borrow_mut(|script| script.failed.extend([false, true]));
    let refused = pending
        .install_restart(&registration, record)
        .expect_err("the controller failed under the set");
    assert!(
        matches!(refused, ConnectError::Controller(_)),
        "{refused:?}"
    );
    assert!(calls().contains(&Call::SetFeature) && !calls().contains(&Call::GetFeature));
    let ConnectError::Controller(disk) = refused else {
        unreachable!("matched above")
    };
    assert!(disk.medium_withheld() && disk.lost());
    assert_eq!((disk.authority_pair(), disk.pair()), (None, None));
    released(Handed::Driver(*disk), registration);
}

/// The fresh path's wrong pair: a local record under another key than the assignment's refuses at the admission
/// the standing attach runs, and no identifier reaches the controller.
#[test]
fn a_fresh_install_over_a_record_of_another_key_than_the_assignment_s_refuses_at_the_admission() {
    let mut rig = rig("0000:b7:1c.0");
    let seeded = rig.local();
    let key = crate::failover::identity::Key::decode((1 << 32) | 2).unwrap();
    assert_ne!(
        key.incarnation(),
        seeded.pair().key.incarnation(),
        "premise: a key of another incarnation than the assignment's"
    );
    let other = LocalRecord::fresh(seeded.binding().clone(), key, || Some([7; 16])).unwrap();
    rig.setup.lock.persist_local(&other).unwrap();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    let refused = pending
        .install_fresh(&Placement, &registration)
        .expect_err("the record's key is not the assignment's");
    assert!(!calls().contains(&Call::SetFeature));
    let error = install_refusal(handed_back(refused, registration, other.pair(), &rig.arena));
    assert_eq!(error, SpdkAttachError::Authority(AdmissionError::Key));
}

/// The proven release of an unused connect: the handle's stop proves the disable and gives its proof once, the
/// registration takes the proof and is undone once, the detach takes the undo's proof, and the arena releases
/// last, with nothing held.
#[test]
fn an_unused_connect_s_handle_stops_with_its_proof_and_the_arena_releases_last() {
    let rig = rig("0000:b7:1d.0");
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    assert_eq!(registration.devices(), 1);
    let stopped = Handed::Pending(pending)
        .stop(PATIENCE)
        .unwrap_or_else(|unproven| panic!("{}", unproven.cause));
    let (other_env, other_arena) = (Environment::detached(), registration_tests::new_arena());
    let other = registration_tests::undone(registration_tests::ready(&other_env, &other_arena));
    let mut stopped = stopped
        .detach(&other)
        .expect_err("the detach rests on the proof of its own registration's undo");
    assert!(attached().contains("0000:b7:1d.0"));
    registration
        .device_stopped(stopped.proof().expect("the proof"))
        .unwrap();
    assert_eq!(registration.devices(), 0);
    let undone = registration_tests::undone(registration);
    assert!(stopped.detach(&undone).is_ok());
    assert!(!attached().contains("0000:b7:1d.0"));
    assert!(
        !commanded(),
        "the release sent no identifier, reservation or medium command"
    );
    let Rig { arena, .. } = rig;
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
}

/// The hold: a stop whose disable stays unproven parks nothing and reports its cause with the driver it held.
/// The controller stays attached with its lease counted, so the registration refuses its undo and the arena
/// refuses its release: what the controller can still reach stays for the process's life.
#[test]
fn a_stop_that_stays_unproven_reports_its_cause_and_holds_the_controller_the_lease_and_the_arena() {
    use crate::native::RegistrationStep;
    let rig = rig("0000:b7:1e.0");
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    SCRIPT.with_borrow_mut(|script| script.registers.extend([ready_masks(); 8]));
    let unproven = Handed::Pending(pending)
        .stop(Duration::ZERO)
        .err()
        .expect("the registers read an enabled controller");
    assert_eq!(unproven.cause, StopCause::Disable);
    assert_eq!(
        unproven.cause.to_string(),
        "the controller's stop stayed unproven"
    );
    let Handed::Driver(held) = &unproven.held else {
        panic!("an unproven stop of a pending handle hands its driver back");
    };
    assert_eq!(
        held.pair(),
        None,
        "the driver of a handle that was never installed holds no pair"
    );
    assert!(attached().contains("0000:b7:1e.0"));
    assert_eq!(registration.devices(), 1, "the lease stays counted");
    // The undo refuses for the device's lease ahead of every use of the watchdog, so the case arms one over a
    // supervisor that parks no thread: the stage's own would park its worker for good where this thread ran
    // past its deadline, and the watchdog's drop would then wait on that worker.
    let supervisor = std::sync::Arc::new(registration_tests::Recorder::new());
    let watchdog =
        crate::native::Watchdog::arm(Duration::from_secs(60), supervisor.clone()).unwrap();
    let retained = registration
        .unregister(&watchdog)
        .expect_err("the undo refuses under an unproven stop");
    assert_eq!(retained.error.step, RegistrationStep::DeviceStop);
    assert_eq!(supervisor.requests(), 0, "the refusal asks no containment");
    drop(retained);
    drop(unproven);
    assert!(
        !calls().contains(&Call::Detach),
        "the drop detaches nothing"
    );
    assert!(
        attached().contains("0000:b7:1e.0"),
        "the drop leaves the controller attached"
    );
    let Rig { arena, .. } = rig;
    let blocked = arena.release().expect_err("the arena stays mapped");
    assert_eq!(blocked.registrations, 1);
    assert!(super::disk::attached().remove("0000:b7:1e.0"));
}

/// The text of one source of the driver's directory.
fn source(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The limit the withheld module states: the controller keeps the identifier an install confirmed until its
/// reset, and the driver resets a controller at its stop alone. The driver's one disconnect stands in its
/// quiesce, the native layer names SPDK's disconnect once and no reset or reconnect, and no other source of the
/// driver starts one. The bindings' own case holds the generated surface to no reset and no reconnect.
#[test]
fn the_driver_resets_a_controller_at_its_stop_alone() {
    let disk = source("disk.rs");
    let quiesce = disk
        .split_once("    fn quiesce(&mut self) -> QuiesceStatus {\n")
        .map(|(_, body)| body.split_once("\n    }\n").map_or(body, |(body, _)| body))
        .expect("the driver's quiesce");
    assert_eq!(disk.matches("N::disconnect(").count(), 1);
    assert!(
        quiesce.contains("N::disconnect(self.ctrlr.as_ptr())"),
        "the one disconnect is the quiesce's"
    );
    let native = source("native.rs");
    assert_eq!(
        native.matches("sys::spdk_nvme_ctrlr_disconnect(").count(),
        1
    );
    let others = [
        "admin.rs",
        "certify.rs",
        "checks.rs",
        "connect.rs",
        "limits.rs",
        "staging.rs",
        "statistics.rs",
        "withheld.rs",
    ];
    for name in others {
        assert!(!source(name).contains("::disconnect("), "{name}");
    }
    for name in ["disk.rs", "native.rs", "connect.rs", "withheld.rs"] {
        let text = source(name);
        for reset in [
            "spdk_nvme_ctrlr_reset",
            "spdk_nvme_ctrlr_reconnect",
            "N::reset",
            "N::reconnect",
            "fn reset",
            "fn reconnect",
        ] {
            assert!(!text.contains(reset), "{name} names {reset}");
        }
    }
}

/// The install's admission is the standing attach's code: the standing attaches form their authority through
/// `fresh_authority` and `restart_authority`, the installs call the same two, and beside them only the
/// single-reach fresh attach's second read calls an admission of the owner lock. The compare with the locked
/// mappings file is the function the connect runs first. An authority reaches a driver in the connect under an
/// authority, in the install and in the test build's setter, and nowhere else.
#[test]
fn the_install_and_the_standing_attach_share_one_admission_and_one_mappings_check() {
    let disk = source("disk.rs");
    let withheld = source("withheld.rs");
    assert_eq!(
        disk.matches(".prepare_authority(host, metadata)").count(),
        2
    );
    assert_eq!(disk.matches(".restart_authority(host, record)").count(), 1);
    assert!(disk.contains(
        "        let authority = fresh_authority(host, lock, metadata, expected, limited)?;\n        Self::connect_admitted("
    ));
    assert!(
        disk.contains("        let authority = restart_authority(host, lock, record, single)?;\n")
    );
    assert!(withheld.contains("super::disk::restart_authority(&host, lock, record, None)"));
    assert!(
        withheld
            .contains("super::disk::fresh_authority(&host, lock, metadata, Some(&entry), true)")
    );
    assert!(!withheld.contains("prepare_authority(") && !withheld.contains(".restart_authority("));
    assert_eq!(disk.matches("Self::current_entry(host, lock, ").count(), 2);
    assert!(disk.contains("        let binding = &Self::current_entry(host, lock, checked)?;\n"));
    assert!(disk.contains("Self::current_entry(host, lock, Checked::Mapped(&authority))"));
    assert_eq!(
        disk.matches(".install_authority(authority.into_record())")
            .count(),
        3,
        "the connect under an authority, the install and the test build's setter"
    );
    assert_eq!(disk.matches("fn install_authority(").count(), 1);
    assert!(disk.contains(
        "    #[cfg(test)]\n    pub(crate) fn set_authority(&mut self, authority: AttachAuthority) {"
    ));
}
