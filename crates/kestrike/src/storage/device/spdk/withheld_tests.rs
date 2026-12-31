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

use super::attach_tests::{CONFIG, Live, recorded_attach, stop};
use super::connect::{ConnectError, Unready};
use super::connect_tests::{bound, isolated, reservation_calls, restart_records};
use super::device_request_tests::attach_under_one_controller;
use super::disk::{
    BoundClaim, HostIdFailure, PICKS_PER_REMOVAL_READ, SpdkAttachError, SpdkDisk, attached,
};
use super::disk_tests::{Call, SCRIPT, Scripted, calls, device_handle, ready_masks};
use super::withheld::{Handed, Pending, StopCause};
use crate::bind::authority_tests::{Placement, Setup};
use crate::bind::{DEVICE_LOCKS, DeviceKind, DeviceLock, INSTANCE_MARK, InstanceMark};
use crate::failover::admission::AdmissionError;
use crate::failover::evidence::Pair;
use crate::failover::record::LocalRecord;
use crate::failover::records::Reach;
use crate::failover::restart::LocalSource;
use crate::native::{ArenaRegistration, Environment, registration_tests};
use crate::storage::ControllerEvent;
use crate::storage::device::disk::{CommandToken, CompletionSink, DmaRange};
use crate::storage::device::{Exclusion, assume_supplies};
use crate::storage::gate_fixture::{Ticking, foreign, limits};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    BufferArena, DeviceRange, Disk, Fenced, PoolKind, QuiesceStatus, RefusalReason,
    ReservationCommand,
};

const PATIENCE: Duration = Duration::from_secs(5);
const RESERVES: Exclusion = Exclusion::Reservations;

/// The mark of the bound instance that each case's device entry carries and its host shows for the function.
pub(super) const MARK: u64 = 0x5eed;

/// Writes the mark the scripted host shows for the function at `bdf`.
pub(super) fn stamp_mark(host: &crate::bind::Host, bdf: &str, mark: u64) {
    std::fs::write(host.pci(bdf).join(INSTANCE_MARK), format!("{mark}\n")).unwrap();
}

pub(super) fn record_mark(state: &Path, mark: u64) {
    let path = state.join("mappings");
    let text = std::fs::read_to_string(&path).unwrap();
    let rest = text
        .strip_prefix("format=4\n")
        .expect("a record of format 4");
    std::fs::write(&path, format!("format=5\n{rest}nvme.mark={mark}\n")).unwrap();
}

/// A bound scripted controller with the environment and the arena of one case.
pub(super) struct Rig {
    pub(super) setup: Setup,
    pub(super) env: Environment,
    pub(super) arena: BufferArena<TestPlatform>,
}

/// The rig of one case at `bdf`. The rig puts nothing into the process's set of attached addresses; the case's
/// attach does, and the cases of a test process share that set, so `bdf` is an address that no other case of the
/// process uses. `recorded_attach` of `attach_tests.rs` states the rule, which nothing checks.
pub(super) fn rig(bdf: &str) -> Rig {
    let rig = unmarked(bdf);
    record_mark(&rig.setup.state, MARK);
    rig
}

pub(super) fn unmarked(bdf: &str) -> Rig {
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
    pub(super) fn attach<'l>(
        &'l self,
        registration: &mut ArenaRegistration<'_>,
    ) -> Result<Pending<'l, Scripted>, SpdkAttachError> {
        self.attach_under(registration, CONFIG)
    }

    fn attach_under<'l>(
        &'l self,
        registration: &mut ArenaRegistration<'_>,
        config: super::disk::SpdkConfig,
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
    pub(super) fn checked<'l>(
        &'l self,
        registration: &mut ArenaRegistration<'_>,
    ) -> Pending<'l, Scripted> {
        self.checked_under(registration, CONFIG)
    }

    fn checked_under<'l>(
        &'l self,
        registration: &mut ArenaRegistration<'_>,
        config: super::disk::SpdkConfig,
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
pub(super) fn released(handed: Handed<'_, '_, Scripted>, mut registration: ArenaRegistration<'_>) {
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
            crate::bind::fixture::device_acquired_once_free(&locks, bdf).is_ok(),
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
/// refused the same way, and an entry that carries no mark, as one of mappings format 4 does, is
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
            None => {
                std::fs::write(rig.setup.host().pci(bdf).join(INSTANCE_MARK), "none\n").unwrap();
            }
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
fn a_claim_under_the_mark_of_a_format_5_record_holds_the_bound_function_and_refuses_another() {
    use super::attach_tests::script_controller;
    use crate::storage::IdentityPart;
    let bdf = "0000:b9:0c.0";
    let rig = unmarked(bdf);
    let written = rig.setup.lock.mappings().unwrap();
    assert_eq!(written.marks.nvme, None);
    assert_eq!(
        rig.claim(written.marks.nvme).err(),
        Some(SpdkAttachError::Identity(IdentityPart::Unmarked))
    );
    record_mark(&rig.setup.state, MARK);
    let record = rig.setup.lock.mappings().unwrap();
    assert_eq!(record.marks.nvme, Some(InstanceMark::of(MARK)));
    assert_eq!(record.nvme, written.nvme);
    drop(rig.claim(record.marks.nvme).unwrap());
    stamp_mark(rig.setup.host(), bdf, MARK + 1);
    script_controller("vol0fedcba9876543210", 9);
    assert_eq!(
        rig.claim(record.marks.nvme).err(),
        Some(SpdkAttachError::Identity(IdentityPart::Instance))
    );
    assert!(calls().is_empty(), "{:?}", calls());
    assert!(!attached().contains(bdf));
}

/// A bound claim can carry a mark while the locked mappings file stores `None` in `marks.nvme`. `Pending::attach`
/// then returns `Identity(IdentityPart::Unmarked)` before any native call and releases the claim's lock.
#[test]
fn the_withheld_attach_refuses_a_locked_record_that_states_no_mark_under_a_claim_that_states_one() {
    use crate::storage::IdentityPart;
    let bdf = "0000:b9:0a.0";
    let rig = unmarked(bdf);
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let mut inventory = rig.setup.lock.mappings().unwrap();
    assert_eq!(inventory.marks.nvme, None, "premise: a record of format 4");
    inventory.marks.nvme = Some(InstanceMark::of(MARK));
    let claim = rig.claim(Some(InstanceMark::of(MARK))).unwrap();
    let (host, lock) = (rig.setup.host(), &rig.setup.lock);
    let claimed = (limits(), claim);
    let attach =
        Pending::<Scripted>::attach(host, lock, &mut registration, CONFIG, &inventory, claimed);
    assert_eq!(
        attach.err(),
        Some(SpdkAttachError::Identity(IdentityPart::Unmarked)),
        "{:?}",
        calls()
    );
    assert!(calls().is_empty(), "no native call: {:?}", calls());
    assert!(!attached().contains(bdf));
    let entry = inventory.nvme.as_ref().unwrap();
    assert!(
        super::disk::DeviceClaim::acquire(host, entry).is_ok(),
        "the refusal released the claim's lock"
    );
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

/// The one-controller reservation lasts from the withheld attach to the detach behind the driver's stop.
#[test]
fn a_device_request_ends_an_installed_driver_and_its_detach_ends_the_one_controller_reservation() {
    isolated(
        "storage::device::spdk::withheld_tests::a_device_request_ends_an_installed_driver_and_its_detach_ends_the_one_controller_reservation",
        requested_then_detached,
    );
}

fn requested_then_detached() {
    let picks = PICKS_PER_REMOVAL_READ as usize;
    let (bdf, second) = ("0000:bb:01.0", "0000:bb:01.1");
    let (other_env, other_arena) = (Environment::detached(), registration_tests::new_arena());
    let mut other_registration = registration_tests::ready(&other_env, &other_arena);
    let other = recorded_attach(0, Live::Recorded, second);

    let rig = rig(bdf);
    SCRIPT.with_borrow_mut(|script| script.one_controller = true);
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    let connected = SCRIPT
        .with_borrow(|script| script.connected_ctrlr)
        .expect("premise: the withheld attach connected a controller");
    let refused = |stage: &str, registration: &mut ArenaRegistration<'_>| {
        let logged = calls().len();
        let refused = attach_under_one_controller(&other, registration).err();
        assert_eq!(
            (refused, calls().len() - logged),
            (Some(SpdkAttachError::OtherController), 0),
            "{stage}"
        );
    };
    refused("the attachment is pending", &mut other_registration);
    let (mut disk, _) = pending
        .install_restart(&registration, rig.local())
        .unwrap_or_else(|error| panic!("the install: {error:?}"));

    SCRIPT.with_borrow_mut(|script| script.requested = true);
    let logged = calls().len();
    let mut out = Vec::with_capacity(1);
    let mut pick = |disk: &mut SpdkDisk<'_, Scripted>| {
        disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
    };
    for _ in 1..picks {
        pick(&mut disk);
    }
    assert_eq!(
        (calls().len() - logged, disk.lost()),
        (0, false),
        "the picks ahead of the read make no native call"
    );
    pick(&mut disk);
    let handles = SCRIPT.with_borrow(|script| script.handles[logged..].to_vec());
    assert_eq!(
        (calls()[logged..].to_vec(), handles),
        (vec![Call::Requested], vec![device_handle(connected)]),
        "pick {picks} reads the flag of the device the attach read"
    );
    assert_eq!(
        (disk.lost(), disk.medium_withheld(), disk.controller_event()),
        (true, true, Some(ControllerEvent::DeviceRequest)),
        "the read runs with the medium withheld"
    );
    refused("the driver is gone", &mut other_registration);

    let mut stopped = Handed::Driver(disk)
        .stop(PATIENCE)
        .unwrap_or_else(|unproven| panic!("the stop stayed unproven: {}", unproven.cause));
    refused(
        "the controller is stopped and attached",
        &mut other_registration,
    );
    let proof = stopped.proof().expect("a proven stop holds its proof once");
    registration.device_stopped(proof).unwrap();
    let undone = registration_tests::undone(registration);
    SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::EBUSY));
    let Err(stopped) = stopped.detach(&undone) else {
        panic!("premise: the scripted detach is refused");
    };
    refused("the detach was refused", &mut other_registration);
    assert!(stopped.detach(&undone).is_ok(), "the controller detaches");
    assert!(!attached().contains(bdf));
    let live = recorded_attach(0, Live::Recorded, second);
    let disk = attach_under_one_controller(&live, &mut other_registration)
        .expect("another address attaches behind the detach");
    stop(disk, other_registration);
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
    handed_back_behind_an_unwind("0000:b8:17.0", &Unwinding);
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
/// to the one the attach connected for; the row of another boot refuses inside the restart's admission, as the
/// stale record it is. The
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
            SpdkAttachError::Stale,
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
/// poll's lookup returned: the scripted layer answers each lookup with a handle of its own, so a driver that kept
/// the install's handle would submit through an older one. It runs on the same way behind a notice whose refresh
/// changed the namespace's count of used blocks alone, with no controller event: that count moves while a volume
/// is written and no command is sized from it, so a driver that held the whole Identify pages would end its
/// incarnation over a device that kept every fact the attach accepted. The notices of those two rows name another
/// namespace of the controller, behind which SPDK reads every namespace again, so the driver's read of the
/// Changed Namespace List behind the page spares its namespace and the driver still runs.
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
            assert_eq!(read(&mut disk, reading), Ok(()), "{what}");
            let last = polled.iter().filter(|looked| **looked == nsid).count() - 1;
            assert_eq!(
                SCRIPT.with_borrow(|script| script.submits.last().map(|submit| submit.ns)),
                Some(namespace_handle(nsid) + last),
                "{what}: the read goes through the handle the poll validated"
            );
            disk.service();
            assert!(
                !disk.lost() && SCRIPT.with_borrow(|script| script.changed.is_empty()),
                "{what}: the list the driver read names another namespace alone"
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

/// An installed driver with its medium open, a statistics request made and its command outstanding: the next
/// service call polls the admin queue, where a scripted notice is served.
fn polling<'a, 'l>(
    rig: &'l Rig,
    registration: &mut ArenaRegistration<'a>,
) -> SpdkDisk<'l, Scripted> {
    let pending = rig.checked(registration);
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
/// issued against the stale geometry.
#[test]
fn a_notice_the_driver_cleared_lets_a_later_change_of_its_namespace_end_the_incarnation() {
    use crate::storage::device::ControllerEvent;
    let rig = rig("0000:b8:18.0");
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let mut disk = polling(&rig, &mut registration);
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
    let lists = calls()
        .iter()
        .filter(|call| **call == Call::ChangedList)
        .count();
    assert_eq!(lists, 1, "one read of the list, behind the first page");
    released(Handed::Driver(disk), registration);
}

/// What the driver's read of the Changed Namespace List decides. A list that names the driver's namespace, behind
/// a notice whose refresh left the namespace as accepted, ends the use of the connection: SPDK refreshed its cache
/// ahead of the read and the driver cannot refresh behind it, so a change between the two would stay hidden. An empty list leaves the driver serving. Behind each end the next read and the next write are
/// refused ahead of the native layer, and a statistics request answers that the device is gone.
#[test]
fn the_driver_s_read_of_the_changed_namespace_list_ends_a_connection_whose_namespace_it_names() {
    use super::disk_tests::{notice_at_next_admin_poll, notice_of_at_next_admin_poll};
    use super::statistics::StatisticsFailure;
    use crate::storage::device::ControllerEvent;
    const INVALID_FIELD: u16 = 0x0002 << 1;
    const INVALID_LOG_PAGE: u16 = (1 << 9) | (0x09 << 1);
    const INTERNAL_ERROR: u16 = 0x0006 << 1;
    const ABORT_REQUESTED: u16 = 0x0007 << 1;
    fn fails(status: u16) {
        SCRIPT.with_borrow_mut(|script| script.list_status.push_back(status));
    }
    fn refuses(rc: i32) {
        SCRIPT.with_borrow_mut(|script| script.list_rc.push_back(rc));
    }
    enum End {
        Serves {
            asks_again: bool,
        },
        Gone {
            event: ControllerEvent,
            code: Option<i32>,
        },
    }
    let serves = |asks_again| End::Serves { asks_again };
    let gone = |event, code| End::Gone { event, code };
    let reset = ControllerEvent::Reset;
    type Row = (&'static str, &'static str, fn(), End);
    let rows: [Row; 12] = [
        ("0000:b8:19.0", "an empty list", || {}, serves(true)),
        (
            "0000:b8:1a.0",
            "a list that names the driver's namespace",
            || notice_at_next_admin_poll(|_| {}),
            gone(reset, None),
        ),
        (
            "0000:b8:1b.0",
            "a list that names every namespace",
            || notice_of_at_next_admin_poll(&[u32::MAX], |_| {}),
            gone(reset, None),
        ),
        (
            "0000:b8:1c.0",
            "Invalid Field in Command",
            || fails(INVALID_FIELD),
            serves(false),
        ),
        (
            "0000:b8:1d.0",
            "Invalid Log Page",
            || fails(INVALID_LOG_PAGE),
            serves(false),
        ),
        (
            "0000:b8:1e.0",
            "Internal Error",
            || fails(INTERNAL_ERROR),
            serves(true),
        ),
        (
            "0000:b8:1f.0",
            "Command Abort Requested",
            || fails(ABORT_REQUESTED),
            gone(ControllerEvent::Abort, None),
        ),
        (
            "0000:b8:1a.1",
            "a submit refused for a full request pool",
            || refuses(-libc::ENOMEM),
            serves(true),
        ),
        (
            "0000:b8:1b.1",
            "a submit refused for a gone device",
            || refuses(-libc::ENXIO),
            gone(reset, Some(libc::ENXIO)),
        ),
        (
            "0000:b8:1c.1",
            "a failed admin poll",
            || SCRIPT.with_borrow_mut(|script| script.admin_rc.extend([1, -libc::EIO])),
            gone(reset, Some(libc::EIO)),
        ),
        (
            "0000:b8:1d.1",
            "a failed controller",
            || SCRIPT.with_borrow_mut(|script| script.failed.extend([false, false, true])),
            gone(reset, None),
        ),
        (
            "0000:b8:1e.1",
            "a list that names the driver's namespace behind its growth",
            || notice_at_next_admin_poll(grows),
            serves(true),
        ),
    ];
    for (bdf, what, scripted, end) in rows {
        let rig = rig(bdf);
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let mut disk = polling(&rig, &mut registration);
        let first = rig.arena.acquire(PoolKind::ReadResponse).unwrap();
        let second = rig.arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let (reading, writing) = (first.range(4096).unwrap(), second.range(4096).unwrap());
        scripted();
        disk.service();
        let lists = || {
            let calls = calls();
            (calls.iter())
                .filter(|&&call| call == Call::ChangedList)
                .count()
        };
        assert_eq!(
            lists(),
            1,
            "{what}: premise: the driver read the list behind the page"
        );
        disk.service();
        let (event, code) = match end {
            End::Serves { asks_again } => {
                assert!(!disk.lost(), "{what}: the driver serves on");
                assert_eq!(disk.controller_event(), None, "{what}");
                assert_eq!(read(&mut disk, reading), Ok(()), "{what}");
                let handle = disk.statistics();
                handle.request();
                (0..3).for_each(|_| disk.service());
                assert_eq!(
                    handle.latest().map(|reading| reading.sequence),
                    Some(2),
                    "{what}: the statistics page is asked on"
                );
                assert_eq!(lists(), 1 + usize::from(asks_again), "{what}");
                assert_eq!(handle.notes().list_refused.is_some(), !asks_again, "{what}");
                released(Handed::Driver(disk), registration);
                continue;
            }
            End::Gone { event, code } => (event, code),
        };
        assert!(disk.lost(), "{what}: the use of the connection ends");
        assert_eq!(disk.controller_event(), Some(event), "{what}");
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

fn grows(script: &mut super::disk_tests::Script) {
    script.facts.as_mut().unwrap().sectors *= 2;
    script.namespace_data.as_mut().unwrap().nsze *= 2;
}

#[test]
fn a_grown_namespace_serves_on_inside_the_accepted_capacity_and_every_other_change_ends_the_use() {
    use super::disk_tests::{Script, notice_at_next_admin_poll};
    use crate::storage::device::spdk::Grown;
    type Change = fn(&mut Script);
    let rows: [(&str, &str, Change, bool); 6] = [
        ("0000:bb:01.0", "twice the capacity", grows, true),
        (
            "0000:bb:02.0",
            "a smaller capacity",
            |script| {
                script.facts.as_mut().unwrap().sectors -= 8;
                script.namespace_data.as_mut().unwrap().nsze -= 8;
            },
            false,
        ),
        (
            "0000:bb:03.0",
            "twice the capacity under another block size",
            |script| script.facts.as_mut().unwrap().sector_size *= 2,
            false,
        ),
        (
            "0000:bb:04.0",
            "twice the capacity under another NGUID",
            |script| {
                grows(script);
                script.namespace_data.as_mut().unwrap().nguid[0] ^= 1;
            },
            false,
        ),
        (
            "0000:bb:05.0",
            "twice the capacity under another EUI64",
            |script| {
                grows(script);
                script.namespace_data.as_mut().unwrap().eui64 ^= 1;
            },
            false,
        ),
        (
            "0000:bb:06.0",
            "a namespace gone from the active list",
            |script| script.active.clear(),
            false,
        ),
    ];
    for (bdf, what, change, serves_on) in rows {
        let rig = rig(bdf);
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let mut disk = polling(&rig, &mut registration);
        let bound = disk.geometry().capacity;
        let buffer = rig.arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let memory = buffer.range(4096).unwrap();
        notice_at_next_admin_poll(change);
        disk.service();
        disk.service();
        assert_eq!(disk.lost(), !serves_on, "{what}");
        let handle = disk.statistics();
        if !serves_on {
            assert_eq!(handle.notes().grown, None, "{what}");
            assert_eq!(
                write(&mut disk, memory),
                Err(RefusalReason::DeviceGone),
                "{what}"
            );
            released(Handed::Driver(disk), registration);
            continue;
        }
        let now = 2 * bound;
        assert_eq!(handle.notes().grown, Some(Grown { bound, now }), "{what}");
        assert_eq!(disk.geometry().capacity, bound, "{what}");
        let logged = calls().len();
        let behind = DeviceRange::new(bound, 4096).unwrap();
        // SAFETY: the driver refuses the command and the buffer stays with the caller.
        let refused = unsafe { disk.submit_write(CommandToken::from_raw(9), behind, memory) };
        assert_eq!(
            refused.map_err(|refusal| refusal.reason),
            Err(RefusalReason::InvalidRange),
            "{what}: a write behind the accepted end"
        );
        assert_eq!(calls().len(), logged, "{what}: no native call");
        assert_eq!(write(&mut disk, memory), Ok(()), "{what}");
        released(Handed::Driver(disk), registration);
    }
}

#[test]
fn a_drive_with_the_instance_store_s_mark_is_asked_for_its_changed_namespaces_alone() {
    use super::statistics::{StatisticsError, StatisticsFailure};
    let rig = rig("0000:bb:07.0");
    let mut page = super::statistics_tests::page(3, &[]);
    page[..4].copy_from_slice(&0xEC2C_0D7E_u32.to_le_bytes());
    SCRIPT.with_borrow_mut(|script| script.page = Some(Box::new(page)));
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let mut disk = polling(&rig, &mut registration);
    let handle = disk.statistics();
    let asked = || {
        let calls = calls();
        [Call::LogPage, Call::ChangedList]
            .map(|wanted| calls.iter().filter(|&&call| call == wanted).count())
    };
    let foreign = Err(StatisticsFailure::Parse(StatisticsError::Magic(
        0xEC2C_0D7E,
    )));
    (0..2).for_each(|_| disk.service());
    assert_eq!(asked(), [1, 1]);
    assert!(handle.notes().instance_store);
    for sequence in 2..=3 {
        handle.request();
        disk.service();
        assert!(disk.service_waits(), "the list is outstanding");
        disk.service();
        let latest = handle.latest().expect("a published outcome");
        assert_eq!((latest.sequence, latest.outcome), (sequence, foreign));
        assert!(!disk.lost());
    }
    assert_eq!(asked(), [1, 3]);
    handle.request();
    disk.service();
    super::disk_tests::notice_at_next_admin_poll(|script| {
        script.facts.as_mut().unwrap().sectors -= 8;
    });
    disk.service();
    assert!(disk.lost(), "the list's poll meets the changed namespace");
    released(Handed::Driver(disk), registration);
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
    let bounded: Change = |script| script.facts.as_mut().unwrap().boundary = 256;
    let boundary = SpdkAttachError::Limits(super::limits::LimitsError::Boundary(256));
    let rows: [(&str, Change, bool, SpdkAttachError); 10] = [
        ("0000:b7:13.0", shrink, false, SpdkAttachError::Geometry),
        ("0000:b7:14.0", shrink, true, SpdkAttachError::Geometry),
        ("0000:b8:11.0", bounded, false, boundary.clone()),
        ("0000:b8:13.0", bounded, true, boundary),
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
        (
            "0000:b8:0b.0",
            |script| script.pci = None,
            false,
            SpdkAttachError::Identity(IdentityPart::Pci { read: None }),
        ),
        (
            "0000:b8:1e.0",
            |script| script.pci = Some((0x1d0f, 0x0065)),
            false,
            SpdkAttachError::Identity(IdentityPart::Pci {
                read: Some((0x1d0f, 0x0065)),
            }),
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

#[test]
fn an_install_refuses_a_transfer_fact_that_changed_under_equal_derived_limits() {
    use crate::storage::IdentityPart;
    type Change = fn(&mut super::disk_tests::Script);
    let larger: Change = |script| script.facts.as_mut().unwrap().max_transfer = 1024 << 10;
    let rows: [(&str, Change, bool); 2] = [
        ("0000:b8:0c.0", larger, false),
        ("0000:b8:12.0", larger, true),
    ];
    for (bdf, change, noticed) in rows {
        let rig = rig(bdf);
        let record = rig.local();
        let own = record.pair();
        SCRIPT.with_borrow_mut(|script| {
            script.facts.as_mut().unwrap().max_transfer = 512 << 10;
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
        let error = match disk.install(
            host,
            lock,
            &registration,
            (&entry, CONFIG),
            (authority, RESERVES),
        ) {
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

#[test]
fn an_install_under_another_slice_than_the_attach_s_refuses_as_under_another_queue_depth() {
    use super::disk::{InstallRefusal, SpdkConfig};
    use super::limits::Slice;
    use crate::storage::IdentityPart;
    let half = Some(Slice {
        base: 0,
        length: 1 << 29,
    });
    let shallow = SpdkConfig {
        queue_depth: CONFIG.queue_depth / 2,
        ..CONFIG
    };
    let sliced = SpdkConfig {
        slice: half,
        ..CONFIG
    };
    let rows: [(&str, SpdkConfig, SpdkConfig, bool); 4] = [
        ("0000:bd:01.0", CONFIG, shallow, false),
        ("0000:bd:02.0", CONFIG, sliced, false),
        ("0000:bd:03.0", sliced, CONFIG, false),
        ("0000:bd:04.0", sliced, sliced, true),
    ];
    for (bdf, attach, install, installs) in rows {
        let rig = rig(bdf);
        let record = rig.local();
        let own = record.pair();
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked_under(&mut registration, attach);
        let (host, lock) = (rig.setup.host(), &rig.setup.lock);
        let entry = lock.mappings().unwrap().nvme.unwrap();
        assert_eq!(entry.capacity, 1 << 30, "{bdf}: premise");
        let authority = super::disk::restart_authority(host, lock, record, None)
            .expect("the admission passes over the file as attached");
        let mut disk = pending.into_disk();
        let served = disk.geometry().capacity;
        assert_eq!(
            served,
            attach.slice.map_or(1 << 30, |slice| slice.length),
            "{bdf}: premise: the driver serves the attach's slice"
        );
        let logged = calls().len();
        let ended = disk.install(
            host,
            lock,
            &registration,
            (&entry, install),
            (authority, RESERVES),
        );
        let set = calls()[logged..].contains(&Call::SetFeature);
        if installs {
            assert_eq!(ended.ok(), Some(own), "{bdf}: the attach's slice installs");
            assert!(set, "{bdf}");
            assert_eq!(disk.authority_pair(), Some(own), "{bdf}");
        } else {
            let error = match ended {
                Err(InstallRefusal::Unready(Unready::Install(error))) => error,
                Err(InstallRefusal::Unready(other)) => panic!("{bdf}: refused {other:?}"),
                Err(InstallRefusal::Controller) => panic!("{bdf}: refused the controller"),
                Ok(pair) => panic!(
                    "{bdf}: the install gave the authority of {pair:?} over a slice of {served} bytes"
                ),
            };
            assert_eq!(
                error,
                SpdkAttachError::Identity(IdentityPart::Namespace),
                "{bdf}"
            );
            assert!(!set, "{bdf}: the refusal precedes the identifier's set");
            assert!(disk.medium_withheld(), "{bdf}");
            assert_eq!(disk.authority_pair(), None, "{bdf}");
        }
        assert_eq!(disk.geometry().capacity, served, "{bdf}");
        released(Handed::Driver(disk), registration);
        assert!(!attached().contains(bdf));
    }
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

/// A [`Ticking`] clock that, at its first reading behind a restart's first Report, leaves the controller's
/// next completions unanswered, so the command the restart sends next never completes.
struct StallsBehindTheReport(Ticking, std::cell::Cell<bool>);

impl crate::storage::ServingClock for StallsBehindTheReport {
    fn now_us(&self) -> Option<u64> {
        if !self.1.get() && reservation_calls().len() == 1 {
            self.1.set(true);
            SCRIPT.with_borrow_mut(|script| script.finished.extend([0; 1 << 12]));
        }
        self.0.now_us()
    }
}

/// The stop behind each of two refused restarts is proven, and the controller detaches, which gives the device
/// lock back. The first restart's install sends a Host Identifier command that outlasts the admin timeout:
/// the sequence refuses at its host ID step with no flip, and the fencer hands the driver back with the
/// request still allocated. The second restart's self Preempt-and-Abort never completes: the sequence refuses
/// `Preempt(Failed(None))` at the preempt's deadline, and the fencer hands back the table that owns the
/// command. A stop that stayed unproven behind either would keep the owner's process, and no next start
/// would follow.
#[test]
fn the_stop_behind_a_restart_refused_at_its_host_id_step_or_at_its_preempt_is_proven() {
    use crate::failover::restart::{Check, Failed};
    use crate::host::HostGate;
    use crate::host::fencer::{Fencer, Release};
    use crate::host::inputs::restart;
    use crate::storage::store_tests::client;
    for (bdf, stalled_preempt) in [("0000:b9:06.0", false), ("0000:b9:07.0", true)] {
        let rig = rig(bdf);
        let local = rig.local();
        let (records, inputs) = restart_records(&local);
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let slot = std::cell::RefCell::new(Some(rig.checked(&mut registration)));
        let clock =
            StallsBehindTheReport(Ticking::default(), std::cell::Cell::new(!stalled_preempt));
        let (held, leased) = (&slot, &registration);
        let connect = move || {
            SCRIPT.with_borrow_mut(|script| script.set_feature_held = !stalled_preempt);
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
        let refused = restart(&inputs, &[])
            .run(&mut client(&records), &rig.setup.lock, &mut fencer)
            .unwrap_err();
        assert_eq!(refused.flip, None, "{bdf}");
        let handed = match (stalled_preempt, fencer.release()) {
            (false, Release::Driver(disk)) => {
                assert!(matches!(refused.check, Check::HostId(_)), "{refused:?}");
                assert_eq!(reservation_calls(), [], "{bdf}");
                Handed::Driver(disk)
            }
            (true, Release::Outstanding(table)) => {
                assert_eq!(refused.check, Check::Preempt(Failed(None)), "{bdf}");
                assert_eq!(
                    reservation_calls(),
                    [(Call::Report, 0), (Call::Acquire, 2)],
                    "{bdf}"
                );
                Handed::Table(table)
            }
            (_, released) => panic!("{bdf}: the fencer released {released:?}"),
        };
        released(handed, registration);
        assert!(!attached().contains(bdf), "{bdf}");
    }
}

/// The calls of the made driver that send the device a command: a feature's get or set, a log page, a
/// reservation command or a submit on the I/O queue.
const COMMANDS: [Call; 8] = [
    Call::GetFeature,
    Call::SetFeature,
    Call::LogPage,
    Call::ChangedList,
    Call::Register,
    Call::Report,
    Call::Acquire,
    Call::Submit,
];

/// CONNECT-FIRST over a record of the made driver's calls: the record holds one connect, and each command it
/// holds stands behind that connect.
///
/// # Errors
///
/// The words of the first breach: a record with no connect or with more than one, and the first command that
/// stands ahead of the connect, by its name.
fn connect_first(record: &[Call]) -> Result<(), String> {
    let connects = record.iter().filter(|call| **call == Call::Connect);
    let connect = match (
        connects.count(),
        record.iter().position(|call| *call == Call::Connect),
    ) {
        (1, Some(connect)) => connect,
        (count, _) => return Err(format!("the record holds {count} connects")),
    };
    match record[..connect]
        .iter()
        .find(|call| COMMANDS.contains(call))
    {
        Some(command) => Err(format!("{command:?} stands ahead of the connect")),
        None => Ok(()),
    }
}

/// CONNECT-FIRST: a start sends the device no command ahead of its connect's return, which is where the
/// library disables a controller that it finds enabled. The first start, the restart and the start that
/// follows a refused one each run over the made driver, and in each record of calls the one connect stands
/// ahead of the first admin command, the first reservation command and the first submit on the I/O queue. The
/// first start runs the fresh sequence through its install, a Register and an Acquire. The restart runs
/// through its install, a Report and its self Preempt-and-Abort. The third start follows a restart whose
/// Host Identifier command outlasted the admin timeout: the refused start's controller is stopped and
/// detached, and the next start attaches and connects anew ahead of its first command.
///
/// Control: the rule refuses a record whose first Report, or whose first submit, a read of the first page,
/// stands ahead of the connect, and names the call.
#[test]
fn each_start_s_connect_stands_ahead_of_its_first_command_of_any_kind() {
    use crate::host::HostGate;
    use crate::host::fencer::{Fencer, Release};
    use crate::host::inputs::restart;
    use crate::storage::store_tests::client;
    let behind = |from: usize| calls()[from..].to_vec();
    let commands = |record: &[Call]| record.iter().filter(|call| COMMANDS.contains(call)).count();

    // The first start: the fresh sequence over a volume with no local record.
    {
        use crate::failover::fresh::tests::{shard_record, store, volume_record};
        let rig = rig("0000:b9:08.0");
        SCRIPT.with_borrow_mut(|script| script.namespace_data.as_mut().unwrap().nawupf = 7);
        std::fs::remove_file(rig.setup.state.join("authority")).unwrap();
        let store = store(shard_record(0), volume_record());
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let slot = std::cell::RefCell::new(Some(rig.checked(&mut registration)));
        let clock = Ticking::default();
        let (activated, released_by) =
            fresh_through(&rig, &clock, &store, &slot, &registration, false);
        assert!(activated.is_ok(), "the first start reaches its boundary");
        let record = behind(0);
        assert_eq!(
            connect_first(&record),
            Ok(()),
            "the first start: {record:?}"
        );
        assert!(
            commands(&record) >= 3,
            "an identifier and two reservation commands: {record:?}"
        );
        let Release::Driver(disk) = released_by else {
            panic!("the activated sequence left nothing outstanding");
        };
        released(Handed::Driver(disk), registration);
    }

    // The restart, refused at its host ID step, and the start that follows it on the same device.
    let rig = rig("0000:b9:09.0");
    let local = rig.local();
    let (records, inputs) = restart_records(&local);
    let mut from = 0;
    for refused in [true, false] {
        SCRIPT.with_borrow_mut(|script| {
            script.set_feature_held = refused;
            if from > 0 {
                script.feature_host_id = [0; 16];
                script.registers.clear();
                script.registers.extend([ready_masks(); 2]);
            }
        });
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let slot = std::cell::RefCell::new(Some(rig.checked(&mut registration)));
        let clock = Ticking::default();
        let (held, leased, record_of) = (&slot, &registration, rig.local());
        let connect = move || {
            let pending = held.borrow_mut().take().expect("the connect runs once");
            pending.install_restart(leased, record_of)
        };
        let mut fencer = Fencer::new(
            &HostGate::qualified(),
            connect,
            limits(),
            &rig.arena,
            &clock,
        );
        let restarted =
            restart(&inputs, &[]).run(&mut client(&records), &rig.setup.lock, &mut fencer);
        let check = restarted
            .as_ref()
            .err()
            .map(|refusal| refusal.check.clone());
        assert_eq!(check.is_some(), refused, "refused {refused}: {check:?}");
        let record = behind(from);
        assert_eq!(
            connect_first(&record),
            Ok(()),
            "refused {refused}: {record:?}"
        );
        let sent = commands(&record);
        match refused {
            true => assert_eq!(sent, 1, "the identifier's command alone: {record:?}"),
            false => assert!(
                sent >= 4,
                "an identifier, two Reports and a preempt: {record:?}"
            ),
        }
        let Release::Driver(disk) = fencer.release() else {
            panic!("refused {refused}: the fencer hands its driver back");
        };
        released(Handed::Driver(disk), registration);
        from = calls().len();
    }

    for ahead in [Call::Report, Call::Submit] {
        let planted = [Call::ConnectOptions, ahead, Call::Connect, Call::SetFeature];
        assert_eq!(
            connect_first(&planted),
            Err(format!("{ahead:?} stands ahead of the connect"))
        );
    }
    assert_eq!(
        connect_first(&[Call::SetFeature]),
        Err("the record holds 0 connects".to_owned())
    );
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
    SCRIPT.with_borrow_mut(|script| script.namespace_data.as_mut().unwrap().nawupf = 7);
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
    use crate::failover::fresh::tests::{shard_now, shard_record, store, volume_record};
    use crate::failover::fresh::{Check, SETTLE_ROUNDS};
    use crate::host::fencer::Release;
    use crate::storage::store::sim::Arm;
    use crate::storage::store::{Refusal, StoreError};
    let landed = Arm::Timeout { commit: true };
    let unsent = StoreError::Refused(Refusal::Unsent);
    let bumps = [
        ("0000:b7:18.0", Arm::Unsent, 0, Check::Bump(unsent), 0),
        ("0000:b8:01.0", landed, 0, Check::Restart, 1),
        (
            "0000:b9:0b.0",
            landed,
            SETTLE_ROUNDS,
            Check::Bump(StoreError::Unknown),
            1,
        ),
    ];
    for (bdf, bump, unread, check, attempts) in bumps {
        let rig = rig(bdf);
        std::fs::remove_file(rig.setup.state.join("authority")).unwrap();
        let store = store(shard_record(0), volume_record());
        for arm in [Arm::Pass, Arm::Pass, Arm::Pass, bump] {
            store.schedule(arm);
        }
        (0..unread).for_each(|_| store.schedule(Arm::Unavailable));
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let slot = std::cell::RefCell::new(Some(rig.checked(&mut registration)));
        let clock = Ticking::default();
        let (refused, released_by) =
            fresh_through(&rig, &clock, &store, &slot, &registration, false);
        let refused = refused.expect_err("the bump was refused or its reply was lost");
        assert_eq!(refused.check, check, "{bdf}");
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

const SINGLE: [(DeviceKind, (u16, u16), Reach); 2] = [
    (DeviceKind::Nvme, (0x1d0f, 0xcd01), Reach::Instance),
    (DeviceKind::Hdd, (0x1d0f, 0x8061), Reach::Attached),
];

fn single_rig(bdf: &str, row: usize) -> Rig {
    let setup = super::attach_tests::recorded_owner_attach(row, bdf);
    stamp_mark(setup.host(), bdf, MARK);
    record_mark(&setup.state, MARK);
    SCRIPT.with_borrow_mut(|script| script.registers.extend([ready_masks(); 8]));
    Rig {
        setup,
        env: Environment::detached(),
        arena: crate::storage::gate_fixture::arena(),
    }
}

#[test]
fn the_withheld_attach_refuses_a_kind_that_does_not_reserve_ahead_of_every_lock_and_native_call() {
    let rows = [(1, SINGLE[0]), (3, SINGLE[1])];
    for (row, (kind, pci, _)) in rows {
        let bdf = format!("0000:b7:1a.{row}");
        let rig = single_rig(&bdf, row);
        let entry = rig.setup.lock.mappings().unwrap().nvme.unwrap();
        assert_eq!((entry.kind, entry.pci), (kind, pci), "premise: row {row}");
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let refused = rig.attach(&mut registration).map(|_| ());
        assert_eq!(
            refused,
            Err(SpdkAttachError::Authority(AdmissionError::Binding)),
            "{kind}"
        );
        assert!(calls().is_empty(), "{kind}: {:?}", calls());
        assert_eq!(registration.devices(), 0, "{kind}: no lease");
        assert!(!attached().contains(&bdf), "{kind}");
        assert!(
            super::disk::DeviceClaim::acquire(rig.setup.host(), &entry).is_ok(),
            "{kind}: the refusal dropped the claim, and the device lock is free"
        );
    }
}

#[test]
fn a_single_reach_restart_s_install_sends_no_identifier_and_states_the_driver_s_reach() {
    for (row, (kind, _, reach)) in [(1, SINGLE[0]), (3, SINGLE[1])] {
        let _assumed = assume_supplies(kind);
        let rig = single_rig(&format!("0000:b7:1b.{row}"), row);
        let (record, entry) = (
            rig.local(),
            rig.setup.lock.mappings().unwrap().nvme.unwrap(),
        );
        let own = record.pair();
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let pending = rig.checked(&mut registration);
        let held = (record, reach, &entry);
        let (disk, pair, _) = pending
            .install_single_restart(&registration, held)
            .unwrap_or_else(|error| panic!("{kind}: {error:?}"));
        assert_eq!((pair, disk.authority_pair()), (own, Some(own)), "{kind}");
        let connects = calls()
            .iter()
            .filter(|call| **call == Call::Connect)
            .count();
        assert_eq!((connects, commanded()), (1, false), "{kind}: {:?}", calls());
        assert!(disk.medium_withheld(), "{kind}");
        assert_eq!(disk.reservation_limits(), None, "{kind}");
        let stated = disk
            .single_reach()
            .map(|single| (single.own(), single.reach()));
        assert_eq!(stated, Some((own, reach)), "{kind}");
        released(Handed::Driver(disk), registration);
    }
}

#[test]
fn an_install_of_one_ownership_mechanism_refuses_an_attachment_of_the_other() {
    let binding = SpdkAttachError::Authority(AdmissionError::Binding);
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let single = single_rig("0000:b7:1c.1", 1);
    let own = single.local().pair();
    let mut registration = registration_tests::registered(&single.env, &single.arena);
    let refused = single
        .checked(&mut registration)
        .install_restart(&registration, single.local())
        .expect_err("a reserving install on a local disk");
    assert!(!commanded(), "{:?}", calls());
    let error = install_refusal(handed_back(refused, registration, own, &single.arena));
    assert_eq!(error, binding, "a reserving install on a local disk");

    let shared = rig("0000:b7:1c.2");
    let own = shared.local().pair();
    let entry = shared.setup.lock.mappings().unwrap().nvme.unwrap();
    let mut registration = registration_tests::registered(&shared.env, &shared.arena);
    let held = (shared.local(), Reach::Instance, &entry);
    let refused = shared
        .checked(&mut registration)
        .install_single_restart(&registration, held)
        .map(|_| ())
        .expect_err("a single-reach install on a shared volume");
    assert!(!commanded(), "{:?}", calls());
    let error = install_refusal(handed_back(refused, registration, own, &shared.arena));
    assert_eq!(error, binding, "a single-reach install on a shared volume");
}

#[test]
fn a_withheld_attachment_s_admission_refuses_a_changed_entry_and_an_unwinding_provider_and_keeps_the_handle()
 {
    struct Unwinding;
    impl crate::bind::Metadata for Unwinding {
        fn get(&self, path: &str) -> std::io::Result<String> {
            panic!("the metadata provider unwinds at {path}")
        }
    }
    let _assumed = assume_supplies(DeviceKind::Nvme);
    let rig = single_rig("0000:b7:1d.1", 1);
    let (host, lock) = (rig.setup.host(), &rig.setup.lock);
    let reach = Reach::Instance;
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let pending = rig.checked(&mut registration);
    let entry = lock.mappings().unwrap().nvme.unwrap();
    let admitted = pending.admit(&Placement, reach).expect("the bound entry");
    assert_eq!(admitted.entry(), &entry);
    let standing = super::connect::admit_fresh(host, lock, &Placement, CONFIG, reach);
    assert_eq!(standing.map(|_| ()), Err(SpdkAttachError::AlreadyAttached));
    let unanswered = pending.admit(&Unwinding, reach).map(|_| ());
    let instance = SpdkAttachError::Authority(AdmissionError::Instance);
    assert_eq!(unanswered, Err(instance));
    let binding = SpdkAttachError::Authority(AdmissionError::Binding);
    let other = pending.admit(&Placement, Reach::Attached).map(|_| ());
    assert_eq!(
        other,
        Err(binding.clone()),
        "another reach than the entry's"
    );

    let mut mappings = lock.mappings().unwrap();
    mappings.nvme.as_mut().unwrap().original_driver = "other".into();
    mappings.write(&rig.setup.state.join("mappings")).unwrap();
    let changed = pending.admit(&Placement, reach).map(|_| ());
    assert_eq!(
        changed,
        Err(binding.clone()),
        "another entry than the attach's"
    );
    let own = rig.local().pair();
    let refused = pending
        .install_single_fresh(&Placement, &registration, (admitted, reach))
        .map(|_| ())
        .expect_err("the admission's entry is no longer the locked file's");
    assert!(!commanded(), "{:?}", calls());
    let error = install_refusal(handed_back(refused, registration, own, &rig.arena));
    assert_eq!(error, binding);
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

/// The withheld attach returns the configuration error when the rollback's register reads show that the
/// controller remains enabled through the admin timeout. The rollback disconnects once and leaves the
/// controller attached, and the lease, the address and the device lock stay with the process.
#[test]
fn a_withheld_attach_whose_rollback_proves_no_disable_returns_with_its_lease_address_and_lock_kept()
{
    let bdf = "0000:b7:1a.1";
    let rig = rig(bdf);
    SCRIPT.with_borrow_mut(|script| {
        script.namespace_data = None;
        script
            .registers
            .extend(std::iter::repeat_n(ready_masks(), 4096));
    });
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let claim = rig.claim(Some(InstanceMark::of(MARK))).unwrap();
    let inventory = rig.setup.lock.mappings().unwrap();
    let brief = super::disk::SpdkConfig {
        timeout_admin_us: 1,
        slice: None,
        ..CONFIG
    };
    let refused = Pending::<Scripted>::attach(
        rig.setup.host(),
        &rig.setup.lock,
        &mut registration,
        brief,
        &inventory,
        (limits(), claim),
    )
    .err();
    assert_eq!(refused, Some(SpdkAttachError::Capture));
    let count = |call| calls().iter().filter(|&&made| made == call).count();
    assert_eq!(
        (count(Call::Disconnect), count(Call::Detach)),
        (1, 0),
        "the rollback starts one disable and detaches nothing: {:?}",
        calls()
    );
    assert!(
        SCRIPT.with_borrow(|script| !script.registers.is_empty()),
        "premise: every register read of the rollback read the controller enabled"
    );
    assert_eq!(registration.devices(), 1, "the lease stays counted");
    assert!(attached().contains(bdf), "the address stays attached");
    let entry = inventory.nvme.unwrap();
    assert!(
        matches!(
            super::disk::DeviceClaim::acquire(rig.setup.host(), &entry),
            Err(SpdkAttachError::DeviceLock(_))
        ),
        "the device lock stays held"
    );
    assert!(attached().remove(bdf));
}

/// The text of one source of the driver's directory.
fn source(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The fact the module comment of `mod.rs` states: the controller keeps the identifier an install confirmed until its
/// reset.
#[test]
fn the_driver_binds_one_disconnect_as_its_only_reset() {
    let disk = source("disk.rs");
    let within = |opening: &str| {
        let body = disk.split_once(opening).map(|(_, body)| body);
        let body = body.unwrap_or_else(|| panic!("{opening}"));
        body.split_once("\n    }\n").map_or(body, |(body, _)| body)
    };
    assert_eq!(disk.matches("N::disconnect(").count(), 1);
    assert!(
        within(
            "    unsafe fn start_disable(ctrlr: NonNull<sys::spdk_nvme_ctrlr>) -> QuiesceStatus {\n"
        )
        .contains("N::disconnect(ctrlr.as_ptr())"),
        "the one disconnect is the shared start of a disable"
    );
    assert_eq!(disk.matches("Self::start_disable(").count(), 2);
    assert!(
        within("    pub(super) fn quiesced(&mut self, frees: bool) -> QuiesceStatus {\n")
            .contains("Self::start_disable(self.ctrlr)"),
        "the quiesce starts its disable"
    );
    assert!(
        within("    unsafe fn disabled_within(\n").contains("Self::start_disable(ctrlr)"),
        "the rollback's stop starts its disable"
    );
    assert_eq!(disk.matches("Self::disabled_within(").count(), 1);
    assert!(
        within("    pub(super) unsafe fn configured(\n")
            .contains("Self::disabled_within(ctrlr, patience, deadline)"),
        "the rollback's stop runs in a refused configuration alone"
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
        "        let authority = fresh_authority(host, lock, metadata, expected, limited, rule)?;\n        Self::connect_admitted("
    ));
    assert!(
        disk.contains("        let authority = restart_authority(host, lock, record, single)?;\n")
    );
    assert!(withheld.contains("super::disk::restart_authority(&host, lock, record, single)"));
    assert!(
        withheld.contains(
            "super::disk::single_authority(&host, lock, metadata, admitted, Some(&entry))"
        )
    );
    assert!(disk.contains(
        "let authority = single_authority(host, lock, metadata, (admitted, reach), None)?;"
    ));
    assert!(withheld.contains(
        "            let rule = super::disk::Rule::Serving;\n            super::disk::fresh_authority(&host, lock, metadata, Some(&entry), true, rule)"
    ));
    assert!(!withheld.contains("prepare_authority(") && !withheld.contains(".restart_authority("));
    assert_eq!(disk.matches("Self::current_entry(host, lock, ").count(), 3);
    assert!(disk.contains(
        "        let (binding, recorded) = &Self::current_entry(host, lock, checked)?;\n"
    ));
    assert!(disk.contains(
        "        let (binding, recorded) = &Self::current_entry(host, lock, read)?;\n        if recorded.is_none() {\n"
    ));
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

#[test]
fn a_pending_controller_states_the_pairs_and_the_commands_it_requested_beside_the_ones_it_holds() {
    let rows = [
        (2, Some(1), (2, 1), "0000:bc:11.0"),
        (2, None, (2, 2), "0000:bc:12.0"),
        (1, None, (1, 1), "0000:bc:13.0"),
    ];
    for (requested, granted, pairs, bdf) in rows {
        let rig = rig(bdf);
        SCRIPT.with_borrow_mut(|script| script.granted_pairs = granted);
        let mut registration = registration_tests::registered(&rig.env, &rig.arena);
        let claim = rig.claim(Some(InstanceMark::of(MARK))).unwrap();
        let inventory = rig.setup.lock.mappings().unwrap();
        let config = super::disk::SpdkConfig {
            queue_pairs: requested,
            ..CONFIG
        };
        let (host, lock) = (rig.setup.host(), &rig.setup.lock);
        let claimed = (limits(), claim);
        let pending =
            Pending::<Scripted>::attach(host, lock, &mut registration, config, &inventory, claimed);
        let mut pending = pending.unwrap();
        registration.map().unwrap();
        registration.verify().unwrap();
        pending.check(&registration).unwrap();
        assert_eq!(
            pending.queues(),
            (pairs, (CONFIG.queue_depth, CONFIG.queue_depth)),
            "{requested} pairs requested, the controller grants {granted:?}"
        );
        released(Handed::Pending(pending), registration);
    }
}

#[test]
fn a_controller_that_grants_one_queue_pair_of_two_is_installed_and_takes_a_read_and_a_write() {
    let rig = rig("0000:bc:14.0");
    SCRIPT.with_borrow_mut(|script| script.granted_pairs = Some(1));
    let record = rig.local();
    let mut registration = registration_tests::registered(&rig.env, &rig.arena);
    let claim = rig.claim(Some(InstanceMark::of(MARK))).unwrap();
    let inventory = rig.setup.lock.mappings().unwrap();
    let config = super::disk::SpdkConfig {
        queue_pairs: 2,
        ..CONFIG
    };
    let (host, lock) = (rig.setup.host(), &rig.setup.lock);
    let claimed = (limits(), claim);
    let pending =
        Pending::<Scripted>::attach(host, lock, &mut registration, config, &inventory, claimed);
    let mut pending = pending.unwrap();
    registration.map().unwrap();
    registration.verify().unwrap();
    pending.check(&registration).unwrap();
    let stated = pending.queues();
    assert_eq!(stated, ((2, 1), (CONFIG.queue_depth, CONFIG.queue_depth)));
    let (mut disk, own) = pending.install_restart(&registration, record).unwrap();
    let pairs = disk.attach_facts().and_then(|facts| facts.identify.queue());
    assert_eq!(
        (pairs.map(|queue| queue.pairs), disk.geometry().queue_depth),
        (Some(stated.0.1), stated.1.1),
        "one pair of 256 entries holds the 8 commands the attach asked, and the installed driver holds \
         what the handle stated"
    );
    let first = rig.arena.acquire(PoolKind::ReadResponse).unwrap();
    let second = rig.arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let (reading, writing) = (first.range(4096).unwrap(), second.range(4096).unwrap());
    disk.mark_verified(reading);
    disk.admit_medium(&Fenced::assumed_for(own));
    assert_eq!(
        (read(&mut disk, reading), write(&mut disk, writing)),
        (Ok(()), Ok(()))
    );
    let queues = SCRIPT.with_borrow(|script| {
        let submits = script.submits.iter().map(|submitted| submitted.qpair);
        (submits.collect::<Vec<_>>(), script.live_pairs.clone())
    });
    let only = std::ptr::NonNull::<spdk_sys::spdk_nvme_qpair>::dangling()
        .as_ptr()
        .addr();
    assert_eq!(
        queues,
        (vec![only, only], vec![only]),
        "the read and the write stand on the controller's one queue"
    );
    released(Handed::Driver(disk), registration);
}

fn owner_run(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kestrike-aws/src/bin/kestrike-owner/run")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn the_owner_s_stage_refuses_no_short_grant_of_queue_pairs_and_its_connect_says_the_grant_once() {
    let (stage, tenure) = (owner_run("stage.rs"), owner_run("tenure.rs"));
    assert!(
        !stage.contains("short_pairs") && !stage.contains(".queues()"),
        "the stage's check reads no grant of queue pairs, so it refuses none"
    );
    let taken = "    let Some(pending) = stage.take() else {\n";
    let said =
        "    let ((pairs, granted), (depth, kept)) = pending.queues();\n    said(\n        err,\n";
    let installed = "    let connected = installed(pending);\n";
    let at = |text: &str| {
        assert_eq!(tenure.matches(text).count(), 1, "{text}");
        tenure.find(text).unwrap()
    };
    assert!(
        at(taken) < at(said) && at(said) < at(installed),
        "the connect takes the stage's handle once, and says the grant of pairs and of commands behind the \
         take and ahead of the install"
    );
    assert_eq!(tenure.matches(".queues()").count(), 1);
    let line = "the controller granted {granted} of the {pairs} queue pairs the plan asked, and its driver \\\n             keeps {kept} of the {depth} commands: this owner serves over {granted} and {kept}";
    assert_eq!(tenure.matches(line).count(), 1, "the one line of the grant");
    let part = "    match pending.part_grant() {\n        Some(((read, write), commands)) if read < write => said(\n            err,\n";
    assert!(
        at(said) < at(part) && at(part) < at(installed),
        "the connect says the part length of a kind that sends parts once, ahead of the install"
    );
}

#[test]
fn the_owner_opens_its_client_ahead_of_its_bring_up_and_composes_a_single_reach_device_by_the_mechanism()
 {
    let (start, tenure) = (owner_run("start.rs"), owner_run("tenure.rs"));
    let once = |text: &str, part: &str| {
        assert_eq!(text.matches(part).count(), 1, "{part}");
        text.find(part).unwrap()
    };
    let client = once(
        &start,
        "match lab_store(lock, &nvme, store, config.store_call_us) {",
    );
    let refused = once(
        &start,
        "Err(refused) => return short(refused),\n                };\n            for removed in &swept {",
    );
    let brought = once(&start, "let ended = bring_up(");
    assert!(client < refused && refused < brought);
    let single = once(&tenure, "Some(Exclusion::SingleReach(reach)) => {");
    let shared = once(&tenure, "Some(Exclusion::Reservations) | None => {");
    for part in [
        "pending.install_single_fresh(metadata, registration, (admission, reach))",
        "pending.install_single_restart(registration, (record, reach, &built))",
        "Some(Single { mapped, admit })",
    ] {
        let at = once(&tenure, part);
        assert!(single < at && at < shared, "{part}");
    }
    assert!(shared < once(&tenure, "(connect, None))"));
    once(
        &tenure,
        "            clock: fencing,\n            single,\n",
    );
    once(&tenure, "execution: run.1.execution(),");
}
