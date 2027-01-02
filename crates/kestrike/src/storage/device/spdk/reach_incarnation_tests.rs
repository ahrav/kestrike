//! These tests exercise [`incarnate`](crate::host::incarnate) with the scripted native driver's `nvme` and `hdd` devices.

use std::cell::{Cell, RefCell};

use super::super::attach_tests::{recorded_owner_attach, stamp_pci};
use super::super::connect::{admit_fresh, connect_single_fresh, connect_single_restart};
use super::super::disk::BoundClaim;
use super::super::disk_tests::cut_power;
use super::super::withheld::Pending;
use super::super::withheld_tests::{MARK, record_mark, stamp_mark};
use super::*;
use crate::bind::authority_tests::{Placement, hold_files, owner_records};
use crate::bind::identity_reach;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::records::{LabelState, Reach, ShardRecord, VolumeRecord};
use crate::failover::report::{Phase, RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryOutcome};
use crate::failover::restart::LocalSource;
use crate::failover::restart::tests::shard_now;
use crate::failover::single_reach::tests::{created, first_generation, single};
use crate::host::fencer::{Admitted, Kept};
use crate::host::incarnation::tests::single_reach::{Drive, Ran, Rig, Step, started_as};
use crate::host::incarnation::{Opening, Single};
use crate::host::serve::tests::content;
use crate::host::{Exit, Rerun};
use crate::net::Outcome;
use crate::storage::record::Crc32c;
use crate::storage::recovery::{FormatId, RootRead, roots};
use crate::storage::store::sim::Shared;
use crate::storage::volume_fixture::{BUFFER, pools_maintained};
use crate::storage::warm_sim::layout;
use crate::storage::{IO_UNIT, SpdkConfig};

#[path = "reach_history_tests.rs"]
mod history;
#[path = "start_commands_tests.rs"]
mod start_commands;

type Cut = Cell<Option<Vec<(u64, u32)>>>;

struct Native<'a> {
    registration: RefCell<Option<ArenaRegistration<'a>>>,
    lands: fn(u64) -> bool,
    cut: &'a Cut,
}

impl<'l> Rig<SpdkDisk<'l, Scripted>> for Native<'_> {
    fn tick(&self) {
        ready_reads(64);
    }

    fn writes(&self) -> usize {
        written()
    }

    fn stop(&self, disk: SpdkDisk<'l, Scripted>) -> bool {
        let registration = self.registration.borrow_mut().take();
        finish(disk, registration.expect("one stop"));
        true
    }

    fn hold(&self) {
        SCRIPT.with_borrow_mut(|script| script.finished = std::iter::repeat_n(0, 64).collect());
    }

    fn cut(&self) -> bool {
        self.hold();
        let waits = SCRIPT.with_borrow(|script| {
            let mut queued = script.queued.iter();
            queued.any(|&at| script.submits[at].write)
        });
        if waits {
            self.cut.set(Some(cut_power(self.lands)));
            SCRIPT.with_borrow_mut(|script| script.finished.clear());
        }
        waits
    }
}

fn written() -> usize {
    SCRIPT.with_borrow(|script| script.submits.iter().filter(|sent| sent.write).count())
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Connects {
    admitted: u32,
    fresh: u32,
    restarted: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attaches {
    AtTheConnect,
    AheadOfTheRecords,
}

struct Device {
    attaches: Attaches,
    starts: Cell<u32>,
    setup: Setup,
    kind: DeviceKind,
    reach: Reach,
    /// The maintenance buffers of each start's arena.
    maintenance: u32,
    config: SpdkConfig,
    bdf: String,
    store: Shared,
    lands: Cell<fn(u64) -> bool>,
    cut: Cut,
}

/// The store of `record`'s first generation and of its volume, under the layout of the cases' storage.
fn stored(record: ShardRecord) -> Shared {
    created(first_generation(record), |shared| {
        let volume = VolumeRecord {
            layout: layout(),
            ..fresh_tests::volume_record()
        };
        fresh_tests::store(shared, volume)
    })
}

impl Device {
    fn blank((row, kind): (usize, DeviceKind), bdf: &str, attaches: Attaches) -> Self {
        let setup = recorded_owner_attach(row, bdf);
        record_mark(&setup.state, MARK);
        stamp_mark(setup.host(), bdf, MARK);
        SCRIPT.with_borrow_mut(|script| script.medium = true);
        let entry = setup.lock.mappings().unwrap().nvme.unwrap();
        assert_eq!(entry.kind, kind, "premise: row {row}");
        let reach = identity_reach(entry.kind, entry.pci);
        let store = stored(single(fresh_tests::shard_record(0), reach));
        Self {
            attaches,
            starts: Cell::new(0),
            setup,
            kind,
            reach,
            maintenance: 1,
            config: CONFIG,
            bdf: bdf.to_owned(),
            store,
            lands: Cell::new(|_| false),
            cut: Cut::default(),
        }
    }

    fn start(&self, steps: &'static [Step]) -> (Ran, Connects) {
        let _assumed = assume_supplies(self.kind);
        let (setup, reach) = (&self.setup, self.reach);
        let env = Environment::detached();
        let heap = crate::storage::test_platform::TestPlatform::heap(4096);
        let maintenance = (self.maintenance, 16384);
        let arena = pools_maintained(heap, (16, BUFFER), (9, BUFFER), maintenance, 2);
        let mut registration = registration_tests::registered(&env, &arena);
        let withheld = (self.attaches == Attaches::AheadOfTheRecords).then(|| {
            self.withheld(&mut registration)
                .expect("the recorded device")
        });
        let withheld = RefCell::new(withheld);
        let native = Native {
            registration: RefCell::new(Some(registration)),
            lands: self.lands.get(),
            cut: &self.cut,
        };
        let count = Cell::new(Connects::default());
        let counted = |add: fn(&mut Connects)| {
            let mut connects = count.get();
            add(&mut connects);
            count.set(connects);
        };
        let connect = Admitted(|kept: Kept| {
            ready_reads(64);
            let mut registration = native.registration.borrow_mut();
            let registration = registration.as_mut().expect("ahead of the stop");
            if self.attaches == Attaches::AheadOfTheRecords {
                let pending = withheld.borrow_mut().take().expect("one connect");
                return match kept {
                    Kept::Admission(admitted) => {
                        counted(|connects| connects.fresh += 1);
                        let admitted = (admitted, reach);
                        pending.install_single_fresh(&Placement, registration, admitted)
                    }
                    Kept::Built(built) => {
                        counted(|connects| connects.restarted += 1);
                        let local = setup.lock.local().expect("the fresh start's local record");
                        pending.install_single_restart(registration, (local, reach, &built))
                    }
                };
            }
            match kept {
                Kept::Admission(admitted) => {
                    counted(|connects| connects.fresh += 1);
                    connect_single_fresh::<Scripted>(
                        setup.host(),
                        &setup.lock,
                        &Placement,
                        registration,
                        admitted,
                        reach,
                        limits(),
                    )
                }
                Kept::Built(built) => {
                    counted(|connects| connects.restarted += 1);
                    let local = setup.lock.local().expect("the fresh start's local record");
                    connect_single_restart::<Scripted>(
                        setup.host(),
                        &setup.lock,
                        registration,
                        self.config,
                        (local, reach, &built),
                        limits(),
                    )
                }
            }
        });
        let single = Single {
            mapped: setup.lock.mappings().unwrap().nvme.unwrap(),
            admit: Box::new(|reach| {
                counted(|connects| connects.admitted += 1);
                match withheld.borrow().as_ref() {
                    Some(pending) => pending.admit(&Placement, reach),
                    None => admit_fresh(setup.host(), &setup.lock, &Placement, self.config, reach),
                }
            }),
        };
        let mut local = owner_records(setup);
        let device = (connect, Some(single), &arena);
        let drive = Drive::Serves(steps);
        self.starts.set(self.starts.get() + 1);
        let run = crate::host::link::tests::run(self.starts.get());
        let ran = started_as(run, &self.store, &mut local, device, drive, &native);
        (ran, count.get())
    }

    fn withheld<'l>(
        &'l self,
        registration: &mut ArenaRegistration<'_>,
    ) -> Result<Pending<'l, Scripted>, SpdkAttachError> {
        let (host, lock) = (self.setup.host(), &self.setup.lock);
        let inventory = lock.mappings().unwrap();
        let entry = inventory.nvme.as_ref().unwrap();
        let claim = BoundClaim::acquire(host, entry, inventory.marks.nvme)?;
        ready_reads(64);
        let claimed = (limits(), claim);
        let mut pending =
            Pending::attach(host, lock, registration, self.config, &inventory, claimed)?;
        registration.map().unwrap();
        registration.verify().unwrap();
        pending.check(registration).unwrap();
        Ok(pending)
    }

    fn restored(&self) {
        let entry = self.setup.lock.mappings().unwrap().nvme.unwrap();
        stamp_pci(self.setup.host(), &self.bdf, entry.pci);
        SCRIPT.with_borrow_mut(|script| script.pci = Some(entry.pci));
        relabel(&entry.serial);
    }
}

const ADMITTED: Connects = Connects {
    admitted: 1,
    fresh: 1,
    restarted: 0,
};

const RESTARTED: Connects = Connects {
    admitted: 0,
    fresh: 0,
    restarted: 1,
};

fn hit(n: u8) -> (Outcome, Vec<u8>) {
    (Outcome::Complete, content(n, n))
}

fn wrote_nothing_behind(ran: &Ran, store: &Shared, arm: &str) {
    let (writes, record) = ran.at_the_end.expect("the tenure served");
    assert_eq!(written(), writes, "{arm}: device writes");
    assert_eq!(shard_now(store), record, "{arm}: the shard record");
}

fn no_reservation(arm: &str) {
    let commands = [Call::Register, Call::Report, Call::Acquire];
    let log = calls();
    assert!(log.contains(&Call::Submit), "premise: {arm}");
    let reserved = commands.iter().any(|call| log.contains(call));
    assert!(!reserved, "{arm}: a reservation command was issued");
}

/// The cold tenure writes one root to each slot. Over one maintenance buffer the warm tenures write none. Over four the
/// one that records a change writes exactly one, over slot A, one of two equal ones, and the one behind it, which serves
/// hits alone, writes none. Both slots then hold whole roots of the format that the record's label names.
fn opens_cold_then_warm_twice(
    kind: (usize, DeviceKind),
    bdf: &str,
    (attaches, keeps, maintenance): (Attaches, bool, u32),
) {
    let device = Device {
        maintenance,
        ..Device::blank(kind, bdf, attaches)
    };
    let (arm, store) = (
        format!("{kind:?}, {attaches:?}, {maintenance} maintenance buffers"),
        &device.store,
    );
    let root = || {
        SCRIPT.with_borrow(|script| {
            let sector = u64::from(script.facts.as_ref().unwrap().sector_size);
            let root = script.media.range(..ROOT_BYTES / sector);
            root.map(|(lba, bytes)| (*lba, bytes.clone()))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(root(), [], "{arm}: premise: a blank disk");

    let filled = &[Step::Fills(9), Step::Fills(11), Step::Gets(9), Step::Names];
    let (cold, connects) = device.start(filled);
    assert_eq!(cold.exit, Exit::Stopped, "{arm}: {:?}", cold.open);
    assert!(
        matches!(&cold.open, Opening::Fresh(_, a) if a.get() == 2),
        "{arm}: {:?}",
        cold.open
    );
    assert_eq!(connects, ADMITTED, "{arm}: the product's admission ran");
    assert_eq!(cold.fetched, [hit(9)], "{arm}: the filled key hits");
    assert_eq!(cold.custody, Some("driver"), "{arm}");
    wrote_nothing_behind(&cold, store, &format!("{arm}: the stop"));
    let (formatted, first) = (root(), shard_now(store));
    // Slot B is the second block of the recorded persistence unit: 4,096 bytes on the nvme, 32 sectors of 512 on the hdd.
    let slot_b = match kind.1 {
        DeviceKind::Hdd => 16_384,
        _ => 4_096,
    };
    assert_eq!(root_writes(), [0, slot_b], "{arm}: the cold tenure's roots");
    assert!(!formatted.is_empty(), "{arm}: the open formats the disk");
    assert!(first.checkpoint.is_some(), "{arm}: a checkpoint is named");
    assert!(
        matches!(first.label, Some(label) if label.state == LabelState::Committed),
        "{arm}: {:?}",
        first.label
    );
    assert_eq!(hold_files(&device.setup), 0, "{arm}: the hold is released");
    if !keeps {
        SCRIPT.with_borrow_mut(|script| script.media.clear());
    }

    let suffixed = &[
        Step::Gets(9),
        Step::Gets(11),
        Step::Fills(10),
        Step::Invalidates(11),
        Step::Drops,
    ];
    let (behind_stop, connects) = device.start(suffixed);
    assert_eq!(
        behind_stop.fetched,
        [hit(9), hit(11)],
        "{arm}: the filled key hits behind the stop"
    );
    assert_eq!(
        behind_stop.exit,
        Exit::Rerun(Rerun::Unwound),
        "{arm}: {:?}",
        behind_stop.open
    );
    warm(&behind_stop, 4, &arm);
    assert_eq!(connects, RESTARTED, "{arm}");
    wrote_nothing_behind(&behind_stop, store, &format!("{arm}: the drop"));
    let second = shard_now(store);
    let (owed, behind) = match maintenance {
        1 => (vec![0, slot_b], 2),
        _ => (vec![0, slot_b, 0], 4),
    };
    assert_eq!(root_writes(), owed, "{arm}: the tenure that records");
    assert_eq!(
        second.checkpoint, first.checkpoint,
        "{arm}: the open suffix"
    );

    let read = &[Step::Gets(9), Step::Gets(10), Step::Gets(11)];
    let (behind_drop, connects) = device.start(read);
    assert_eq!(
        behind_drop.exit,
        Exit::Stopped,
        "{arm}: {:?}",
        behind_drop.open
    );
    warm(&behind_drop, 6, &arm);
    assert_eq!(connects, RESTARTED, "{arm}");
    assert_eq!(behind_drop.custody, Some("driver"), "{arm}");
    wrote_nothing_behind(&behind_drop, store, &format!("{arm}: the second stop"));
    let missing = (Outcome::Missing, Vec::new());
    assert_eq!(
        behind_drop.fetched,
        [hit(9), hit(10), missing],
        "{arm}: the suffix's insert hits and its invalidated key misses"
    );
    assert_eq!(root_writes(), owed, "{arm}: the tenure that serves hits");
    let id = first.label.expect("a committed label").id;
    let under = |epoch: u64| Some((id, (1 << 32) + epoch));
    assert_eq!(
        whole_roots(),
        [under(behind), under(2)],
        "{arm}: the warm starts keep the format"
    );
    if maintenance == 1 {
        assert_eq!(root(), formatted, "{arm}: the warm starts format nothing");
    }
    let third = shard_now(store);
    assert_eq!((third.label, third.attempts), (first.label, 3), "{arm}");
    no_reservation(&arm);
}

/// The byte that each write of the device into the root area began at, in the order of the writes and over every tenure
/// so far.
fn root_writes() -> Vec<u64> {
    SCRIPT.with_borrow(|script| {
        let sector = u64::from(script.facts.as_ref().unwrap().sector_size);
        let writes = script.submits.iter().filter(|sent| sent.write);
        let starts = writes.map(|sent| sent.lba * sector);
        starts.filter(|at| *at < ROOT_BYTES).collect()
    })
}

/// The format ID and the session of the whole root in slot A and of the one in slot B, each block decoded with its
/// checksum over every byte.
fn whole_roots() -> [Option<(FormatId, u64)>; 2] {
    let mut area = [0; ROOT_BYTES as usize];
    SCRIPT.with_borrow(|script| {
        let sector = script.facts.as_ref().unwrap().sector_size as usize;
        for (lba, bytes) in script.media.range(..(ROOT_BYTES as usize / sector) as u64) {
            area[*lba as usize * sector..][..sector].copy_from_slice(bytes);
        }
    });
    let roots = roots(Crc32c::detect(), &area);
    let whole = |read: RootRead| read.ok().map(|(format, session, _)| (format, session));
    [
        whole(roots.a),
        roots.b.into_iter().flatten().find_map(whole),
    ]
}

fn warm(ran: &Ran, epoch: u32, arm: &str) {
    assert!(
        matches!(&ran.open, Opening::Warm(_, a) if a.get() == epoch),
        "{arm}: {:?}",
        ran.open
    );
}

#[test]
fn an_incarnation_opens_a_blank_nvme_or_hdd_cold_and_warm_behind_a_stop_and_a_dropped_owner() {
    let kept = (Attaches::AtTheConnect, true, 1);
    opens_cold_then_warm_twice((1, DeviceKind::Nvme), "0000:6b:00.0", kept);
    opens_cold_then_warm_twice((3, DeviceKind::Hdd), "0000:6b:00.1", kept);
}

#[test]
fn an_incarnation_with_maintenance_buffers_to_spare_keeps_the_format_under_its_warm_tenure_s_root()
{
    let kept = (Attaches::AtTheConnect, true, 4);
    opens_cold_then_warm_twice((1, DeviceKind::Nvme), "0000:6b:00.7", kept);
}

#[test]
fn an_owner_that_attached_its_nvme_or_hdd_ahead_of_its_records_serves_fresh_and_behind_each_restart()
 {
    let kept = (Attaches::AheadOfTheRecords, true, 1);
    opens_cold_then_warm_twice((1, DeviceKind::Nvme), "0000:6b:03.0", kept);
    opens_cold_then_warm_twice((3, DeviceKind::Hdd), "0000:6b:03.1", kept);
}

#[test]
fn each_start_s_bump_records_the_execution_of_its_own_run() {
    let attaches = Attaches::AheadOfTheRecords;
    let device = Device::blank((1, DeviceKind::Nvme), "0000:6b:03.2", attaches);
    let bound = || {
        let binding = shard_now(&device.store).binding.expect("a bound tenure");
        binding.execution.bytes()
    };
    let (fresh, _) = device.start(&[Step::Fills(9), Step::Names]);
    assert_eq!(fresh.exit, Exit::Stopped, "{:?}", fresh.open);
    assert_eq!(
        bound(),
        [0, 0, 0, 0, 0, 0, 0, 2],
        "the first run's incarnation is 2"
    );
    let (restart, _) = device.start(&[]);
    assert_eq!(restart.exit, Exit::Stopped, "{:?}", restart.open);
    assert_eq!(
        bound(),
        [0, 0, 0, 0, 0, 0, 0, 3],
        "the second run's incarnation is 3"
    );
}

#[test]
#[should_panic(expected = "the filled key hits behind the stop")]
fn negative_control_a_disk_that_loses_its_bytes_behind_the_stop_gives_no_warm_hit() {
    let lost = (Attaches::AtTheConnect, false, 1);
    opens_cold_then_warm_twice((1, DeviceKind::Nvme), "0000:6b:00.6", lost);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrong {
    Pair,
    Serial,
}

const OTHER_SERIAL: &str = "AWS0000000000000000";

impl Wrong {
    fn at(self, device: &Device) -> crate::failover::single_reach::SingleReachCheck {
        use super::super::checks::IdentityPart;
        use crate::failover::single_reach::SingleReachCheck;
        let part = match self {
            Self::Pair => {
                let other = (0x1d0f, 0xcd00);
                stamp_pci(device.setup.host(), &device.bdf, other);
                SCRIPT.with_borrow_mut(|script| script.pci = Some(other));
                IdentityPart::Pci { read: Some(other) }
            }
            Self::Serial => {
                relabel(OTHER_SERIAL);
                IdentityPart::Serial {
                    read: Some(OTHER_SERIAL.to_owned()),
                }
            }
        };
        SingleReachCheck::Attach(SpdkAttachError::Identity(part))
    }
}

fn relabel(serial: &str) {
    SCRIPT.with_borrow_mut(|script| {
        let page = script.controller.as_mut().expect("a scripted controller");
        for (at, byte) in page.sn.iter_mut().enumerate() {
            *byte = serial.as_bytes().get(at).copied().unwrap_or(b' ') as _;
        }
    });
}

fn refused_twice_then_cold(wrong: Wrong, kind: (usize, DeviceKind), bdf: &str) {
    use crate::failover::retire::Target;
    use crate::host::cause::Cause;
    let device = Device::blank(kind, bdf, Attaches::AtTheConnect);
    let (arm, store) = (format!("{wrong:?}, {kind:?}"), &device.store);
    let cause = Cause::Open(OpenReason::SingleReach(wrong.at(&device)));

    let (fresh, connects) = device.start(&[]);
    assert_eq!(fresh.exit, Exit::Rerun(Rerun::Unactivated), "{arm}");
    assert_eq!(fresh.open, Opening::Refused(cause.clone()), "{arm}");
    assert_eq!(connects, ADMITTED, "{arm}: refused at the connect");
    let bumped = shard_now(store);
    assert_eq!(
        bumped.attempts, 1,
        "{arm}: a fresh start bumps ahead of its connect"
    );

    let (restart, connects) = device.start(&[]);
    let recovery = Target::of(&bumped);
    assert_eq!(restart.exit, Exit::Held { recovery }, "{arm}");
    assert_eq!(restart.open, Opening::Refused(cause), "{arm}");
    assert_eq!(connects, RESTARTED, "{arm}: refused at the connect");
    assert_eq!(shard_now(store), bumped, "{arm}: the record stands");
    assert!(
        restart.took.is_empty(),
        "{arm}: a held restart parks nowhere"
    );
    let last = restart.last.expect("the held restart's final status");
    assert_eq!(
        last.phase,
        Phase::Held,
        "{arm}: a held restart is not parked"
    );
    let recovery = last.entry.expect("the held restart's entry").recovery;
    assert_eq!(
        (
            recovery.kind,
            recovery.outcome,
            recovery.check,
            recovery.next
        ),
        (
            Some(RecoveryKind::Restart),
            Some(RecoveryOutcome::Refused),
            Some(RecoveryCheck::Driver),
            Some(RecoveryNext::Hold)
        ),
        "{arm}: the entry holds and does not stop"
    );
    assert_eq!(
        device_commands(&calls()),
        0,
        "{arm}: no command reached the disk"
    );

    device.restored();
    let (right, connects) = device.start(&[Step::Fills(9), Step::Gets(9), Step::Names]);
    assert_eq!(right.exit, Exit::Stopped, "{arm}: {:?}", right.open);
    assert_eq!(right.custody, Some("driver"), "{arm}");
    wrote_nothing_behind(&right, store, &format!("{arm}: the stop"));
    assert!(
        matches!(&right.open, Opening::Cold(_, a) if a.get() == 4),
        "{arm}: {:?}",
        right.open
    );
    assert_eq!(
        (connects, right.fetched),
        (RESTARTED, vec![hit(9)]),
        "{arm}"
    );
    assert_eq!(hold_files(&device.setup), 0, "{arm}: the hold is released");
    no_reservation(&arm);
}

#[test]
fn a_disk_of_another_pci_pair_or_serial_is_refused_at_each_connect_and_the_right_one_opens_cold() {
    let (nvme, hdd) = ((1, DeviceKind::Nvme), (3, DeviceKind::Hdd));
    refused_twice_then_cold(Wrong::Pair, nvme, "0000:6b:00.2");
    refused_twice_then_cold(Wrong::Serial, nvme, "0000:6b:00.3");
    refused_twice_then_cold(Wrong::Pair, hdd, "0000:6b:00.4");
    refused_twice_then_cold(Wrong::Serial, hdd, "0000:6b:00.5");
}

fn refused_ahead_of_the_records(device: &Device, wrong: Wrong, arm: &str) {
    use crate::failover::single_reach::SingleReachCheck;
    let SingleReachCheck::Attach(expected) = wrong.at(device) else {
        panic!("{arm}: premise: an attach's refusal");
    };
    let (before, sent, logged) = (shard_now(&device.store), device_commands(&calls()), calls());
    let env = Environment::detached();
    let arena = registration_tests::new_arena();
    let mut registration = registration_tests::registered(&env, &arena);
    let refused = device.withheld(&mut registration).map(|_| ());
    assert_eq!(refused, Err(expected), "{arm}");
    let connects = |log: &[Call]| log.iter().filter(|call| **call == Call::Connect).count();
    let connected = connects(&calls()) - connects(&logged);
    assert_eq!(
        connected,
        usize::from(wrong == Wrong::Serial),
        "{arm}: connects"
    );
    assert_eq!(
        device_commands(&calls()),
        sent,
        "{arm}: no command reached the disk"
    );
    assert_eq!(registration.devices(), 0, "{arm}: no lease is left");
    assert!(
        !attached().contains(&device.bdf),
        "{arm}: the address is free"
    );
    assert_eq!(shard_now(&device.store), before, "{arm}: the record stands");
    device.restored();
}

fn wrong_then_right_twice(wrong: Wrong, kind: (usize, DeviceKind), bdf: &str) {
    let device = Device::blank(kind, bdf, Attaches::AheadOfTheRecords);
    let arm = format!("{wrong:?}, {kind:?}");
    {
        let _assumed = assume_supplies(device.kind);
        refused_ahead_of_the_records(&device, wrong, &format!("{arm}, ahead of a fresh start"));
    }
    assert_eq!(
        shard_now(&device.store).attempts,
        0,
        "{arm}: no bump is spent"
    );
    let (fresh, connects) = device.start(&[Step::Fills(9), Step::Gets(9), Step::Names]);
    assert_eq!(fresh.exit, Exit::Stopped, "{arm}: {:?}", fresh.open);
    assert!(
        matches!(&fresh.open, Opening::Fresh(_, a) if a.get() == 2),
        "{arm}: {:?}",
        fresh.open
    );
    assert_eq!((connects, fresh.fetched), (ADMITTED, vec![hit(9)]), "{arm}");
    {
        let _assumed = assume_supplies(device.kind);
        refused_ahead_of_the_records(&device, wrong, &format!("{arm}, ahead of a restart"));
    }
    let (restart, connects) = device.start(&[Step::Gets(9)]);
    assert_eq!(restart.exit, Exit::Stopped, "{arm}: {:?}", restart.open);
    warm(&restart, 4, &arm);
    assert_eq!(
        (connects, restart.fetched),
        (RESTARTED, vec![hit(9)]),
        "{arm}"
    );
    no_reservation(&arm);
}

#[test]
fn a_disk_of_another_pci_pair_or_serial_is_refused_ahead_of_an_owner_s_records_and_the_right_one_serves()
 {
    let (nvme, hdd) = ((1, DeviceKind::Nvme), (3, DeviceKind::Hdd));
    wrong_then_right_twice(Wrong::Pair, nvme, "0000:6b:03.3");
    wrong_then_right_twice(Wrong::Serial, nvme, "0000:6b:03.4");
    wrong_then_right_twice(Wrong::Pair, hdd, "0000:6b:03.5");
    wrong_then_right_twice(Wrong::Serial, hdd, "0000:6b:03.6");
}
