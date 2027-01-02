//! Cases of a `Drive` and of the drivers it lends, over the scripted native layer. The holder and both owners
//! run on one thread, which holds the layer's one script, and the end of an owner's thread is the drop of its
//! lent driver.

#[path = "drive_tests/siblings_replay.rs"]
mod siblings_replay;

use std::ptr::NonNull;
use std::time::Duration;

use super::super::super::disk_tests::{
    Call, SCRIPT, Scripted, calls, count, facts, post, scripted_sector,
};
use super::super::super::limits::NamespaceFacts;
use super::super::{SCRIPTED_QPAIR, SpdkConfig};
use super::*;
use crate::bind::DeviceKind;
use crate::failover::identity::Key;
use crate::failover::record::Binding;
use crate::failover::records::LabelState;
use crate::host::ranges::tests::stated;
use crate::native::{Environment, Readiness, RegistrationId, Unregistered, registration_tests};
use crate::storage::device::connect::{ConnectError, connect_range};
use crate::storage::device::disk::{
    CommandToken, Completion, CompletionSink, DmaRange, RefusalReason,
};
use crate::storage::device::geometry::DeviceRange;
use crate::storage::recovery::Slot;
use crate::storage::volume::label_tests::{arbitrary_root_area, opened_under};
use crate::storage::volume_fixture::root_of_unit;
use crate::storage::{Head, Labeled, MetadataOutcome, PoolKind};

const PAGE: usize = 4096;
const DEPTH: u32 = 8;
const BDF: &str = "0000:00:1e.0";
/// Half of the scripted drive's 4 GiB, which is one of its two ranges.
const SLICE: u64 = 1 << 31;
const DRIVE: &str = "vol-0123456789abcd";
const NAMES: [&str; 2] = ["vol-0123456789abcd20", "vol-0123456789abcd21"];
const CONFIG: SpdkConfig = SpdkConfig {
    queue_depth: DEPTH,
    queue_pairs: 4,
    timeout_io_us: Some(1_000_000),
    timeout_admin_us: 1_000_000,
    slice: None,
};
/// Raw status words: Write Fault (media error 0x80), Command Abort Requested and Command Aborted due to SQ
/// Deletion (generic 0x07 and 0x08), each with its status code type in bits 9 to 11.
const WRITE_FAULT: u16 = (2 << 9) | (0x80 << 1);
const ABORTED: u16 = 0x07 << 1;
const SQ_DELETED: u16 = 0x08 << 1;
const FORMAT: FormatId = FormatId([0x44; 16]);
const FOREIGN: FormatId = FormatId([0x99; 16]);
/// The reads of the first two root slots that the holder of each [`lender`] made when it took its drive.
const HEAD_READS: usize = 2;
/// The metadata prefix that [`root_of_unit`] records, in units.
const PREFIX: u64 = 96;

thread_local! {
    /// The directory of the device lock that the last [`held`] of this thread took.
    static LOCKS: std::cell::RefCell<std::path::PathBuf> = std::cell::RefCell::default();
}

type Lender = Drive<'static, Scripted>;
type Driver = SpdkDisk<'static, Scripted, Lent>;

/// The holder's scripted driver with `pairs` queue pairs, no pair of its own and a device lock, and the
/// mapped entry of its controller.
fn held(case: &str, pairs: u32) -> (SpdkDisk<'static, Scripted>, NvmeBinding) {
    held_of(case, pairs, 16, DEPTH)
}

/// `entries` sets the namespace's maximum queue size; `depth` sets the requested depth.
fn held_of(
    case: &str,
    pairs: u32,
    entries: u32,
    depth: u32,
) -> (SpdkDisk<'static, Scripted>, NvmeBinding) {
    held_on(case, pairs, (entries, depth), 1 << 23)
}

/// [`held_of`] on a namespace of `sectors` sectors of 512 bytes.
fn held_on(
    case: &str,
    pairs: u32,
    (entries, depth): (u32, u32),
    sectors: u64,
) -> (SpdkDisk<'static, Scripted>, NvmeBinding) {
    SCRIPT.take();
    let address = format!("scripted:drive-{case}");
    let namespace = NamespaceFacts {
        max_queue_size: entries,
        sectors,
        ..facts()
    };
    let limits = namespace.limits(depth).unwrap().over(depth, pairs);
    let mut disk = SpdkDisk::<Scripted>::scripted_pairs(&address, limits, pairs).without_pair();
    let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "drive", 0o700);
    disk.hold(DeviceLock::acquire(&dir, BDF).unwrap());
    LOCKS.set(dir);
    disk.set_facts(crate::storage::volume_fixture::facts_for(
        limits.capacity,
        limits.transfer,
    ));
    let held = disk.facts.identity.clone();
    let entry = NvmeBinding {
        volume: DRIVE.to_owned(),
        bdf: address,
        nsid: held.nsid,
        sector_size: held.sector_size,
        capacity: held.capacity,
        original_driver: "nvme".to_owned(),
        original_override: None,
        kind: DeviceKind::Nvme,
        serial: held.serial,
        pci: (0, 0),
    };
    (disk, entry)
}

/// Writes a root of `format` into root slot `slot` of the scripted medium, which the script models from here on.
fn rooted(format: FormatId, slot: Slot) {
    SCRIPT.with_borrow_mut(|script| script.medium = true);
    rooted_at(0, format, slot);
}

/// A drive over `disk`, which reads the scripted medium's first two root slots under a registration of its own.
fn taken(
    disk: SpdkDisk<'static, Scripted>,
    config: SpdkConfig,
    entry: &NvmeBinding,
    count: u8,
) -> Result<Lender, (LendRefusal, Box<SpdkDisk<'static, Scripted>>)> {
    taken_within(disk, (config, count), entry, Duration::from_secs(5)).0
}

type Arena = crate::storage::BufferArena<crate::storage::test_platform::TestPlatform>;

type Taken = Result<Lender, (LendRefusal, Box<SpdkDisk<'static, Scripted>>)>;

/// [`taken`] with each unit's read bounded by `bound`, and the arena that lent the read's buffer.
fn taken_within(
    mut disk: SpdkDisk<'static, Scripted>,
    (config, count): (SpdkConfig, u8),
    entry: &NvmeBinding,
    bound: Duration,
) -> (Taken, &'static Arena) {
    let env = Box::leak(Box::new(Environment::detached()));
    let arena = &*Box::leak(Box::new(registration_tests::new_arena()));
    let registration = Box::leak(Box::new(registration_tests::ready(env, arena)));
    (disk.registration, disk.ready) = (registration.id(), registration.readiness());
    let head = HeadRead {
        registration,
        buffer: arena.acquire(PoolKind::ReadResponse).unwrap(),
        units: PREFIX,
        bound,
    };
    let unleased = |disk: &mut SpdkDisk<'static, Scripted>| {
        (disk.registration, disk.ready) = (RegistrationId::SCRIPTED, Readiness::verified());
    };
    let drive = match Drive::over(disk, config, entry, count, head) {
        Ok(mut drive) => {
            unleased(&mut drive.disk);
            Ok(drive)
        }
        Err((refusal, mut disk)) => {
            unleased(&mut disk);
            Err((refusal, disk))
        }
    };
    (drive, arena)
}

/// A drive over `disk` whose first range holds roots of [`FORMAT`] while the holder reads them. The script
/// models no medium behind the read.
fn over(
    disk: SpdkDisk<'static, Scripted>,
    config: SpdkConfig,
    entry: &NvmeBinding,
    count: u8,
) -> Result<Lender, (LendRefusal, Box<SpdkDisk<'static, Scripted>>)> {
    rooted(FORMAT, Slot::A);
    rooted(FORMAT, Slot::B);
    let drive = taken(disk, config, entry, count);
    SCRIPT.with_borrow_mut(|script| {
        script.medium = false;
        script.media.clear();
    });
    drive
}

fn lender(case: &str) -> Lender {
    lender_of(case, 16, DEPTH)
}

fn lender_of(case: &str, entries: u32, depth: u32) -> Lender {
    let (disk, entry) = held_of(case, 4, entries, depth);
    let config = SpdkConfig {
        queue_depth: depth,
        ..CONFIG
    };
    let drive = over(disk, config, &entry, 2);
    sectored(drive.map_err(|(refusal, _)| refusal).unwrap())
}

/// `drive` with the sector size of each range's commands scripted as 512 bytes.
fn sectored(drive: Lender) -> Lender {
    for range in &drive.ranges {
        let contexts = [0, drive.limits.depth - 1].map(|index| range.slots.context(index).addr());
        scripted_sector(contexts, 512);
    }
    drive
}

fn evenly(mut drive: Lender) -> Lender {
    let (limits, per) = (drive.limits, drive.per);
    let rings = drive.disk.staging().rings();
    for (range, rings) in drive.ranges.iter_mut().zip(rings.chunks_exact(per)) {
        range.slots = Slots::over(limits.depth, rings, limits.commands);
    }
    sectored(drive)
}

/// One owner's tenure of `range`: its registration's parts, its pages and its lent driver of the kind
/// `nvme`, with the data gate open over the pages.
struct Owner {
    disk: Driver,
    pages: Box<[u8]>,
    registration: &'static mut ArenaRegistration<'static>,
}

fn owner(drive: &mut Lender, range: usize) -> Owner {
    let env = Box::leak(Box::new(Environment::detached()));
    let arena = Box::leak(Box::new(registration_tests::new_arena()));
    let registration = Box::leak(Box::new(registration_tests::ready(env, arena)));
    let (disk, pages) = seated(drive, range, registration);
    Owner {
        disk,
        pages,
        registration,
    }
}

fn seated(
    drive: &mut Lender,
    range: usize,
    registration: &mut ArenaRegistration<'_>,
) -> (Driver, Box<[u8]>) {
    let seat = drive.lend(range).unwrap();
    let binding = Binding {
        instance: "i-0123456789abcdef0".to_owned(),
        volume: NAMES[range].to_owned(),
        attachment: "attachment".to_owned(),
    };
    let key = Key::decode((1 << 32) | 1).unwrap();
    let record = LocalRecord::fresh(binding, key, || Some([7; 16])).unwrap();
    let mut disk = Driver::seated(seat, registration, record);
    let facts = disk.facts.clone();
    disk.set_facts_as(DeviceKind::Nvme, facts);
    let mut pages = vec![0u8; drive.limits.depth as usize * PAGE].into_boxed_slice();
    let base = pages.as_mut_ptr().addr();
    disk.registered = Some((base, usize::MAX - base));
    disk.medium_withheld = false;
    (disk, pages)
}

#[test]
fn a_leased_range_refuses_the_medium_ahead_of_its_authority_and_its_stop_returns_the_lease_and_the_range()
 {
    let mut drive = lender("leased");
    let setup = crate::bind::authority_tests::Setup::new();
    let env = Box::leak(Box::new(Environment::detached()));
    let arena = Box::leak(Box::new(registration_tests::new_arena()));
    let mut registration = registration_tests::ready(env, arena);
    let seat = drive.lend(0).unwrap();
    let entry = seat.entry().clone();
    let leased = Leased::new(seat, &setup.lock, &mut registration);
    assert_eq!((leased.entry(), registration.devices()), (&entry, 1));
    let mut disk = leased.into_disk();
    assert_eq!(disk.pair(), None, "a lease installs no authority");
    let submits = count(Call::Submit);
    for write in [true, false] {
        let refused = submit(&mut disk, &mut [0; PAGE], write, 0, 0);
        assert!(refused.is_err(), "write {write}: {refused:?}");
    }
    assert_eq!(
        count(Call::Submit),
        submits,
        "no command reached the device"
    );
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    let proof = disk
        .stop_proof()
        .expect("the drained range proves its stop");
    assert_eq!(registration.device_stopped(proof), Ok(()));
    assert_eq!(registration.devices(), 0);
    drop(disk);
    assert_eq!(drive.turn(1), Turn::Lending);
    assert!(
        drive.lend(0).is_ok(),
        "the range is free for its next tenure"
    );
}

fn submit(
    disk: &mut SpdkDisk<'_, Scripted, Lent>,
    pages: &mut [u8],
    write: bool,
    token: u64,
    unit: u64,
) -> Result<(), RefusalReason> {
    let at = usize::try_from(token).unwrap() * PAGE;
    let page = &mut pages[at..at + PAGE];
    let memory = DmaRange::new(NonNull::from(page).cast(), at, PAGE as u32);
    let device = DeviceRange::new(unit * PAGE as u64, PAGE as u32).unwrap();
    let token = CommandToken::from_raw(token);
    // SAFETY: the page stays the command's until its terminal or the proven stop.
    let taken = unsafe {
        match write {
            true => disk.submit_write(token, device, memory),
            false => disk.submit_read(token, device, memory),
        }
    };
    taken.map_err(|refusal| refusal.reason)
}

impl Owner {
    fn submit(&mut self, write: bool, token: u64, unit: u64) -> Result<(), RefusalReason> {
        submit(&mut self.disk, &mut self.pages, write, token, unit)
    }

    fn submit_list(&mut self, token: u64, unit: u64) -> Result<(), RefusalReason> {
        let at = usize::try_from(token).unwrap() * PAGE;
        let page = &mut self.pages[at..at + PAGE];
        let memory = DmaRange::new(NonNull::from(page).cast(), at, PAGE as u32);
        let device = DeviceRange::new(unit * PAGE as u64, PAGE as u32).unwrap();
        let token = CommandToken::from_raw(token);
        // SAFETY: the page stays the command's until its terminal or the proven stop.
        let taken = unsafe { self.disk.submit_write_list(token, device, &[memory]) };
        taken.map_err(|refusal| refusal.reason)
    }

    fn submit_long(&mut self, token: u64) -> Result<(), RefusalReason> {
        let len = self.disk.limits.transfer + PAGE as u32;
        let memory = DmaRange::new(NonNull::from(&mut *self.pages).cast(), 0, len);
        let device = DeviceRange::new(0, len).unwrap();
        // SAFETY: the scripted layer reads no byte of a command, and the driver refuses this one.
        let taken = unsafe {
            self.disk
                .submit_write(CommandToken::from_raw(token), device, memory)
        };
        taken.map_err(|refusal| refusal.reason)
    }

    fn pick(&mut self, room: usize) -> Vec<(u64, u16)> {
        self.picked(false, room).1
    }

    /// One pick into an output of `room`, the reaping pick where `reaping` is true: the reaping pick's answer,
    /// the count of the entries its polls took (`None` for the ordinary pick), and the terminals delivered.
    fn picked(&mut self, reaping: bool, room: usize) -> (Option<usize>, Vec<(u64, u16)>) {
        let mut out: Vec<Completion> = Vec::with_capacity(room);
        let mut sink = CompletionSink::new(&mut out, room);
        let taken = match reaping {
            true => Some(self.disk.pick_arrived(&mut sink)),
            false => {
                self.disk.pick_completions(&mut sink);
                None
            }
        };
        let raw = |completion: &Completion| match completion.status {
            crate::storage::DeviceStatus::Nvme(raw) => raw,
            other => panic!("the driver reports NVMe status words: {other:?}"),
        };
        let delivered = out.iter().map(|done| (done.token.raw(), raw(done)));
        (taken, delivered.collect())
    }

    fn phase(&self) -> SeatPhase {
        self.disk.holder.shared.phase(self.disk.holder.range)
    }
}

/// The scripted device finishes none of the commands it holds until [`finish`] is called.
fn stall() {
    SCRIPT.with_borrow_mut(|script| script.finished.extend([0; 64]));
}

fn finish() {
    SCRIPT.with_borrow_mut(|script| script.finished.clear());
}

/// The indexes, from `SCRIPTED_QPAIR`, of the queue pairs the calls of kind `named` from call `from` on named.
fn pairs_of(named: Call, from: usize) -> Vec<usize> {
    let made = calls();
    SCRIPT.with_borrow(|script| {
        (made.iter().zip(&script.handles).skip(from))
            .filter(|(made, _)| **made == named)
            .map(|(_, handle)| handle - SCRIPTED_QPAIR)
            .collect()
    })
}

/// The calls that touch the controller beyond an owner's own queue pairs: the disable, an admin poll, a
/// register read, the free of a pair and the detach.
fn controller_calls() -> usize {
    let holder = [
        Call::Disconnect,
        Call::Admin,
        Call::Registers,
        Call::Free,
        Call::Detach,
    ];
    calls().iter().filter(|call| holder.contains(call)).count()
}

#[test]
fn a_drive_gives_each_range_the_same_count_of_pairs_a_cell_its_slice_and_the_entry_under_its_name()
{
    for (granted, per) in [(4, 2), (3, 1), (2, 1)] {
        let (disk, entry) = held(&format!("start-{granted}"), granted);
        let before = count(Call::RegisterTimeout);
        let drive = over(disk, CONFIG, &entry, 2);
        let mut drive = drive.map_err(|(refusal, _)| refusal).unwrap();
        assert_eq!(
            count(Call::RegisterTimeout),
            before + 1,
            "granted {granted}"
        );
        let seats = [0, 1].map(|range| drive.lend(range).unwrap());
        for (range, seat) in seats.iter().enumerate() {
            let pairs: Vec<usize> = (seat.pairs.iter())
                .map(|pair| pair.as_ptr().addr() - SCRIPTED_QPAIR)
                .collect();
            let own: Vec<usize> = (range * per..(range + 1) * per).collect();
            assert_eq!(
                pairs, own,
                "granted {granted}: range {range} holds its own pairs"
            );
            assert_eq!(seat.entry().volume, NAMES[range]);
            assert_eq!(
                (seat.entry().bdf.as_str(), seat.entry().serial.as_str()),
                (entry.bdf.as_str(), entry.serial.as_str())
            );
            let base = range as u64 * SLICE;
            assert_eq!((seat.slice().base, seat.slice().length), (base, SLICE));
            assert_eq!(
                seat.head(),
                HeadSlots::Roots(FORMAT, Some(FORMAT)),
                "each lend hands on the holder's reading of the first two root slots"
            );
            let grant = seat.facts.identify.queue().unwrap();
            assert_eq!(grant.pairs as usize, per, "granted {granted}");
            assert_eq!(seat.limits.depth, DEPTH.min(grant.commands * grant.pairs));
        }
        assert_ne!(
            seats[0].slots.timeout_arg(),
            seats[1].slots.timeout_arg(),
            "each range has a cell of its own"
        );
        assert_eq!(drive.lend(0).err(), Some(LendRefusal::Taken));
        assert_eq!(drive.lend(2).err(), Some(LendRefusal::Taken));
    }
}

#[test]
fn a_drive_refuses_a_grant_below_one_pair_a_range_and_a_count_a_name_or_a_size_that_gives_no_ranges()
 {
    let refused = |case: &str, granted, count, config, edit: fn(&mut NvmeBinding)| {
        let (disk, mut entry) = held(case, granted);
        edit(&mut entry);
        let before = calls().len();
        let refusal = over(disk, config, &entry, count).err();
        assert_eq!(
            calls().len(),
            before,
            "{case}: a refusal makes no native call"
        );
        refusal.map(|(refusal, _)| refusal)
    };
    let pairs = LendRefusal::Pairs {
        granted: 1,
        ranges: 2,
    };
    assert_eq!(refused("few", 1, 2, CONFIG, |_| {}), Some(pairs));
    for count in [0, 1, 9] {
        assert_eq!(
            refused(&format!("count-{count}"), 4, count, CONFIG, |_| {}),
            Some(LendRefusal::Split),
            "a drive is split into two to eight ranges"
        );
    }
    let short = |entry: &mut NvmeBinding| entry.volume = "vol-0123456789abc".to_owned();
    assert_eq!(
        refused("name", 4, 2, CONFIG, short),
        Some(LendRefusal::Split),
        "a mapped name of 13 digits takes no two digits of a range"
    );
    let other = |entry: &mut NvmeBinding| entry.serial = "vol1".to_owned();
    assert_eq!(
        refused("entry", 4, 2, CONFIG, other),
        Some(LendRefusal::Entry)
    );
    let depthless = SpdkConfig {
        queue_depth: 0,
        ..CONFIG
    };
    assert_eq!(
        refused("config", 4, 2, depthless, |_| {}),
        Some(LendRefusal::Config),
        "a range of no command is refused as the attach refuses it"
    );
}

#[test]
fn a_drive_refuses_a_holder_s_driver_that_serves_a_part_of_the_drive_ahead_of_its_first_read() {
    for part in [(0, SLICE), (SLICE, SLICE), (4096, 2 * SLICE - 4096)] {
        let (base, length) = part;
        let (mut disk, entry) = held(&format!("part-{base}"), 4);
        disk.serve(Slice { base, length }).unwrap();
        let before = calls().len();
        let refused = over(disk, CONFIG, &entry, 2).err();
        assert_eq!(
            (refused.map(|(refusal, _)| refusal), calls().len() - before),
            (Some(LendRefusal::Driver), 0),
            "the driver of {length} bytes at byte {base} reads no head and lends nothing"
        );
    }
}

#[test]
fn a_planned_stop_drains_its_own_pairs_beside_a_serving_sibling_and_the_next_tenure_gets_them() {
    planned_stop(false);
}

#[test]
#[should_panic(expected = "a range's stop sends no reset and no admin command")]
fn negative_control_a_range_stopped_by_the_controller_s_disable_is_read() {
    planned_stop(true);
}

/// `disable` stops the range as an owner of a whole drive stops: by the controller's disable.
fn planned_stop(disable: bool) {
    let mut drive = lender(&format!("planned-{disable}"));
    let (mut stopping, mut sibling) = (owner(&mut drive, 0), owner(&mut drive, 1));
    stall();
    for token in 0..3 {
        assert_eq!(stopping.submit(true, token, token), Ok(()));
    }
    assert_eq!(sibling.submit(true, 0, 0), Ok(()));
    let from = calls().len();
    assert_eq!(stopping.disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(stopping.phase(), SeatPhase::Stopping);
    assert_eq!(
        stopping.submit(true, 3, 3),
        Err(RefusalReason::DeviceGone),
        "a stopping driver accepts nothing"
    );
    assert_eq!(drive.turn(0), Turn::Lending);
    assert_eq!(drive.lend(0).err(), Some(LendRefusal::Taken));
    assert!(
        stopping.disk.stop_proof().is_none(),
        "no proof with a write open"
    );
    finish();
    assert_eq!(
        sibling.pick(4),
        [(0, 0)],
        "the sibling serves through the stop"
    );
    assert_eq!(sibling.submit(false, 1, 1), Ok(()));
    assert_eq!(stopping.disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(stopping.phase(), SeatPhase::Drained);
    assert!(stopping.disk.stop_proof().is_some());
    let polled = pairs_of(Call::Poll, from);
    assert!(
        polled.contains(&0),
        "the stop polled its own pair: {polled:?}"
    );
    if disable {
        let _ = drive.disk.quiesce();
    }
    assert_eq!(
        controller_calls(),
        0,
        "a range's stop sends no reset and no admin command: {:?}",
        calls()
    );
    assert_eq!(drive.turn(1), Turn::Lending);
    assert!(!sibling.disk.lost());
    let again = drive.lend(0).unwrap();
    let pairs: Vec<usize> = (again.pairs.iter())
        .map(|pair| pair.as_ptr().addr() - SCRIPTED_QPAIR)
        .collect();
    assert_eq!(pairs, [0, 1], "the next tenure takes the drained pairs");
    assert_eq!(sibling.pick(4), [(1, 0)]);
}

fn served(owner: &mut Owner, why: &str) {
    assert_eq!(owner.submit(true, 0, 0), Ok(()), "{why}");
    assert_eq!(owner.disk.ring(), 1, "{why}");
    let mark = calls().len();
    assert!(owner.pick(4).is_empty(), "{why}: nothing is posted");
    assert!(pairs_of(Call::Poll, mark).is_empty(), "{why}");
    post(SCRIPTED_QPAIR, 1);
    assert_eq!(owner.pick(4), [(0, 0)], "{why}");
}

#[test]
fn a_range_s_first_tenure_reads_its_ring_from_where_the_holder_s_own_driver_left_it() {
    let (mut disk, entry) = held("ring-holder", 4);
    let mut page = vec![0u8; PAGE].into_boxed_slice();
    let base = page.as_mut_ptr().addr();
    disk.registered = Some((base, usize::MAX - base));
    let memory = DmaRange::new(NonNull::from(&mut page[..]).cast(), 0, PAGE as u32);
    let device = DeviceRange::new(0, PAGE as u32).unwrap();
    let taken = unsafe { disk.submit_read(CommandToken::from_raw(7), device, memory) };
    assert_eq!(taken, Ok(()));
    let mut out: Vec<Completion> = Vec::with_capacity(1);
    disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
    assert_eq!(out.len(), 1, "premise: the holder took one completion");
    let drive = over(disk, CONFIG, &entry, 2);
    let mut drive = drive.map_err(|(refusal, _)| refusal).unwrap();
    SCRIPT.with_borrow_mut(|script| script.posts = true);
    let mut first = owner(&mut drive, 0);
    served(&mut first, "behind the holder's own read");
}

#[test]
fn a_range_s_next_tenure_reads_each_ring_from_the_entry_behind_the_last_one_taken() {
    let mut drive = lender("ring-place");
    SCRIPT.with_borrow_mut(|script| script.posts = true);
    let mut first = owner(&mut drive, 0);
    served(&mut first, "the first tenure");
    assert_eq!(first.submit(true, 1, 1), Ok(()));
    assert_eq!(first.disk.quiesce(), QuiesceStatus::Pending);
    post(SCRIPTED_QPAIR, 1);
    assert_eq!(first.disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(drive.turn(0), Turn::Lending);
    let mut second = owner(&mut drive, 0);
    served(&mut second, "behind a stop that took one completion");
    assert_eq!(second.submit(true, 1, 1), Ok(()));
    drop(second);
    assert_eq!(drive.turn(1), Turn::Lending);
    post(SCRIPTED_QPAIR, 1);
    assert_eq!(drive.turn(2), Turn::Lending);
    let mut third = owner(&mut drive, 0);
    served(&mut third, "behind an end that the holder drained");
}

/// Where an owner's thread ends: with a read held in the cell, with a read or a write at the device, with
/// a completion that the drive posted and the owner never polled, and with nothing accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    Idle,
    HeldRead,
    ReadOut,
    WriteOut,
    Posted,
    HeldAndOut,
}

#[test]
fn a_thread_that_ends_at_each_cut_is_drained_by_the_holder_ahead_of_its_range_s_next_lend() {
    cut_sweep(false);
}

#[test]
#[should_panic(expected = "no pair is lent with a command open")]
fn negative_control_a_range_freed_with_no_drain_lends_a_pair_with_a_command_open() {
    cut_sweep(true);
}

/// `undrained` frees an ended range with no poll of its pairs.
fn cut_sweep(undrained: bool) {
    use Cut::{HeldAndOut, HeldRead, Idle, Posted, ReadOut, WriteOut};
    for cut in [Idle, HeldRead, ReadOut, WriteOut, Posted, HeldAndOut] {
        let mut drive = lender(&format!("cut-{cut:?}-{undrained}"));
        let (mut ending, mut sibling) = (owner(&mut drive, 0), owner(&mut drive, 1));
        stall();
        let out = match cut {
            Idle => 0,
            HeldRead => {
                assert_eq!(ending.submit(false, 0, 0), Ok(()));
                0
            }
            ReadOut | Posted => {
                assert_eq!(ending.submit(false, 0, 0), Ok(()));
                assert!(ending.pick(4).is_empty());
                1
            }
            WriteOut => {
                assert_eq!(ending.submit(true, 0, 0), Ok(()));
                1
            }
            HeldAndOut => {
                assert_eq!(ending.submit(true, 0, 0), Ok(()));
                assert_eq!(ending.submit(false, 1, 1), Ok(()));
                1
            }
        };
        if cut == Posted {
            finish();
        }
        let submitted = count(Call::Submit);
        assert_eq!(
            submitted - HEAD_READS,
            out,
            "{cut:?}: the commands that reached the native layer"
        );
        let accepted = ending.disk.witness().accepted;
        let Owner {
            disk,
            pages,
            registration,
        } = ending;
        drop(disk);
        assert_eq!(drive.shared.phase(0), SeatPhase::Ended, "{cut:?}");
        assert_eq!(sibling.submit(true, 0, 0), Ok(()));
        let from = calls().len();
        let turned = drive.turn(0);
        assert_eq!(turned, Turn::Lending, "{cut:?}");
        assert_eq!(
            count(Call::Submit),
            submitted + 1,
            "{cut:?}: a held read is sent by nobody"
        );
        let open = out > 0 && cut != Posted;
        if open {
            assert_eq!(
                drive.shared.phase(0),
                SeatPhase::Ended,
                "{cut:?}: a command is open"
            );
            if undrained {
                drive
                    .shared
                    .turn(0, None, &[SeatPhase::Ended], SeatPhase::Free);
            }
            assert_eq!(
                drive.lend(0).err(),
                Some(LendRefusal::Taken),
                "{cut:?}: no pair is lent with a command open"
            );
            assert_eq!(
                pairs_of(Call::Poll, from),
                [0],
                "{cut:?}: the holder polls the ended pair"
            );
            assert!(
                drive.ended_proof(0).is_none(),
                "{cut:?}: no stop proof with a command open"
            );
            finish();
            assert_eq!(drive.turn(1), Turn::Lending, "{cut:?}");
        }
        assert_eq!(
            drive.shared.phase(0),
            SeatPhase::Free,
            "{cut:?}: accepted {accepted}"
        );
        assert_eq!(
            registration.devices(),
            1,
            "{cut:?}: premise: the dropped driver's lease is counted"
        );
        let proof = drive.ended_proof(0);
        let proof = proof.expect("the holder's drain proves the ended tenure's stop");
        registration.device_stopped(proof).unwrap();
        assert_eq!(
            registration.devices(),
            0,
            "{cut:?}: the ended owner's registration can be undone"
        );
        assert!(drive.ended_proof(0).is_none(), "{cut:?}: one proof a lease");
        let staging = unsafe { drive.ranges[0].slots.staging() };
        assert_eq!((staging.accepted(), staging.held.len()), (0, 0), "{cut:?}");
        assert_eq!(controller_calls(), 0, "{cut:?}: {:?}", calls());
        let mut next = owner(&mut drive, 0);
        assert_eq!(next.disk.witness().accepted, 0, "{cut:?}");
        finish();
        assert_eq!(sibling.pick(4), [(0, 0)], "{cut:?}: the sibling serves on");
        drop(pages);
    }
}

#[test]
fn a_read_at_the_device_keeps_the_stopped_owner_s_lease_until_the_drive_posts_its_completion() {
    let mut drive = lender("held-read");
    let (mut stopping, mut sibling) = (owner(&mut drive, 0), owner(&mut drive, 1));
    stall();
    assert_eq!(stopping.submit(false, 0, 0), Ok(()));
    assert!(stopping.pick(4).is_empty());
    assert_eq!(
        count(Call::Submit) - HEAD_READS,
        1,
        "premise: the read is at the device"
    );
    for turn in 0..3 {
        assert_eq!(
            stopping.disk.quiesce(),
            QuiesceStatus::Pending,
            "turn {turn}"
        );
        assert!(
            stopping.disk.stop_proof().is_none(),
            "turn {turn}: the arena's lease stays with the driver while the device can write the page"
        );
        assert_eq!(
            sibling.submit(true, turn, turn),
            Ok(()),
            "the sibling takes memory"
        );
        assert_eq!(drive.turn(turn), Turn::Lending);
    }
    assert!(stopping.disk.lease.is_some());
    finish();
    assert_eq!(stopping.disk.quiesce(), QuiesceStatus::Stopped);
    assert!(stopping.disk.stop_proof().is_some());
    assert_eq!(controller_calls(), 0);
}

/// Turns the holder from `at` until its controller's disable is proven, and returns the turn after `at` in
/// which that was.
fn stopped_within(drive: &mut Lender, at: u64) -> u64 {
    for turn in 1..8 {
        if drive.turn(at + turn) == Turn::Stopped {
            return turn;
        }
    }
    panic!("the disable is proven within eight turns");
}

fn first(named: Call) -> Option<usize> {
    calls().iter().position(|call| *call == named)
}

#[test]
fn a_range_open_at_its_bound_is_closed_and_the_disable_follows_each_seat_s_last_native_call() {
    let mut drive = lender("bound");
    let (mut open, mut sibling) = (owner(&mut drive, 0), owner(&mut drive, 1));
    stall();
    assert_eq!(open.submit(true, 0, 0), Ok(()));
    assert_eq!(sibling.submit(true, 0, 0), Ok(()));
    assert_eq!(open.disk.quiesce(), QuiesceStatus::Pending);
    let seen = 1_000;
    assert_eq!(
        drive.turn(seen),
        Turn::Lending,
        "the holder's first sight of the stop"
    );
    assert_eq!(drive.turn(seen + DRAIN_BOUND_US - 1), Turn::Lending);
    assert_eq!(
        open.disk.quiesce(),
        QuiesceStatus::Pending,
        "a retry restarts no bound"
    );
    assert_eq!(open.phase(), SeatPhase::Stopping);
    let bound = seen + DRAIN_BOUND_US;
    assert_eq!(drive.turn(bound), Turn::Closing);
    assert_eq!(open.phase(), SeatPhase::Overdue);
    assert_eq!(drive.lend(0).err(), Some(LendRefusal::Closed));
    let given_up = calls().len();
    assert_eq!(open.disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(open.phase(), SeatPhase::Quiet);
    assert_eq!(
        calls().len(),
        given_up,
        "an overdue driver makes no native call"
    );
    assert_eq!(
        drive.turn(bound + 1),
        Turn::Closing,
        "the sibling still serves"
    );
    assert_eq!(
        controller_calls(),
        0,
        "no disable ahead of the last seat: {:?}",
        calls()
    );
    finish();
    assert_eq!(
        sibling.disk.quiesce(),
        QuiesceStatus::Stopped,
        "a planned end drains"
    );
    let last = calls().len();
    assert_eq!(
        open.disk.quiesce(),
        QuiesceStatus::Pending,
        "no proof ahead of the disable"
    );
    stopped_within(&mut drive, bound + 1);
    assert!(first(Call::Disconnect).is_some_and(|disable| disable >= last));
    assert_eq!(
        count(Call::Free),
        4,
        "the holder frees every pair behind the proof"
    );
    assert_eq!(
        open.disk.quiesce(),
        QuiesceStatus::Stopped,
        "the seat takes the holder's proof"
    );
    assert!(open.disk.stop_proof().is_some());
    assert_eq!(open.disk.witness().accepted, 0);
    assert_eq!(drive.lend(1).err(), Some(LendRefusal::Closed));
    let detached = drive.detach(&Unregistered::scripted());
    assert!(detached.is_ok_and(|mark| mark.is_none()));
}

#[test]
fn a_range_with_a_failed_write_serves_on_and_its_stop_ends_every_range_behind_the_sibling_s_drain()
{
    failed_write(false);
}

#[test]
#[should_panic(expected = "no disable ahead of the last seat")]
fn negative_control_a_holder_that_disables_beside_a_serving_seat_is_read() {
    failed_write(true);
}

/// `early` starts the controller's disable while the sibling still serves.
fn failed_write(early: bool) {
    let mut drive = lender(&format!("failed-write-{early}"));
    let (mut failing, mut sibling) = (owner(&mut drive, 0), owner(&mut drive, 1));
    SCRIPT.with_borrow_mut(|script| script.status.push_back(WRITE_FAULT));
    assert_eq!(failing.submit(true, 0, 0), Ok(()));
    assert_eq!(
        failing.pick(4),
        [(0, WRITE_FAULT)],
        "the status passes through"
    );
    assert!(!failing.disk.lost() && !sibling.disk.lost());
    assert_eq!(failing.submit(true, 1, 1), Ok(()), "the range serves on");
    assert_eq!(failing.pick(4), [(1, 0)]);
    assert_eq!(drive.turn(0), Turn::Lending);
    assert_eq!(failing.disk.quiesce(), QuiesceStatus::Failed(None));
    assert_eq!(failing.phase(), SeatPhase::Quiet);
    assert!(
        failing.disk.stop_proof().is_none(),
        "a failed write gives no proof"
    );
    assert_eq!(drive.failed(), None, "ahead of the turn that reads the end");
    assert_eq!(drive.turn(1), Turn::Closing);
    assert_eq!((drive.failed(), drive.undrained()), (Some(0), None));
    assert_eq!(drive.lend(0).err(), Some(LendRefusal::Closed));
    assert_eq!(
        sibling.submit(true, 0, 0),
        Ok(()),
        "the sibling serves until it is asked to stop"
    );
    if early {
        let _ = drive.disk.quiesce();
    }
    assert_eq!(
        controller_calls(),
        0,
        "no disable ahead of the last seat: {:?}",
        calls()
    );
    assert_eq!(sibling.disk.quiesce(), QuiesceStatus::Stopped);
    stopped_within(&mut drive, 1);
    assert_eq!(failing.disk.quiesce(), QuiesceStatus::Stopped);
    assert!(failing.disk.stop_proof().is_some());
}

#[test]
fn the_longest_road_to_an_ended_range_s_proof_ends_inside_the_body_s_patience() {
    use crate::host::owner_body::PATIENCE_US;
    let mut drive = lender("longest-proof");
    let (mut dead, mut slow) = (owner(&mut drive, 0), owner(&mut drive, 1));
    stall();
    assert_eq!(dead.submit(true, 0, 0), Ok(()));
    drop(dead.disk);
    let seen = 1_000;
    assert_eq!(drive.turn(seen), Turn::Lending, "the first sight");
    let closed = seen + DRAIN_BOUND_US;
    assert_eq!(drive.turn(closed), Turn::Closing, "the range's bound");
    let left = closed + 2 * DRAIN_BOUND_US - 1;
    assert_eq!(
        drive.turn(left),
        Turn::Closing,
        "ahead of the sibling's end"
    );
    assert_eq!(slow.disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(drive.turn(left), Turn::Closing, "the disable starts");
    SCRIPT.with_borrow_mut(|script| script.registers.push_back((1, 1)));
    assert_eq!(
        drive.turn(left + 1),
        Turn::Closing,
        "the enable still reads set"
    );
    assert!(
        drive.ended_proof(0).is_none(),
        "no proof ahead of the disable's"
    );
    let proven = left + DRAIN_BOUND_US - 1;
    assert_eq!(drive.turn(proven), Turn::Stopped);
    let proof = drive.ended_proof(0).expect("the ended range's proof");
    dead.registration.device_stopped(proof).unwrap();
    let took = proven - seen;
    assert!(
        took <= PROOF_BOUND_US,
        "the drive's longest road: {took} us"
    );
    assert!(
        took < PATIENCE_US,
        "a proof {took} us behind the first sight reaches a body that waits {PATIENCE_US} us"
    );
}

#[test]
fn a_thread_that_never_gives_up_its_calls_keeps_the_process_with_no_disable_until_it_ends() {
    let mut drive = lender("stuck");
    let (mut failing, mut stuck) = (owner(&mut drive, 0), owner(&mut drive, 1));
    SCRIPT.with_borrow_mut(|script| script.status.push_back(WRITE_FAULT));
    assert_eq!(failing.submit(true, 0, 0), Ok(()));
    assert_eq!(failing.pick(4), [(0, WRITE_FAULT)]);
    stall();
    assert_eq!(stuck.submit(true, 0, 0), Ok(()));
    assert_eq!(failing.disk.quiesce(), QuiesceStatus::Failed(None));
    let closed = 5;
    assert_eq!(drive.turn(closed), Turn::Closing);
    assert_eq!(drive.turn(closed + DRAIN_BOUND_US - 1), Turn::Closing);
    assert_eq!(stuck.phase(), SeatPhase::Lent);
    assert_eq!(
        drive.turn(closed + DRAIN_BOUND_US),
        Turn::Closing,
        "the sibling's own bound"
    );
    assert_eq!(stuck.phase(), SeatPhase::Overdue);
    assert_eq!(drive.turn(closed + 2 * DRAIN_BOUND_US - 1), Turn::Closing);
    assert_eq!(drive.turn(closed + 2 * DRAIN_BOUND_US), Turn::Kept);
    assert_eq!(drive.turn(closed + 9 * DRAIN_BOUND_US), Turn::Kept);
    assert_eq!(
        controller_calls(),
        0,
        "no disable and no end with a seat that can call the native layer: {:?}",
        calls()
    );
    assert_eq!(
        stuck.disk.witness().accepted,
        1,
        "premise: its write is open"
    );
    drop(stuck);
    let at = closed + 9 * DRAIN_BOUND_US;
    let polls = count(Call::Poll);
    stopped_within(&mut drive, at);
    assert_eq!(
        count(Call::Poll),
        polls,
        "a closing drive polls no ended pair"
    );
    assert_eq!(failing.disk.quiesce(), QuiesceStatus::Stopped);
}

#[test]
fn a_disable_that_no_register_read_proves_within_its_bound_keeps_the_process() {
    let mut drive = lender("unproven");
    let mut only = owner(&mut drive, 0);
    SCRIPT.with_borrow_mut(|script| {
        script.status.push_back(WRITE_FAULT);
        script.registers.extend([(1, 1); 31]);
    });
    assert_eq!(only.submit(true, 0, 0), Ok(()));
    assert_eq!(only.pick(4), [(0, WRITE_FAULT)]);
    assert_eq!(only.disk.quiesce(), QuiesceStatus::Failed(None));
    assert_eq!(drive.turn(0), Turn::Closing, "the disable starts");
    for second in 1..30 {
        assert_eq!(
            drive.turn(second * 1_000_000),
            Turn::Closing,
            "the registers read enabled at {second} s"
        );
    }
    assert_eq!(drive.turn(DRAIN_BOUND_US), Turn::Kept);
    assert_eq!(
        only.disk.quiesce(),
        QuiesceStatus::Failed(None),
        "no proof reaches the seat"
    );
    assert_eq!(count(Call::Free), 0, "no pair is freed ahead of the proof");
    assert!(drive.detach(&Unregistered::scripted()).is_err());
}

#[test]
fn a_loop_that_stood_past_the_disable_s_bound_polls_on_until_the_drive_reads_disabled() {
    let mut drive = lender("stood");
    let mut only = owner(&mut drive, 0);
    SCRIPT.with_borrow_mut(|script| {
        script.status.push_back(WRITE_FAULT);
        script.registers.extend([(1, 1); 3]);
        script.registers.extend([(0, 1); 40]);
    });
    assert_eq!(only.submit(true, 0, 0), Ok(()));
    assert_eq!(only.pick(4), [(0, WRITE_FAULT)]);
    assert_eq!(only.disk.quiesce(), QuiesceStatus::Failed(None));
    assert_eq!(drive.turn(0), Turn::Closing, "the disable starts");
    let turns = |read: u64| DRAIN_BOUND_US + read * 200;
    for read in 1..=43 {
        assert_eq!(drive.turn(turns(read)), Turn::Closing, "reading {read}");
    }
    assert_eq!(drive.turn(turns(44)), Turn::Stopped);
}

/// What one owner sees of the drive: the library's failure flag behind a poll, a removal request, a submit
/// answered `-ENXIO`, and a posted abort or queue-deletion status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    FailureFlag,
    Removal,
    SubmitGone,
    Abort,
    QueueDeleted,
}

#[test]
fn each_cause_of_a_controller_s_loss_reaches_a_sibling_with_no_command_open_and_no_room() {
    loss_reaches(false);
}

#[test]
#[should_panic(expected = "the sibling reads the flag with no pick")]
fn negative_control_a_loss_that_one_range_keeps_to_itself_is_read() {
    loss_reaches(true);
}

/// `private` withdraws the controller's flag behind the cause, as a loss latched by one range alone.
///
/// The case runs over both picks, which expand one body: each pick below is the ordinary pick in the first pass
/// and the reaping pick in the second, whose answer counts the entries its polls took (one for the write whose
/// poll read the failure flag, one for the write ended with an abort status, none for a pick that made no poll).
fn loss_reaches(private: bool) {
    use Cause::{Abort, FailureFlag, QueueDeleted, Removal, SubmitGone};
    let passes = [false, true].into_iter().flat_map(|reaping| {
        [FailureFlag, Removal, SubmitGone, Abort, QueueDeleted].map(|cause| (reaping, cause))
    });
    for (reaping, cause) in passes {
        let mut drive = lender(&format!("loss-{cause:?}-{private}-{reaping}"));
        let (mut seeing, mut sibling) = (owner(&mut drive, 0), owner(&mut drive, 1));
        let word = sibling.disk.loss_word().unwrap();
        assert!(
            !sibling.disk.lost() && !word.is_lost(),
            "{cause:?}: premise"
        );
        match cause {
            FailureFlag => {
                assert_eq!(seeing.submit(true, 0, 0), Ok(()));
                SCRIPT.with_borrow_mut(|script| script.failed.push_back(true));
                assert_eq!(
                    seeing.picked(reaping, 4),
                    (reaping.then_some(1), vec![]),
                    "reaping {reaping}: a poll with the flag set certifies nothing"
                );
            }
            Removal => {
                SCRIPT.with_borrow_mut(|script| script.requested = true);
                for _ in 0..super::super::PICKS_PER_REMOVAL_READ {
                    assert_eq!(
                        seeing.picked(reaping, 1),
                        (reaping.then_some(0), vec![]),
                        "reaping {reaping}"
                    );
                }
            }
            SubmitGone => {
                SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
                assert_eq!(seeing.submit(true, 0, 0), Err(RefusalReason::DeviceGone));
            }
            Abort | QueueDeleted => {
                let status = if cause == Abort { ABORTED } else { SQ_DELETED };
                SCRIPT.with_borrow_mut(|script| script.status.push_back(status));
                assert_eq!(seeing.submit(true, 0, 0), Ok(()));
                assert_eq!(
                    seeing.picked(reaping, 4),
                    (reaping.then_some(1), vec![(0, status)]),
                    "reaping {reaping}"
                );
            }
        }
        assert!(seeing.disk.lost(), "{cause:?}");
        if private {
            drive.shared.lost.store(false, Ordering::Release);
        }
        assert!(
            sibling.disk.lost(),
            "{cause:?}: the sibling reads the flag with no pick"
        );
        assert!(
            word.is_lost(),
            "{cause:?}: the sibling's loss word reads the flag"
        );
        let from = calls().len();
        assert_eq!(
            sibling.picked(reaping, 0),
            (reaping.then_some(0), vec![]),
            "{cause:?}, reaping {reaping}"
        );
        assert_eq!(
            sibling.submit(true, 0, 0),
            Err(RefusalReason::DeviceGone),
            "{cause:?}, reaping {reaping}: a pick with no room latched the loss"
        );
        assert_eq!(
            sibling.disk.controller_event(),
            Some(ControllerEvent::Reset)
        );
        assert_eq!(drive.turn(0), Turn::Closing, "{cause:?}");
        let aborted = matches!(cause, Abort | QueueDeleted);
        let answers = match aborted {
            true => QuiesceStatus::Failed(None),
            false => QuiesceStatus::Pending,
        };
        for (stopping, answer) in [
            (&mut seeing, answers),
            (&mut sibling, QuiesceStatus::Pending),
        ] {
            assert_eq!(stopping.disk.quiesce(), answer, "{cause:?}");
            assert_eq!(stopping.phase(), SeatPhase::Quiet, "{cause:?}");
        }
        assert_eq!(
            calls().len(),
            from,
            "{cause:?}: a seat behind the flag makes no native call"
        );
        stopped_within(&mut drive, 0);
        for stopped in [&mut seeing, &mut sibling] {
            assert_eq!(stopped.disk.quiesce(), QuiesceStatus::Stopped, "{cause:?}");
        }
    }
}

#[test]
fn a_held_read_refused_for_want_of_a_request_ends_its_own_range_which_drains_and_is_lent_again() {
    let mut drive = lender("own-loss");
    let (mut refused, mut sibling) = (owner(&mut drive, 0), owner(&mut drive, 1));
    assert_eq!(refused.submit(false, 0, 0), Ok(()));
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENOMEM));
    assert!(refused.pick(4).is_empty());
    assert!(refused.disk.lost(), "the range's own loss");
    assert_eq!(
        refused.disk.witness().accepted,
        1,
        "the refused read keeps its record"
    );
    assert!(!sibling.disk.lost(), "a private fault ends one range");
    assert!(!sibling.disk.loss_word().unwrap().is_lost());
    assert_eq!(sibling.submit(true, 0, 0), Ok(()));
    assert_eq!(sibling.pick(4), [(0, 0)]);
    assert_eq!(drive.turn(0), Turn::Lending);
    assert_eq!(
        refused.disk.quiesce(),
        QuiesceStatus::Stopped,
        "a read the library refused never reached it and counts as ended"
    );
    assert_eq!(drive.turn(1), Turn::Lending);
    let mut next = owner(&mut drive, 0);
    assert_eq!(next.submit(true, 0, 0), Ok(()));
    assert_eq!(next.pick(4), [(0, 0)]);
    assert_eq!(controller_calls(), 0);
}

#[test]
fn a_lent_range_asks_no_page_of_the_controller_its_holder_keeps() {
    let (disk, entry) = held("scripted:lent-pages", 4);
    assert!(disk.statistics_handle().is_some());
    let drive = over(disk, CONFIG, &entry, 2);
    let mut drive = drive.map_err(|(refusal, _)| refusal).unwrap();
    let mut lent = owner(&mut drive, 0);
    assert!(lent.disk.statistics_handle().is_none());
    lent.disk.service();
    assert!(!lent.disk.service_waits());
    let pages = [Call::LogPage, Call::ChangedList, Call::Admin];
    assert!(!calls().iter().any(|call| pages.contains(call)));
}

#[test]
fn a_drive_whose_configuration_names_no_report_threshold_registers_no_timeout_callback() {
    let (disk, entry) = held("unreported", 4);
    let config = SpdkConfig {
        timeout_io_us: None,
        ..CONFIG
    };
    let drive = over(disk, config, &entry, 2);
    let drive = drive.map_err(|(refusal, _)| refusal).unwrap();
    assert_eq!(drive.ranges.len(), 2);
    assert_eq!(count(Call::RegisterTimeout), 0);
}

#[test]
fn a_timeout_is_reported_to_the_cell_of_the_range_that_owns_its_pair_and_else_to_the_holder() {
    let mut drive = lender("timeouts");
    let (callback, arg) = SCRIPT.with_borrow(|script| script.timeout).unwrap();
    let callback = callback.expect("the drive registers a callback");
    let reports = |drive: &mut Lender| {
        let ranges = [0, 1].map(|range| {
            // SAFETY: no native call is in progress and nothing is lent.
            let staging = unsafe { drive.ranges[range].slots.staging() };
            (staging.timeouts, staging.last_timeout)
        });
        (ranges, drive.disk.timeouts())
    };
    let pair = drive.disk.pairs[2];
    // SAFETY: `arg` is the table the drive registered, and the cells it names are alive.
    unsafe { callback(arg, drive.disk.ctrlr.as_ptr(), pair.as_ptr(), 7) };
    let of_range_1 = (1, Some((pair.as_ptr().addr(), 7)));
    assert_eq!(reports(&mut drive), ([(0, None), of_range_1], (0, None)));
    let admin = std::ptr::without_provenance_mut(0x9000);
    // SAFETY: as above; the callback reads the queue's address alone.
    unsafe { callback(arg, drive.disk.ctrlr.as_ptr(), admin, 9) };
    let of_holder = (1, Some((0x9000, 9)));
    assert_eq!(reports(&mut drive), ([(0, None), of_range_1], of_holder));
}

#[test]
fn a_write_of_one_range_lands_in_that_range_alone_on_the_medium_two_ranges_share() {
    let mut drive = lender("medium");
    SCRIPT.with_borrow_mut(|script| script.medium = true);
    let (mut low, mut high) = (owner(&mut drive, 0), owner(&mut drive, 1));
    let units = SLICE / PAGE as u64;
    low.pages[..PAGE].fill(0xa0);
    high.pages[..PAGE].fill(0xb1);
    assert_eq!(
        low.submit(true, 0, units - 1),
        Ok(()),
        "the last unit of the low range"
    );
    assert_eq!(
        high.submit(true, 0, 0),
        Ok(()),
        "the first unit of the high range"
    );
    assert_eq!((low.pick(4), high.pick(4)), (vec![(0, 0)], vec![(0, 0)]));
    let sectors = PAGE as u64 / 512;
    let landed: Vec<u64> = SCRIPT.with_borrow(|script| {
        (script.submits.iter().skip(HEAD_READS))
            .map(|submitted| submitted.lba / sectors)
            .collect()
    });
    assert_eq!(
        landed,
        [units - 1, units],
        "each write lands at its range's base plus its unit"
    );
    assert_eq!(
        high.submit(true, 1, units),
        Err(RefusalReason::InvalidRange),
        "a unit past the range's length reaches no pair"
    );
    stall();
    high.pages[PAGE..2 * PAGE].fill(0xb2);
    assert_eq!(
        high.submit(true, 1, 0),
        Ok(()),
        "a write open at the thread's end"
    );
    let Owner { disk, pages, .. } = high;
    drop(disk);
    finish();
    assert_eq!(drive.turn(0), Turn::Lending);
    let mut next = owner(&mut drive, 1);
    for (reader, unit, byte) in [(&mut low, units - 1, 0xa0), (&mut next, 0, 0xb2)] {
        assert_eq!(reader.submit(false, 2, unit), Ok(()));
        assert_eq!(reader.pick(4), [(2, 0)]);
        let read = &reader.pages[2 * PAGE..3 * PAGE];
        assert!(
            read.iter().all(|&got| got == byte),
            "unit {unit} holds {byte:#x}"
        );
    }
    assert_eq!(low.submit(false, 3, 0), Ok(()));
    assert_eq!(low.pick(4), [(3, 0)]);
    assert!(low.pages[3 * PAGE..4 * PAGE].iter().all(|&got| got == 0));
    drop(pages);
}

#[test]
fn a_lent_driver_takes_a_record_of_its_range_s_name_on_this_instance_alone() {
    let setup = crate::bind::authority_tests::Setup::new();
    let sample = crate::failover::assignment_tests::record();
    let renamed = |volume: &str, instance: &str| {
        let binding = Binding {
            instance: instance.to_owned(),
            volume: volume.to_owned(),
            ..sample.binding().clone()
        };
        LocalRecord::fresh(binding, sample.pair().key, || Some([7; 16])).unwrap()
    };
    let instance = sample.binding().instance.clone();
    let record = renamed(NAMES[0], &instance);
    let (disk, entry) = held("lent", 4);
    let drive = over(disk, CONFIG, &entry, 2);
    let mut drive = drive.map_err(|(refusal, _)| refusal).unwrap();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let binding = Err(SpdkAttachError::Authority(AdmissionError::Binding));
    for other in [
        renamed(NAMES[1], &instance),
        renamed(DRIVE, &instance),
        renamed(NAMES[0], "i-0f0f0f0f0f0f0f0f0"),
    ] {
        let seat = drive.lend(0).unwrap();
        let places = (setup.host(), &setup.lock);
        let refused =
            SpdkDisk::<'_, Scripted, Lent>::lent(seat, places, &mut registration, other).map(drop);
        assert_eq!(refused, binding);
        assert_eq!(registration.devices(), 0, "a refusal takes no lease");
        assert_eq!(
            drive.turn(0),
            Turn::Lending,
            "the dropped seat's range is freed"
        );
    }
    let seat = drive.lend(0).unwrap();
    let pair = record.pair();
    let mut disk = SpdkDisk::<'_, Scripted, Lent>::lent(
        seat,
        (setup.host(), &setup.lock),
        &mut registration,
        record,
    )
    .unwrap();
    assert_eq!((disk.own(), disk.medium_withheld()), (pair, true));
    assert_eq!(registration.devices(), 1);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
}

/// A connect that built its witness for any admitted entry passes the first refusal here.
#[test]
fn a_lent_range_connects_under_its_own_entry_and_its_owner_s_stored_record_alone() {
    let mut setup = crate::bind::authority_tests::Setup::new();
    let sample = crate::failover::assignment_tests::record();
    let binding = Binding {
        volume: NAMES[0].to_owned(),
        ..sample.binding().clone()
    };
    let record = LocalRecord::fresh(binding, sample.pair().key, || Some([7; 16])).unwrap();
    let _ = std::fs::remove_file(setup.state.join("authority"));
    let (disk, entry) = held("lent-connect", 4);
    let drive = over(disk, CONFIG, &entry, 2);
    let mut drive = drive.map_err(|(refusal, _)| refusal).unwrap();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let own = drive.lend(0).unwrap().entry().clone();
    assert_eq!(drive.turn(0), Turn::Lending);
    let other = NvmeBinding {
        volume: NAMES[1].to_owned(),
        ..own.clone()
    };
    let refused = [
        (&other, AdmissionError::Binding),
        (&own, AdmissionError::Record),
    ];
    for (admitted, why) in refused {
        let seat = drive.lend(0).unwrap();
        let connected = connect_range(setup.host(), &setup.lock, &mut registration, admitted, seat);
        let refusal = match connected.map(drop) {
            Err(ConnectError::Attach(refusal)) => Err(refusal),
            Err(_) => panic!("{why:?}: a driver came of the refusal"),
            Ok(()) => Ok(()),
        };
        assert_eq!(refusal, Err(SpdkAttachError::Authority(why)));
        assert_eq!(registration.devices(), 0, "a refusal takes no lease");
        assert_eq!(drive.turn(0), Turn::Lending, "the seat's range is freed");
    }
    setup.lock.persist_local(&record).unwrap();
    SCRIPT.with_borrow_mut(|script| script.registers.push_back((1, 1)));
    let seat = drive.lend(0).unwrap();
    let connected = connect_range(setup.host(), &setup.lock, &mut registration, &own, seat);
    let Ok((mut disk, pair, _)) = connected else {
        panic!("the range connects under its own entry");
    };
    assert_eq!((pair, disk.medium_withheld()), (record.pair(), true));
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    let stopped = registration.device_stopped(disk.stop_proof().unwrap());
    stopped.unwrap();
}

#[test]
fn the_device_lock_stays_with_the_holder_past_a_lent_driver_s_drop_and_goes_back_at_the_detach() {
    let mut drive = lender("lock");
    let dir = LOCKS.take();
    let again = || {
        let taken = DeviceLock::acquire(&dir, BDF);
        taken.map(drop).map_err(|error| error.kind())
    };
    let held = Err(std::io::ErrorKind::WouldBlock);
    assert_eq!(again(), held, "premise: the holder's driver holds the lock");
    for tenure in 0..2 {
        let lent = owner(&mut drive, 0);
        assert_eq!(again(), held, "tenure {tenure}: lent");
        drop(lent);
        assert_eq!(again(), held, "tenure {tenure}: the holder keeps the lock");
        assert_eq!(drive.turn(tenure), Turn::Lending);
    }
    drive.shared.lost.store(true, Ordering::Release);
    stopped_within(&mut drive, 2);
    assert_eq!(again(), held, "a stopped drive is still attached");
    assert!(drive.detach(&Unregistered::scripted()).is_ok());
    let freed = crate::bind::fixture::device_acquired_once_free(&dir, BDF);
    assert_eq!(
        freed.map(drop).map_err(|error| error.kind()),
        Ok(()),
        "no lent share outlives the holder's detach"
    );
}

#[test]
fn a_stopped_driver_that_outlives_its_range_s_next_lend_moves_neither_the_cell_nor_the_phase() {
    let mut drive = lender("outlived");
    let mut old = owner(&mut drive, 0);
    assert_eq!(old.submit(true, 0, 0), Ok(()));
    assert_eq!(old.disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(drive.turn(0), Turn::Lending);
    let mut next = owner(&mut drive, 0);
    stall();
    assert_eq!(next.submit(true, 0, 0), Ok(()));
    assert_eq!(
        next.submit(false, 1, 1),
        Ok(()),
        "a read held in the range's cell"
    );
    let from = calls().len();
    assert!(old.pick(4).is_empty());
    assert_eq!(old.disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(
        old.disk.witness().accepted,
        0,
        "the stopped driver reads a cell of its own"
    );
    assert_eq!(next.disk.witness().accepted, 2);
    // SAFETY: no native call is in progress, and this thread alone uses the range's cell.
    let held = unsafe { drive.ranges[0].slots.staging() }.held.len();
    assert_eq!(held, 1, "the next tenure's held read stays in its cell");
    drop(old);
    assert_eq!(
        next.phase(),
        SeatPhase::Lent,
        "the drop of an earlier tenure's driver ends no later tenure"
    );
    assert_eq!(drive.turn(1), Turn::Lending);
    assert_eq!(
        calls().len(),
        from,
        "nobody polls the pairs of the serving tenure"
    );
    finish();
    let mut picked = next.pick(4);
    picked.extend(next.pick(4));
    picked.sort_unstable();
    assert_eq!(picked, [(0, 0), (1, 0)]);
}

#[test]
fn an_owner_s_end_returns_its_arena_on_the_proof_of_its_own_tenure_beside_a_serving_sibling() {
    let mut drive = lender("own-proof");
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut sibling = owner(&mut drive, 1);
    for tenure in 1..=2 {
        let (mut ending, mut pages) = seated(&mut drive, 0, &mut registration);
        stall();
        assert_eq!(submit(&mut ending, &mut pages, true, 0, 0), Ok(()));
        assert_eq!(sibling.submit(true, tenure, tenure), Ok(()));
        assert_eq!(ending.quiesce(), QuiesceStatus::Pending);
        assert!(
            ending.stop_proof().is_none(),
            "tenure {tenure}: no proof with a write open"
        );
        finish();
        assert_eq!(ending.quiesce(), QuiesceStatus::Stopped);
        let proof = ending.stop_proof().unwrap();
        assert_eq!(proof.tenure(), Some(RangeTenure { range: 0, tenure }));
        registration.device_stopped(proof).unwrap();
        assert_eq!(drive.turn(tenure), Turn::Lending);
        assert_eq!(sibling.pick(4), [(tenure, 0)], "the sibling serves on");
    }
    registration_tests::undone(registration);
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
    assert_eq!(controller_calls(), 0, "the drive stays attached");
    assert_eq!(sibling.submit(false, 3, 3), Ok(()));
    assert_eq!(drive.turn(3), Turn::Lending);
}

#[test]
fn the_holder_names_an_ended_range_s_proof_for_the_tenure_that_left_the_lease() {
    for later in [false, true] {
        let mut drive = lender(&format!("left-lease-{later}"));
        let mut ended = owner(&mut drive, 0);
        stall();
        assert_eq!(ended.submit(true, 0, 0), Ok(()));
        let Owner {
            disk,
            pages,
            registration,
        } = ended;
        drop(disk);
        finish();
        assert_eq!(drive.turn(0), Turn::Lending);
        if later {
            let mut next = owner(&mut drive, 0);
            assert_eq!(next.disk.quiesce(), QuiesceStatus::Stopped);
            let own = next.disk.stop_proof().unwrap();
            next.registration.device_stopped(own).unwrap();
            assert_eq!(drive.turn(1), Turn::Lending);
        }
        let proof = drive.ended_proof(0).unwrap();
        let left = RangeTenure {
            range: 0,
            tenure: 1,
        };
        assert_eq!(proof.tenure(), Some(left), "later {later}");
        registration.device_stopped(proof).unwrap();
        assert_eq!(
            registration.devices(),
            0,
            "later {later}: the lease of tenure 1 returns as the proof of tenure 1"
        );
        drop(pages);
    }
}

/// A quiet owner on a thread of its own. The scripted layer keeps its script on the thread that built the
/// drive, and the case moves the driver only behind its last native call.
struct Away(Owner);

// SAFETY: the driver's type keeps it on one thread for its queue pairs' sake. From `Quiet` on it calls the
// native layer no more, and the case moves it once, behind that phase.
unsafe impl Send for Away {}

#[test]
fn a_quiet_driver_s_calls_on_its_own_thread_leave_its_range_s_cell_to_the_holder_s_disable() {
    use super::super::super::disk_tests::pause;
    let mut drive = lender("quiet-cell");
    let mut quiet = owner(&mut drive, 0);
    for token in 0..3 {
        assert_eq!(quiet.submit(true, token, token), Ok(()));
    }
    SCRIPT.with_borrow_mut(|script| {
        script.fanout = true;
        script.finished.push_back(2);
    });
    stall();
    assert_eq!(
        quiet.pick(1),
        [(0, 0)],
        "premise: an aborted terminal waits certified in the range's cell for room"
    );
    assert_eq!(quiet.disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(
        quiet.phase(),
        SeatPhase::Quiet,
        "premise: the loss ended the driver's calls with a write open"
    );
    assert_eq!(drive.turn(0), Turn::Closing, "the disable starts");
    let (pause, paused) = pause();
    Scripted::entering(Call::Free, paused);
    let away = Away(quiet);
    let (inside, mut away) = std::thread::scope(|scope| {
        let owner = scope.spawn(move || {
            let mut away = away;
            pause.entered();
            let inside = (away.0.pick(4), away.0.disk.quiesce());
            pause.resume();
            let bound = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while away.0.disk.quiesce() != QuiesceStatus::Stopped {
                assert!(
                    std::time::Instant::now() < bound,
                    "the holder's proof reaches the owner's thread"
                );
                std::thread::yield_now();
            }
            (inside, away)
        });
        stopped_within(&mut drive, 0);
        owner.join().unwrap()
    });
    assert_eq!(
        inside,
        (Vec::new(), QuiesceStatus::Pending),
        "inside the holder's free of the pairs the quiet driver reads nothing of the range's cell"
    );
    assert!(away.0.disk.stop_proof().is_some());
    // SAFETY: the drive stopped, so no native call is in progress, and the range's driver left the cell.
    let staging = unsafe { drive.ranges[0].slots.staging() };
    assert_eq!(
        (staging.accepted(), staging.staged(), staging.certified()),
        (2, 2, 1),
        "the cell holds the terminal the driver left and the one the holder's free staged"
    );
}

const BOOT: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";

#[test]
fn a_drive_whose_owners_all_stopped_well_is_closed_and_its_detach_hands_back_the_boot_s_mark() {
    use crate::bind::BootMarkRefusal;
    let setup = crate::bind::authority_tests::Setup::new();
    let laid = setup.lock.lay_boot_mark(BOOT).unwrap();
    let mut drive = lender("close").marked(laid);
    let mut owners = [owner(&mut drive, 0), owner(&mut drive, 1)];
    for stopping in &mut owners {
        assert_eq!(stopping.submit(true, 0, 0), Ok(()));
        assert_eq!(stopping.pick(4), [(0, 0)]);
        assert_eq!(stopping.disk.quiesce(), QuiesceStatus::Stopped);
        let proof = stopping.disk.stop_proof().unwrap();
        stopping.registration.device_stopped(proof).unwrap();
    }
    assert_eq!(drive.turn(0), Turn::Lending);
    assert_eq!(
        (drive.turn(1), controller_calls()),
        (Turn::Lending, 0),
        "a drive whose ranges are all free stays enabled until it is closed"
    );
    drive.close(2);
    assert_eq!(
        drive.lend(0).err(),
        Some(LendRefusal::Closed),
        "a closed drive lends nothing"
    );
    stopped_within(&mut drive, 2);
    assert_eq!(count(Call::Free), 4, "the close frees every pair");
    assert!(
        owners.iter().all(|stopped| !stopped.disk.lost()),
        "a planned close is no loss"
    );
    assert!(
        matches!(setup.lock.lay_boot_mark(BOOT), Err(BootMarkRefusal::Taken)),
        "premise: the boot's mark stands until the detach hands it back"
    );
    let mark = drive.detach(&Unregistered::scripted()).ok().flatten();
    let mark = mark.expect("the detach of a closed drive hands back the mark");
    setup.lock.lift_boot_mark(mark).unwrap();
    assert!(
        owners.iter().all(|stopped| !stopped.disk.lost()),
        "a drive that is dropped behind its proven stop tells no loss"
    );
    let next = setup.lock.lay_boot_mark(BOOT);
    assert!(
        next.is_ok(),
        "the next start of the same boot lays its mark"
    );
}

#[test]
fn a_drive_dropped_ahead_of_its_proven_stop_tells_every_owner_the_controller_s_loss() {
    let mut drive = lender("holder-end");
    let (mut first, mut second) = (owner(&mut drive, 0), owner(&mut drive, 1));
    let word = second.disk.loss_word().unwrap();
    assert_eq!(first.submit(true, 0, 0), Ok(()));
    assert!(
        !first.disk.lost() && !second.disk.lost() && !word.is_lost(),
        "premise"
    );
    drop(drive);
    assert!(
        first.disk.lost() && second.disk.lost() && word.is_lost(),
        "each owner reads the loss with no pick"
    );
    for owner in [&mut first, &mut second] {
        assert!(owner.pick(0).is_empty());
        assert_eq!(
            owner.submit(true, 1, 1),
            Err(RefusalReason::DeviceGone),
            "an owner's next pick ends its tenure"
        );
    }
}

#[test]
fn the_loop_lends_each_range_once_and_returns_behind_the_controller_s_proven_stop() {
    use std::cell::Cell;
    use std::sync::atomic::AtomicUsize;

    use crate::host::owners::{Ending, Over, Owned, Owners, Start, run};
    use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms};
    use crate::host::time_namespace::Source;

    let drive = lender("loop");
    let clock = Cell::new(0_u64);
    let (began, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
    let words = [AtomicBool::new(false), AtomicBool::new(false)];
    let cells = [0, 1].map(|_| crate::host::link::StatusCell::default());
    let ranges = [0, 1].map(|owner| Owned {
        stop: &words[owner],
        cell: &cells[owner],
    });
    let body = |start: Start<'_, Seat<Scripted>, ()>| {
        start.pulse.seated();
        began.fetch_add(1, Ordering::AcqRel);
        while !start.stop.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        drop(start.seat);
        Ending {
            label: None,
            planned: true,
            unpublished: None,
            entry: None,
            last: false,
            held: false,
            lost: false,
            done: false,
        }
    };
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 42_000_000,
        start_us: 10_000_000,
        tries: PUBLISH_TRIES,
    };
    let mut now_us = || {
        clock.set(clock.get() + 100_000);
        clock.get()
    };
    let mut park = || {
        stop.store(began.load(Ordering::Acquire) == 2, Ordering::Release);
        std::thread::yield_now();
    };
    let owners = Owners {
        holder: drive,
        ranges: &ranges,
        policy: Policy::new(terms, None).unwrap(),
        ended: None,
        time: &Source::INITIAL,
        stop: &stop,
        now_us: &mut now_us,
        park: &mut park,
    };
    let ran = run(owners, &body).unwrap();
    let (over, mut drive) = (ran.over, ran.holder);
    assert_eq!(over, Over::Requested);
    assert_eq!(began.load(Ordering::Acquire), 2, "each range is lent once");
    assert_eq!(count(Call::Free), 4, "the stop frees every pair");
    assert_eq!(drive.turn(clock.get()), Turn::Stopped);
    assert!(drive.detach(&Unregistered::scripted()).is_ok());
}

/// Returns each proof to the registration it names and answers how many came.
fn returned(
    drive: &mut Lender,
    range: usize,
    registrations: &mut [&mut ArenaRegistration<'static>],
) -> usize {
    let mut proofs = 0;
    while let Some(proof) = drive.ended_proof(range) {
        let named = proof.device().registration();
        let own = registrations.iter_mut().find(|own| own.id() == named);
        let own = own.expect("a proof names the registration that leased its driver");
        own.device_stopped(proof).unwrap();
        proofs += 1;
    }
    proofs
}

#[test]
fn each_dropped_tenure_s_lease_comes_back_as_a_proof_where_the_next_tenure_is_lent_ahead_of_it() {
    let mut drive = lender("two-drops");
    let (first, sibling) = (owner(&mut drive, 0), owner(&mut drive, 1));
    let first_registration = first.registration;
    drop(first.disk);
    assert_eq!(drive.turn(0), Turn::Lending);
    let second = owner(&mut drive, 0);
    let second_registration = second.registration;
    drop(second.disk);
    assert_eq!(drive.turn(1), Turn::Lending);
    assert_eq!(
        drive.shared.phase(0),
        SeatPhase::Free,
        "premise: the holder drained both tenures"
    );
    let proofs = returned(
        &mut drive,
        0,
        &mut [&mut *first_registration, &mut *second_registration],
    );
    assert_eq!(
        (
            proofs,
            first_registration.devices(),
            second_registration.devices()
        ),
        (2, 0, 0),
        "each dropped driver's lease returns to its own registration"
    );
    assert_eq!(sibling.phase(), SeatPhase::Lent);
    assert_eq!(controller_calls(), 0, "{:?}", calls());
}

#[test]
fn a_stopped_driver_dropped_beside_its_range_s_next_tenure_gives_its_proof_while_that_tenure_serves()
 {
    let mut drive = lender("dropped-beside");
    let mut old = owner(&mut drive, 0);
    assert_eq!(old.submit(true, 0, 0), Ok(()));
    assert_eq!(old.disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(drive.turn(0), Turn::Lending);
    let mut next = owner(&mut drive, 0);
    assert_eq!(next.submit(true, 0, 0), Ok(()));
    let old_registration = old.registration;
    drop(old.disk);
    assert_eq!(next.phase(), SeatPhase::Lent);
    let proofs = returned(&mut drive, 0, &mut [&mut *old_registration]);
    assert_eq!(
        (proofs, old_registration.devices()),
        (1, 0),
        "the drained tenure's proof waits for no later tenure's end"
    );
    assert_eq!(next.registration.devices(), 1);
    assert_eq!(next.pick(4), [(0, 0)], "the next tenure serves on");
    assert!(
        drive.ended_proof(0).is_none(),
        "the serving tenure's lease stays with its driver"
    );
}

#[test]
fn a_callback_of_another_pair_inside_a_stop_s_poll_certifies_nothing_and_closes_the_drive() {
    for dropped in [false, true] {
        let mut drive = evenly(lender(&format!("crossed-{dropped}")));
        let mut stopping = owner(&mut drive, 0);
        let from = calls().len();
        stall();
        assert_eq!(stopping.submit(true, 0, 0), Ok(()));
        assert_eq!(stopping.submit(false, 1, 5), Ok(()));
        assert!(stopping.pick(4).is_empty());
        assert_eq!(
            pairs_of(Call::Submit, from),
            [0, 1],
            "premise: the write is out on the first pair and the read on the second"
        );
        SCRIPT.with_borrow_mut(|script| {
            script.finished.clear();
            script
                .queued
                .retain(|&submission| submission != HEAD_READS + 1);
            script.replay.push_back((HEAD_READS + 1, Some(0)));
        });
        let from = calls().len();
        let Owner {
            mut disk, pages, ..
        } = stopping;
        match dropped {
            false => {
                assert_eq!(
                    disk.quiesce(),
                    QuiesceStatus::Pending,
                    "the stop certifies no callback of another pair"
                );
                assert!(disk.stop_proof().is_none());
            }
            true => drop(disk),
        }
        assert_eq!(drive.turn(0), Turn::Closing, "dropped {dropped}");
        assert_eq!(
            pairs_of(Call::Poll, from),
            [0],
            "dropped {dropped}: the first pair's poll ran both callbacks"
        );
        assert_eq!(
            drive.shared.phase(0),
            SeatPhase::Quiet,
            "dropped {dropped}: the range is not free"
        );
        assert!(
            drive.ended_proof(0).is_none(),
            "dropped {dropped}: no proof ahead of the controller's disable"
        );
        assert_eq!(
            drive.lend(0).err(),
            Some(LendRefusal::Closed),
            "dropped {dropped}"
        );
        drop(pages);
    }
}

#[test]
fn a_pick_reads_as_not_drained_while_either_pair_s_poll_has_spent_its_budget() {
    for (writes, reads) in [(5, 2), (2, 5)] {
        for stalled in [1, 2] {
            let mut drive = evenly(lender(&format!("spent-{writes}-{stalled}")));
            let mut owner = owner(&mut drive, 0);
            let from = calls().len();
            stall();
            for token in 0..writes {
                assert_eq!(owner.submit(true, token, 2 * token), Ok(()));
            }
            for token in writes..writes + reads {
                assert_eq!(owner.submit(false, token, 64 + token), Ok(()));
            }
            for _ in 0..stalled {
                assert!(owner.pick(8).is_empty());
            }
            let sent = pairs_of(Call::Submit, from);
            let on = |pair| sent.iter().filter(|&&sent| sent == pair).count() as u64;
            assert_eq!(
                [on(0), on(1)],
                [writes, reads],
                "premise: the writes are out on the first pair and the reads on the second"
            );
            let order = [stalled % 2, 1 - stalled % 2];
            let takes = order.map(|pair| [writes, reads][pair].min(4));
            let from = calls().len();
            let polls = SCRIPT.with_borrow_mut(|script| {
                script.finished = takes.map(|takes| takes as usize).into();
                script.poll_returns.len()
            });
            let first = owner.pick(8);
            let read = owner.disk.drained();
            let took = SCRIPT.with_borrow(|script| script.poll_returns[polls..].to_vec());
            let case = format!(
                "{writes} writes, {reads} reads, pair {} polled first",
                order[0]
            );
            assert_eq!(
                (pairs_of(Call::Poll, from), took, first.len()),
                (order.to_vec(), takes.map(|takes| takes as i32).to_vec(), 6),
                "{case}: premise: one poll takes its budget of four, and the other takes two of the room left"
            );
            assert!(!read, "{case}: a completion is still posted");
            let last = owner.pick(8);
            assert_eq!(
                (last.len(), owner.disk.drained()),
                (1, true),
                "{case}: the next pick takes the completion that was left"
            );
        }
    }
}

#[test]
fn a_callback_of_a_sibling_s_command_inside_a_stop_s_poll_certifies_nothing_for_the_sibling() {
    for dropped in [false, true] {
        let mut drive = lender(&format!("crossed-sibling-{dropped}"));
        let (mut stopping, mut sibling) = (owner(&mut drive, 0), owner(&mut drive, 1));
        let from = calls().len();
        stall();
        assert_eq!(stopping.submit(true, 0, 0), Ok(()));
        assert_eq!(sibling.submit(true, 1, 5), Ok(()));
        assert_eq!(sibling.submit(true, 2, 6), Ok(()));
        assert_eq!(
            pairs_of(Call::Submit, from),
            [0, 3, 3],
            "premise: each command is out on the first pair of its own range"
        );
        SCRIPT.with_borrow_mut(|script| {
            script.finished.clear();
            script
                .queued
                .retain(|&submission| submission != HEAD_READS + 1);
            script.replay.push_back((HEAD_READS + 1, Some(0)));
        });
        let from = calls().len();
        let Owner {
            mut disk, pages, ..
        } = stopping;
        match dropped {
            false => assert_eq!(
                disk.quiesce(),
                QuiesceStatus::Stopped,
                "the stop certifies its own write"
            ),
            true => {
                drop(disk);
                assert_eq!(drive.turn(0), Turn::Lending);
            }
        }
        assert_eq!(
            pairs_of(Call::Poll, from),
            [0],
            "dropped {dropped}: the stop's poll ran both callbacks"
        );
        assert!(
            sibling.pick(4).is_empty(),
            "dropped {dropped}: no terminal comes from a callback that no poll of its own pair ran"
        );
        assert!(
            sibling.disk.lost(),
            "dropped {dropped}: the sibling reads the callback as the controller's loss"
        );
        assert_eq!(drive.turn(1), Turn::Closing, "dropped {dropped}");
        drop(pages);
    }
}

#[test]
fn a_driver_refuses_a_submit_behind_its_sibling_s_loss_with_no_pick_between() {
    for first in ["submit", "list-write", "long-write"] {
        let mut drive = lender(&format!("loss-ahead-of-a-{first}"));
        let (mut seeing, mut sibling) = (owner(&mut drive, 0), owner(&mut drive, 1));
        SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
        assert_eq!(seeing.submit(true, 0, 0), Err(RefusalReason::DeviceGone));
        assert!(
            sibling.disk.lost(),
            "premise: the sibling reads the flag with no pick"
        );
        let from = calls().len();
        let ahead = match first {
            "list-write" => sibling.submit_list(2, 2),
            "long-write" => sibling.submit_long(2),
            _ => sibling.submit(true, 2, 2),
        };
        assert_eq!(
            ahead,
            Err(RefusalReason::DeviceGone),
            "a driver that reads lost takes no {first} as its first command"
        );
        for (write, token) in [(true, 0), (false, 1)] {
            assert_eq!(
                sibling.submit(write, token, token),
                Err(RefusalReason::DeviceGone),
                "a driver that reads lost takes no command: write {write}"
            );
        }
        assert_eq!(calls().len(), from, "a refused submit makes no native call");
        assert_eq!(
            sibling.disk.controller_event(),
            Some(ControllerEvent::Reset)
        );
        assert_eq!(sibling.disk.witness().accepted, 0);
        assert_eq!(drive.turn(0), Turn::Closing);
    }
}

/// A read waits in the driver for the turn's ring, and a write stands in its pair's queue unrung.
#[test]
fn a_ring_behind_a_sibling_s_loss_with_no_pick_between_sends_nothing() {
    for (write, lost) in [(false, false), (true, false), (false, true), (true, true)] {
        let told = format!("write {write}, lost {lost}");
        let mut drive = lender(&format!("loss-ahead-of-a-ring-{write}-{lost}"));
        let (mut seeing, mut sibling) = (owner(&mut drive, 0), owner(&mut drive, 1));
        assert_eq!(sibling.submit(write, 0, 0), Ok(()), "{told}");
        if lost {
            SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
            assert_eq!(seeing.submit(true, 0, 0), Err(RefusalReason::DeviceGone));
        }
        let from = calls().len();
        assert_eq!(sibling.disk.ring(), u32::from(!lost), "{told}");
        assert_eq!(
            calls().len() > from,
            !lost,
            "{told}: {:?}",
            &calls()[from..]
        );
        let event = lost.then_some(ControllerEvent::Reset);
        assert_eq!(sibling.disk.controller_event(), event, "{told}");
        let turned = if lost { Turn::Closing } else { Turn::Lending };
        assert_eq!(drive.turn(0), turned, "{told}");
    }
}

/// A drive of two ranges whose holder read the scripted medium that `seed` left, which the script models.
fn read_drive(case: &str, seed: impl FnOnce()) -> Lender {
    let (disk, entry) = held(case, 4);
    SCRIPT.with_borrow_mut(|script| script.medium = true);
    seed();
    let drive = taken(disk, CONFIG, &entry, 2);
    sectored(drive.map_err(|(refusal, _)| refusal).unwrap())
}

/// Writes a root of `format` into root slot `slot` of the first range through `owner`'s driver.
fn formats(owner: &mut Owner, format: FormatId, slot: Slot) {
    let block = root_of_unit(PAGE as u32, format, 1, slot);
    owner.pages[..PAGE].copy_from_slice(&block);
    assert_eq!(owner.submit(true, 0, slot.block()), Ok(()));
    assert_eq!(owner.pick(4), [(0, 0)]);
}

fn writes() -> usize {
    SCRIPT.with_borrow(|script| script.submits.iter().filter(|sent| sent.write).count())
}

/// What the start of a range above the first ends with over a root area of arbitrary bytes, under the head
/// that its inputs state for `slots` and the first range's label, and the count of its writes.
fn started(
    slots: HeadSlots,
    first: Option<LabelState>,
    label: Labeled,
) -> (Option<Head>, MetadataOutcome, usize) {
    let head = stated(slots, FORMAT, first);
    let store = arbitrary_root_area();
    let before = store.borrow().clone();
    let (outcome, written) = opened_under(&store, label, head);
    assert!(
        *store.borrow() == before,
        "the range's media stay as they were"
    );
    (head, outcome, written)
}

#[test]
fn a_blank_drive_lends_its_later_range_behind_the_first_range_s_report_and_never_under_its_zeros() {
    let mut drive = read_drive("blank", || {});
    assert_eq!(
        drive.head(),
        HeadSlots::Zeros,
        "the holder read two blank slots"
    );
    let from = calls().len();
    let refused = Some(LendRefusal::Head);
    assert_eq!(
        drive.lend(1).err(),
        refused,
        "ahead of the first range's start"
    );
    let mut first = owner(&mut drive, 0);
    assert_eq!(drive.lend(1).err(), refused, "while the first range starts");
    assert_eq!(calls().len(), from, "a refused lend makes no native call");
    formats(&mut first, FORMAT, Slot::A);
    assert_eq!(
        (drive.head(), drive.lend(1).err()),
        (HeadSlots::Zeros, refused),
        "one slot written and no report: the holder keeps what it read"
    );
    formats(&mut first, FORMAT, Slot::B);
    assert_eq!(
        drive.lend(1).err(),
        refused,
        "both slots written, no report"
    );
    assert!(first.disk.head_formatted(FORMAT), "the first range reports");
    let reported = HeadSlots::Roots(FORMAT, None);
    assert_eq!(drive.head(), reported);
    let submits = count(Call::Submit);
    let seat = drive.lend(1).unwrap();
    assert_eq!(seat.head(), reported, "the seat carries the reported roots");
    assert_eq!(
        count(Call::Submit),
        submits,
        "the holder sends no command while the first range is lent"
    );
    let (head, outcome, written) =
        started(seat.head(), Some(LabelState::Committed), Labeled::Unlabeled);
    let named = Head {
        slots: reported,
        first: Labeled::Committed(FORMAT),
    };
    assert_eq!(head, Some(named), "the inputs state the drive's own head");
    assert_eq!(
        (outcome, written),
        (MetadataOutcome::Unformatted, 0),
        "the later range's first start goes on to its format"
    );
    let registration = Box::leak(Box::new(registration_tests::ready(
        Box::leak(Box::new(Environment::detached())),
        Box::leak(Box::new(registration_tests::new_arena())),
    )));
    let key = Key::decode((1 << 32) | 1).unwrap();
    let binding = Binding {
        instance: "i-0123456789abcdef0".to_owned(),
        volume: NAMES[1].to_owned(),
        attachment: "attachment".to_owned(),
    };
    let record = LocalRecord::fresh(binding, key, || Some([7; 16])).unwrap();
    let later = Driver::seated(seat, registration, record);
    assert!(
        !later.head_formatted(FOREIGN),
        "a range above the first reports nothing of the head"
    );
    assert_eq!(drive.head(), reported);
}

#[test]
fn a_first_range_s_owner_killed_between_its_two_slot_writes_leaves_the_later_range_to_the_next_holder()
 {
    let mut drive = read_drive("killed", || {});
    let mut first = owner(&mut drive, 0);
    formats(&mut first, FORMAT, Slot::A);
    drop(first.disk);
    assert_eq!(
        drive.turn(0),
        Turn::Lending,
        "the holder drains the dead tenure"
    );
    assert_eq!(
        (drive.head(), drive.lend(1).err()),
        (HeadSlots::Zeros, Some(LendRefusal::First)),
        "a start that ended with no report leaves the holder's reading, and the refusal names the first range"
    );
    let again = owner(&mut drive, 0);
    assert_eq!(
        drive.lend(1).err(),
        Some(LendRefusal::Head),
        "the first range's next tenure lives, so the later range waits again"
    );
    drop(again.disk);
    let media = SCRIPT.with_borrow(|script| script.media.clone());
    let mut next = read_drive("killed-next", || {
        SCRIPT.with_borrow_mut(|script| script.media = media);
    });
    let one = HeadSlots::Roots(FORMAT, None);
    assert_eq!(next.head(), one, "the next holder reads the one root");
    let seat = next.lend(1).unwrap();
    assert_eq!(seat.head(), one);
    let (head, outcome, written) =
        started(seat.head(), Some(LabelState::Pending), Labeled::Unlabeled);
    assert_eq!(head.map(|head| head.first), Some(Labeled::Pending(FORMAT)));
    assert_eq!((outcome, written), (MetadataOutcome::Unformatted, 0));
}

#[test]
fn a_later_range_of_a_drive_under_a_foreign_label_ends_other_device_with_no_write() {
    for both in [false, true] {
        let mut drive = read_drive(&format!("foreign-{both}"), || {
            rooted(FOREIGN, Slot::A);
            if both {
                rooted(FOREIGN, Slot::B);
            }
        });
        let read = HeadSlots::Roots(FOREIGN, both.then_some(FOREIGN));
        assert_eq!(drive.head(), read, "the holder read the foreign roots");
        let seat = drive.lend(1).unwrap();
        assert_eq!(seat.head(), read);
        for first in [None, Some(LabelState::Pending), Some(LabelState::Committed)] {
            for label in [Labeled::Unlabeled, Labeled::Pending(FormatId([0x55; 16]))] {
                let (head, outcome, written) = started(seat.head(), first, label);
                assert_eq!(head.map(|head| head.slots), Some(read), "{first:?}");
                assert_eq!(
                    (outcome, written),
                    (MetadataOutcome::OtherDevice, 0),
                    "{first:?} {label:?}: the foreign head ends the range's first start"
                );
            }
        }
        assert_eq!(writes(), 0, "no write reached the drive");
    }
}

#[test]
fn a_later_range_s_next_tenure_and_the_next_holder_carry_the_first_range_s_roots_from_the_drive() {
    let mut drive = read_drive("restart", || {
        rooted(FORMAT, Slot::A);
        rooted(FORMAT, Slot::B);
    });
    let read = HeadSlots::Roots(FORMAT, Some(FORMAT));
    let first = owner(&mut drive, 0);
    let submits = count(Call::Submit);
    for tenure in 0..2 {
        let later = owner(&mut drive, 1);
        drop(later.disk);
        assert_eq!(drive.turn(0), Turn::Lending, "tenure {tenure}");
    }
    let seat = drive.lend(1).unwrap();
    assert_eq!(
        seat.head(),
        read,
        "the third tenure carries the kept reading"
    );
    assert_eq!(
        count(Call::Submit),
        submits,
        "the holder read the slots once, ahead of its first lend"
    );
    let committed = Labeled::Committed(FormatId([0x55; 16]));
    let (head, outcome, written) = started(seat.head(), Some(LabelState::Committed), committed);
    let named = Head {
        slots: read,
        first: Labeled::Committed(FORMAT),
    };
    assert_eq!(head, Some(named));
    assert_eq!(
        (outcome, written),
        (MetadataOutcome::SlotUnreadable { slot: Slot::A }, 0),
        "a restart over damaged roots of its own waits for a person under the first range's roots"
    );
    drop((seat, first));
    let media = SCRIPT.with_borrow(|script| script.media.clone());
    let next = read_drive("restart-next", || {
        SCRIPT.with_borrow_mut(|script| script.media = media);
    });
    assert_eq!(next.head(), read, "the next holder reads the same roots");
}

/// Writes a root of `format` into root slot `slot` of the range at byte `base` of the scripted medium.
fn rooted_at(base: u64, format: FormatId, slot: Slot) {
    let block = root_of_unit(PAGE as u32, format, 1, slot);
    let first = base / 512 + slot.block() * (PAGE / 512) as u64;
    SCRIPT.with_borrow_mut(|script| {
        for (at, sector) in block.chunks(512).enumerate() {
            script.media.insert(first + at as u64, sector.to_vec());
        }
    });
}

#[test]
fn a_drive_of_eight_ranges_lends_each_its_name_place_and_pairs_under_a_grant_of_sixteen_and_of_fifteen()
 {
    const RANGE: u64 = 3 << 30;
    for (granted, per) in [(16, 2), (15, 1)] {
        let sectors = (8 * RANGE + (1 << 29)) / 512;
        let (disk, entry) = held_on(&format!("eight-{granted}"), granted, (16, DEPTH), sectors);
        let drive = over(disk, CONFIG, &entry, 8);
        let mut drive = sectored(drive.map_err(|(refusal, _)| refusal).unwrap());
        let mut taken = std::collections::BTreeSet::new();
        for range in 0..8 {
            let seat = drive.lend(range).expect("each of the eight ranges is free");
            assert_eq!(seat.entry().volume, format!("{DRIVE}8{range}"), "{granted}");
            let place = Slice {
                base: range as u64 * RANGE,
                length: RANGE,
            };
            assert_eq!(seat.slice(), place, "range {range} of a grant of {granted}");
            assert_eq!(
                seat.pairs.len(),
                per,
                "range {range} of a grant of {granted}"
            );
            taken.extend(seat.pairs.iter().map(|pair| pair.as_ptr().addr()));
        }
        assert_eq!(taken.len(), 8 * per, "no two ranges share a pair");
        assert_eq!(drive.lend(8).err(), Some(LendRefusal::Taken));
    }
    let (disk, entry) = held_on("eight-few", 7, (16, DEPTH), 8 * RANGE / 512);
    let refused = over(disk, CONFIG, &entry, 8).err();
    let few = LendRefusal::Pairs {
        granted: 7,
        ranges: 8,
    };
    assert_eq!(refused.map(|(refusal, _)| refusal), Some(few));

    const OWN: FormatId = FormatId([0x55; 16]);
    let (disk, entry) = held_on("eight-roots", 16, (16, DEPTH), 8 * RANGE / 512);
    SCRIPT.with_borrow_mut(|script| script.medium = true);
    for range in [3, 7] {
        rooted_at(range * RANGE, OWN, Slot::A);
        rooted_at(range * RANGE, OWN, Slot::B);
    }
    let drive = taken(disk, CONFIG, &entry, 8).map_err(|(refusal, _)| refusal);
    let mut drive = drive.unwrap();
    assert_eq!(drive.head(), HeadSlots::Zeros);
    let lent = [0, 1, 2, 3, 4, 5, 6, 7].map(|range| drive.lend(range).is_ok());
    assert_eq!(
        lent,
        [true, false, false, true, false, false, false, true],
        "beside a blank first range the ranges with roots of their own are lent"
    );
}

#[test]
fn a_later_range_with_whole_roots_of_its_own_is_lent_beside_a_first_range_whose_roots_are_not_read()
{
    const OWN: FormatId = FormatId([0x55; 16]);
    let later = Split::new(2, 1).and_then(|split| split.span(1 << 32));
    let (base, _) = later.expect("the later range of the scripted drive");
    let owned = |roots: &[Slot]| roots.iter().for_each(|&slot| rooted_at(base, OWN, slot));
    for (unread, statuses) in [[WRITE_FAULT, 0], [0, WRITE_FAULT]].into_iter().enumerate() {
        let mut drive = read_drive(&format!("own-{unread}"), || {
            rooted(FORMAT, Slot::A);
            rooted(FORMAT, Slot::B);
            owned(&[Slot::A, Slot::B]);
            SCRIPT.with_borrow_mut(|script| script.status.extend(statuses));
        });
        assert_eq!(drive.head(), HeadSlots::Other, "slot {unread} is unread");
        let seat = drive
            .lend(1)
            .expect("the later range opens by its own roots");
        assert_eq!((seat.slice().base, seat.head()), (base, HeadSlots::Own));
        let head = |first| stated(seat.head(), FORMAT, first).map(|head| head.slots);
        assert_eq!(head(Some(LabelState::Committed)), Some(HeadSlots::Own));
    }
    let mut drive = read_drive("own-blank-head", || owned(&[Slot::B]));
    assert_eq!(drive.head(), HeadSlots::Zeros);
    assert_eq!(
        drive.lend(1).map(|seat| seat.head()).ok(),
        Some(HeadSlots::Own)
    );
}

#[test]
fn a_slot_whose_read_fails_reads_as_no_root_and_a_read_past_its_bound_gives_no_drive() {
    for failed in [0, 1] {
        let mut drive = read_drive(&format!("unread-{failed}"), || {
            rooted(FORMAT, Slot::A);
            rooted(FORMAT, Slot::B);
            let statuses = [[WRITE_FAULT, 0], [0, WRITE_FAULT]][failed];
            SCRIPT.with_borrow_mut(|script| script.status.extend(statuses));
        });
        assert_eq!(
            (drive.head(), drive.lend(1).err()),
            (HeadSlots::Other, Some(LendRefusal::Head)),
            "slot {failed}: a failed read is no reading of a root"
        );
        assert!(
            drive.lend(0).is_ok(),
            "the first range starts under any reading"
        );
    }
    let (disk, entry) = held("late", 4);
    SCRIPT.with_borrow_mut(|script| script.medium = true);
    rooted(FORMAT, Slot::A);
    SCRIPT.with_borrow_mut(|script| script.finished.extend(std::iter::repeat_n(0, 1 << 22)));
    let bound = Duration::from_millis(2);
    let (refused, arena) = taken_within(disk, (CONFIG, 2), &entry, bound);
    let (refusal, disk) = refused.err().expect("a late read gives no drive");
    assert_eq!(refusal, LendRefusal::Head);
    assert!(disk.lost(), "the driver is gone behind the late read");
    assert_eq!(
        arena.report(PoolKind::ReadResponse).held_bytes,
        PAGE as u64,
        "the buffer of the late read stays out of its pool"
    );
    assert_eq!(count(Call::RegisterTimeout), 0, "no table is registered");
    let (disk, entry) = held("unready", 4);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let registration = registration_tests::ready(&env, &arena);
    let head = HeadRead {
        registration: &registration,
        buffer: arena.acquire(PoolKind::ReadResponse).unwrap(),
        units: PREFIX,
        bound,
    };
    let from = calls().len();
    let refused = Drive::over(disk, CONFIG, &entry, 2, head).err();
    assert_eq!(
        refused.map(|(refusal, _)| refusal),
        Some(LendRefusal::Head),
        "a registration that did not lease the holder's driver reads nothing"
    );
    assert_eq!(calls().len(), from);
    assert_eq!(arena.report(PoolKind::ReadResponse).held_bytes, 0);
}

/// A drive that counts, for its last range, the loop's questions whether the range waits and its lends.
struct Counted<'c>(Lender, &'c std::cell::Cell<(u32, u32)>);

impl crate::host::owners::Holding for Counted<'_> {
    type Seat = Seat<Scripted>;

    fn lend(&mut self, range: usize) -> Option<Seat<Scripted>> {
        let (asked, lent) = self.1.get();
        self.1.set((asked, lent + u32::from(range == 1)));
        self.0.lend(range).ok()
    }

    fn waits(&self, range: usize) -> bool {
        let (asked, lent) = self.1.get();
        self.1.set((asked + u32::from(range == 1), lent));
        self.0.waits(range)
    }

    fn turn(&mut self, now_us: u64) -> Turn {
        self.0.turn(now_us)
    }

    fn turn_beside(&mut self, now_us: u64) -> Turn {
        self.0.turn_beside(now_us)
    }

    fn close(&mut self, now_us: u64) {
        self.0.close(now_us);
    }

    fn ended_proof(&mut self, range: usize) -> Option<DeviceStopped> {
        self.0.ended_proof(range)
    }
}

#[test]
fn the_loop_holds_a_blank_drive_s_later_range_with_no_end_until_the_first_range_reports() {
    use std::cell::Cell;
    use std::sync::Mutex;

    use crate::host::owners::{Ending, Over, Owned, Owners, Start, run};
    use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms};
    use crate::host::time_namespace::Source;

    let drive = read_drive("loop-blank", || {});
    let (clock, waited, turns) = (Cell::new(0_u64), Cell::new(0_u32), Cell::new(0_u32));
    let (go, stop) = (AtomicBool::new(false), AtomicBool::new(false));
    let began: Mutex<Vec<(usize, bool)>> = Mutex::default();
    let counts = Cell::new((0, 0));
    let begun = |owner: usize| {
        let began = began.lock().unwrap();
        began.iter().filter(|(by, ..)| *by == owner).count()
    };
    let words = [AtomicBool::new(false), AtomicBool::new(false)];
    let cells = [0, 1].map(|_| crate::host::link::StatusCell::default());
    let ranges = [0, 1].map(|owner| Owned {
        stop: &words[owner],
        cell: &cells[owner],
    });
    let ending = |planned| Ending {
        label: None,
        planned,
        unpublished: None,
        entry: None,
        last: false,
        held: false,
        lost: false,
        done: false,
    };
    let body = |start: Start<'_, Seat<Scripted>, ()>| {
        start.pulse.seated();
        let earlier = begun(start.owner);
        (began.lock().unwrap()).push((start.owner, start.ended.is_some()));
        match (start.owner, earlier) {
            (0, 0) => return ending(false),
            (0, _) => {
                while !go.load(Ordering::Acquire) {
                    if start.stop.load(Ordering::Acquire) {
                        return ending(true);
                    }
                    std::thread::yield_now();
                }
                assert!(start.seat.holder.formatted(FORMAT));
            }
            _ => assert_eq!(start.seat.head(), HeadSlots::Roots(FORMAT, None)),
        }
        while !start.stop.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        ending(true)
    };
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 42_000_000,
        start_us: 10_000_000,
        tries: PUBLISH_TRIES,
    };
    let mut now_us = || {
        clock.set(clock.get() + 100_000);
        clock.get()
    };
    let mut park = || {
        turns.set(turns.get() + 1);
        assert!(
            turns.get() < 4_000_000,
            "the later range started in none of the loop's turns behind the report"
        );
        let waiting = begun(0) == 2 && !go.load(Ordering::Acquire);
        waited.set(waited.get() + u32::from(waiting));
        if waiting && waited.get() == 20 {
            assert_eq!(
                begun(1),
                0,
                "premise: the later range began nothing while the first range ended, started again and lived"
            );
            assert!(
                cells[1].take().is_none(),
                "the waiting range published no status"
            );
            let (asked, lent) = counts.get();
            assert!(asked >= 20, "the loop asks at each turn: {asked}");
            assert_eq!(lent, 0, "and starts nothing of the waiting range");
            go.store(true, Ordering::Release);
        }
        stop.store(begun(1) == 1, Ordering::Release);
        std::thread::yield_now();
    };
    let owners = Owners {
        holder: Counted(drive, &counts),
        ranges: &ranges,
        policy: Policy::new(terms, None).unwrap(),
        ended: None,
        time: &Source::INITIAL,
        stop: &stop,
        now_us: &mut now_us,
        park: &mut park,
    };
    let ran = run(owners, &body).unwrap();
    let (over, Counted(mut drive, _)) = (ran.over, ran.holder);
    assert_eq!(over, Over::Requested);
    let began = began.into_inner().unwrap();
    let later: Vec<_> = began.iter().filter(|(owner, _)| *owner == 1).collect();
    assert_eq!(later, [&(1, false)], "the later range starts once");
    assert_eq!(
        counts.get().1,
        1,
        "the loop spends no start of the later range on a refusal"
    );
    assert_eq!(began.len(), 3, "the first range started twice: {began:?}");
    assert_eq!(drive.head(), HeadSlots::Roots(FORMAT, None));
    assert_eq!(drive.turn(clock.get()), Turn::Stopped);
}

#[path = "drive_acts_tests.rs"]
mod acts;
#[path = "drive_body_tests.rs"]
mod body;

/// Each 128-entry queue pair holds 96 commands. Each two-pair range has a depth limit of 96.
const ENTRIES: u32 = 128;
const TABLE: u32 = 96;
/// Each `OPEN` value counts commands an ending owner has outstanding at the device.
const OPEN: [u64; 3] = [1, 32, 96];
const NEIGHBOUR_UNITS: u64 = 16;
const NEIGHBOUR_BURST: u64 = 4;
const PAIRS_OF_RANGE_0: [usize; 2] = [0, 1];
const PAIRS_OF_RANGE_1: [usize; 2] = [2, 3];
const UNREAD: u8 = 0xee;
const REAPED_A_POLL: usize = 32;

fn written_byte(range: u8, unit: u64) -> u8 {
    0x10 * (range + 1) + (unit % 16) as u8
}

fn local_drive(case: &str) -> Lender {
    let drive = lender_of(case, ENTRIES, TABLE);
    SCRIPT.with_borrow_mut(|script| {
        script.medium = true;
        script.entries = Some(ENTRIES);
    });
    assert_eq!(
        (drive.limits.commands, drive.limits.depth, drive.per),
        (96, 96, 2),
        "premise: 96 commands a pair, a depth of 96 a range, two pairs a range"
    );
    answering();
    drive
}

fn answering() {
    SCRIPT.with_borrow_mut(|script| {
        script.finished.clear();
        script.finished.extend([REAPED_A_POLL; 256]);
    });
}

/// The scripted device keeps commands pending while `act` runs.
fn unanswered<T>(act: impl FnOnce() -> T) -> T {
    SCRIPT.with_borrow_mut(|script| {
        script.finished.clear();
        script.finished.extend([0; 64]);
    });
    let out = act();
    answering();
    out
}

fn polled_by<T>(act: impl FnOnce() -> T) -> (T, Vec<usize>) {
    let from = calls().len();
    let out = act();
    (out, pairs_of(Call::Poll, from))
}

fn only(polled: &[usize], pairs: [usize; 2]) -> bool {
    polled.iter().all(|pair| pairs.contains(pair))
}

fn held_by_device(pairs: [usize; 2]) -> usize {
    SCRIPT.with_borrow(|script| {
        let pair = |&submission: &usize| script.submits[submission].qpair - SCRIPTED_QPAIR;
        let held = script.queued.iter().map(pair);
        held.filter(|pair| pairs.contains(pair)).count()
    })
}

fn opened(ending: &mut Owner, open: u64) {
    for token in 0..open {
        let page = token as usize * PAGE;
        ending.pages[page..page + PAGE].fill(written_byte(0, token));
        assert_eq!(ending.submit(token % 2 == 0, token, token), Ok(()));
    }
    assert!(unanswered(|| ending.pick(open as usize)).is_empty());
    assert_eq!(
        (
            ending.disk.witness().accepted,
            held_by_device(PAIRS_OF_RANGE_0)
        ),
        (open as usize, open as usize),
        "premise: {open} commands of range 0 are open at the device, a write of each even unit and a read of each odd one"
    );
}

struct Load {
    owner: Owner,
    sent: u64,
    hits: u64,
}

impl Load {
    fn start(drive: &mut Lender) -> Self {
        let mut owner = owner(drive, 1);
        for unit in 0..NEIGHBOUR_UNITS {
            let page = unit as usize * PAGE;
            owner.pages[page..page + PAGE].fill(written_byte(1, unit));
            assert_eq!(owner.submit(true, unit, unit), Ok(()));
        }
        let landed = owner.pick(NEIGHBOUR_UNITS as usize);
        assert_eq!(
            landed.len(),
            NEIGHBOUR_UNITS as usize,
            "premise: the neighbour's writes landed"
        );
        Self {
            owner,
            sent: 0,
            hits: 0,
        }
    }

    fn send(&mut self, at: &str) -> Vec<(u64, u64)> {
        let first = self.sent;
        let asked: Vec<(u64, u64)> = (0..NEIGHBOUR_BURST)
            .map(|token| (token, (first + token) % NEIGHBOUR_UNITS))
            .collect();
        for &(token, unit) in &asked {
            let page = token as usize * PAGE;
            self.owner.pages[page..page + PAGE].fill(UNREAD);
            assert_eq!(
                self.owner.submit(false, token, unit),
                Ok(()),
                "{at}: the neighbour's read is taken"
            );
        }
        self.sent += NEIGHBOUR_BURST;
        asked
    }

    fn land(&mut self, asked: &[(u64, u64)], at: &str) {
        let mut picked = self.owner.pick(asked.len());
        picked.sort_unstable();
        let whole: Vec<(u64, u16)> = asked.iter().map(|&(token, _)| (token, 0)).collect();
        assert_eq!(picked, whole, "{at}: each read of the neighbour comes back");
        for &(token, unit) in asked {
            let page = token as usize * PAGE;
            let read = &self.owner.pages[page..page + PAGE];
            assert!(
                read.iter().all(|&got| got == written_byte(1, unit)),
                "{at}: unit {unit} of the neighbour reads the byte it wrote"
            );
        }
        self.hits += asked.len() as u64;
        assert!(!self.owner.disk.lost(), "{at}: the neighbour reads no loss");
    }

    fn turn(&mut self, at: &str) {
        let asked = self.send(at);
        self.land(&asked, at);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Planned,
    Panic,
    PanicInStop,
}

#[test]
fn an_owner_that_ends_with_1_32_and_96_commands_open_serves_again_and_its_neighbour_loses_no_hit() {
    for end in [End::Planned, End::Panic, End::PanicInStop] {
        for open in OPEN {
            ended_beside_load(end, open, false);
        }
    }
}

#[test]
#[should_panic(expected = "polls the pairs of the ending range alone")]
fn negative_control_a_stop_that_polls_a_pair_of_the_neighbour_is_read() {
    ended_beside_load(End::Planned, 32, true);
}

/// For `End::Planned`, `meddling` checks that the range-isolation assertion catches a neighbour poll.
fn ended_beside_load(end: End, open: u64, meddling: bool) {
    let at = format!("{end:?}, {open} open");
    let mut drive = local_drive(&format!("ended-{end:?}-{open}-{meddling}"));
    let mut ending = owner(&mut drive, 0);
    let mut load = Load::start(&mut drive);
    opened(&mut ending, open);
    load.turn(&at);
    let Owner {
        disk,
        pages,
        registration,
    } = ending;
    let mut now = 0;
    match end {
        End::Planned => {
            let mut disk = disk;
            let (status, polled) = polled_by(|| unanswered(|| disk.quiesce()));
            assert_eq!(status, QuiesceStatus::Pending, "{at}: a command is open");
            assert!(
                only(&polled, PAIRS_OF_RANGE_0),
                "{at}: the stop polls the pairs of the ending range alone: {polled:?}"
            );
            load.turn(&at);
            let (turned, polled) = polled_by(|| drive.turn(now));
            assert_eq!(
                (turned, polled),
                (Turn::Lending, vec![]),
                "{at}: the holder polls no pair of a range that stops"
            );
            assert_eq!(
                drive.lend(0).err(),
                Some(LendRefusal::Taken),
                "{at}: no pair is lent with a command open"
            );
            assert!(
                disk.stop_proof().is_none(),
                "{at}: no proof with a command open"
            );
            let neighbour = drive.disk.pairs[PAIRS_OF_RANGE_1[0]];
            for call in 1.. {
                let (status, polled) = polled_by(|| {
                    if meddling {
                        // SAFETY: the scripted layer reads the handle's address alone.
                        let _ = unsafe { Scripted::process_completions(neighbour.as_ptr(), TABLE) };
                    }
                    disk.quiesce()
                });
                assert!(
                    only(&polled, PAIRS_OF_RANGE_0),
                    "{at}: the stop polls the pairs of the ending range alone: {polled:?}"
                );
                load.turn(&at);
                if status == QuiesceStatus::Stopped {
                    break;
                }
                assert_eq!(status, QuiesceStatus::Pending, "{at}: call {call}");
                assert!(call < 8, "{at}: the stop ends once the device answered");
            }
            let proof = disk.stop_proof();
            let proof = proof.expect("a drained driver proves its stop");
            registration.device_stopped(proof).unwrap();
        }
        End::Panic | End::PanicInStop => {
            let mut disk = disk;
            if end == End::PanicInStop {
                let status = unanswered(|| disk.quiesce());
                assert_eq!(status, QuiesceStatus::Pending, "{at}: a command is open");
                assert_eq!(
                    (drive.turn(now), drive.shared.phase(0)),
                    (Turn::Lending, SeatPhase::Stopping),
                    "{at}: the holder's first sight of the stop"
                );
            }
            SCRIPT.with_borrow_mut(|script| script.poll_unwinds = true);
            let turn = std::panic::AssertUnwindSafe(move || {
                let mut disk = disk;
                if end == End::PanicInStop {
                    let _ = disk.quiesce();
                    return;
                }
                let mut out: Vec<Completion> = Vec::with_capacity(1);
                disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
            });
            assert!(
                std::panic::catch_unwind(turn).is_err(),
                "premise: the poll unwound out of the owner's turn"
            );
            assert_eq!(
                drive.shared.phase(0),
                SeatPhase::Ended,
                "{at}: the unwind dropped the driver"
            );
            load.turn(&at);
            let (turned, polled) = polled_by(|| unanswered(|| drive.turn(now)));
            assert_eq!(turned, Turn::Lending, "{at}");
            assert!(
                !polled.is_empty() && only(&polled, PAIRS_OF_RANGE_0),
                "{at}: the holder polls the pairs of the ending range alone: {polled:?}"
            );
            assert_eq!(
                drive.lend(0).err(),
                Some(LendRefusal::Taken),
                "{at}: no pair is lent with a command open"
            );
            assert!(
                drive.ended_proof(0).is_none(),
                "{at}: no proof with a command open"
            );
            while drive.shared.phase(0) != SeatPhase::Free {
                now += 1;
                let (turned, polled) = polled_by(|| drive.turn(now));
                assert_eq!(turned, Turn::Lending, "{at}: turn {now}");
                assert!(
                    only(&polled, PAIRS_OF_RANGE_0),
                    "{at}: the holder polls the pairs of the ending range alone: {polled:?}"
                );
                load.turn(&at);
                assert!(now < 8, "{at}: the drain ends once the device answered");
            }
            let proof = drive.ended_proof(0);
            let proof = proof.expect("the holder's drain proves the ended tenure's stop");
            registration.device_stopped(proof).unwrap();
        }
    }
    assert_eq!(
        controller_calls(),
        0,
        "{at}: an owner's end sends no reset and no admin command: {:?}",
        calls()
    );
    let (turned, polled) = polled_by(|| drive.turn(now + 1));
    assert_eq!(
        (turned, polled, drive.shared.phase(0)),
        (Turn::Lending, vec![], SeatPhase::Free),
        "{at}: the range is free in the holder's first turn behind its last terminal"
    );
    assert_eq!(
        held_by_device(PAIRS_OF_RANGE_0),
        0,
        "{at}: each command of the ended owner has its terminal ahead of the range's next lend"
    );
    assert_eq!(
        registration.devices(),
        0,
        "{at}: the ended owner's registration can be undone"
    );
    let mut next = owner(&mut drive, 0);
    next.pages[..PAGE].fill(UNREAD);
    assert_eq!(next.submit(false, 0, 0), Ok(()));
    assert_eq!(next.pick(1), [(0, 0)], "{at}: the ended range serves again");
    assert!(
        next.pages[..PAGE]
            .iter()
            .all(|&got| got == written_byte(0, 0)),
        "{at}: the next tenure reads the unit that the ended one wrote"
    );
    load.turn(&at);
    assert!(
        load.hits == load.sent && load.hits >= 4 * NEIGHBOUR_BURST,
        "{at}: the neighbour lost no hit: {} of {}",
        load.hits,
        load.sent
    );
    drop(pages);
}

#[test]
fn a_range_whose_pairs_never_answer_closes_the_drive_at_its_bound_and_the_one_disable_ends_every_open_command()
 {
    for open in OPEN {
        let at = format!("silent, {open} open");
        let mut drive = local_drive(&format!("silent-{open}"));
        let mut ending = owner(&mut drive, 0);
        let mut load = Load::start(&mut drive);
        opened(&mut ending, open);
        let (status, polled) = polled_by(|| unanswered(|| ending.disk.quiesce()));
        assert_eq!(status, QuiesceStatus::Pending, "{at}");
        assert!(only(&polled, PAIRS_OF_RANGE_0), "{at}: {polled:?}");
        let seen = 1_000;
        assert_eq!(drive.turn(seen), Turn::Lending, "{at}: the first sight");
        load.turn(&at);
        assert_eq!(drive.turn(seen + DRAIN_BOUND_US - 1), Turn::Lending);
        let (status, polled) = polled_by(|| unanswered(|| ending.disk.quiesce()));
        assert_eq!(status, QuiesceStatus::Pending, "{at}: a retry");
        assert!(only(&polled, PAIRS_OF_RANGE_0), "{at}: {polled:?}");
        load.turn(&at);
        let bound = seen + DRAIN_BOUND_US;
        assert_eq!(
            drive.turn(bound),
            Turn::Closing,
            "{at}: the bound closes the drive, and the caller stops every owner"
        );
        assert_eq!(
            (ending.phase(), load.owner.phase()),
            (SeatPhase::Overdue, SeatPhase::Lent),
            "{at}: the late range reads its bound in its phase"
        );
        assert_eq!(drive.lend(0).err(), Some(LendRefusal::Closed));
        let (status, polled) = polled_by(|| ending.disk.quiesce());
        assert_eq!(
            (status, polled, ending.phase()),
            (QuiesceStatus::Pending, vec![], SeatPhase::Quiet),
            "{at}: a late driver gives its cell up and polls nothing"
        );
        let lost = load.send(&at);
        assert!(unanswered(|| load.owner.pick(lost.len())).is_empty());
        let (status, polled) = polled_by(|| unanswered(|| load.owner.disk.quiesce()));
        assert_eq!(
            status,
            QuiesceStatus::Pending,
            "{at}: the neighbour stops as at a planned end, with reads open"
        );
        assert!(only(&polled, PAIRS_OF_RANGE_1), "{at}: {polled:?}");
        assert_eq!(drive.turn(bound + DRAIN_BOUND_US - 1), Turn::Closing);
        assert_eq!(
            (load.owner.phase(), controller_calls()),
            (SeatPhase::Stopping, 0),
            "{at}: no disable while a seat can call the native layer: {:?}",
            calls()
        );
        assert_eq!(drive.turn(bound + DRAIN_BOUND_US), Turn::Closing);
        assert_eq!(load.owner.phase(), SeatPhase::Overdue, "{at}");
        let (status, polled) = polled_by(|| load.owner.disk.quiesce());
        assert_eq!(
            (status, polled, load.owner.phase()),
            (QuiesceStatus::Pending, vec![], SeatPhase::Quiet),
            "{at}: the neighbour's bound runs from the close"
        );
        let last = calls().len();
        stopped_within(&mut drive, bound + DRAIN_BOUND_US);
        assert!(
            first(Call::Disconnect).is_some_and(|disable| disable >= last),
            "{at}: the disable follows each seat's last native call"
        );
        assert_eq!(count(Call::Free), 4, "{at}: every pair is freed once");
        for stopped in [&mut ending, &mut load.owner] {
            assert_eq!(
                stopped.disk.quiesce(),
                QuiesceStatus::Stopped,
                "{at}: each seat takes the holder's proof"
            );
            assert!(
                stopped.pick(TABLE as usize).is_empty() && stopped.disk.witness().accepted == 0,
                "{at}: a command that the disable ended is delivered to nobody"
            );
            let proof = stopped.disk.stop_proof().unwrap();
            stopped.registration.device_stopped(proof).unwrap();
        }
        assert_eq!(
            (load.hits, load.sent),
            (2 * NEIGHBOUR_BURST, 3 * NEIGHBOUR_BURST),
            "{at}: the neighbour got each hit of its two turns and none of the reads open at the disable"
        );
        assert!(drive.detach(&Unregistered::scripted()).is_ok(), "{at}");
    }
}

#[test]
fn the_holder_s_own_stop_ends_each_owner_s_commands_on_its_own_pairs_ahead_of_the_one_disable() {
    for open in OPEN {
        let at = format!("the holder's stop, {open} open");
        let mut drive = local_drive(&format!("holder-stop-{open}"));
        let mut ending = owner(&mut drive, 0);
        let mut load = Load::start(&mut drive);
        opened(&mut ending, open);
        load.turn(&at);
        let flying = load.send(&at);
        assert!(unanswered(|| load.owner.pick(flying.len())).is_empty());
        drive.close(5);
        assert_eq!(
            drive.turn(5),
            Turn::Closing,
            "{at}: the caller stops every owner"
        );
        assert_eq!(drive.lend(0).err(), Some(LendRefusal::Closed));
        load.land(&flying, &at);
        for (stopping, own) in [
            (&mut ending, PAIRS_OF_RANGE_0),
            (&mut load.owner, PAIRS_OF_RANGE_1),
        ] {
            for call in 1.. {
                let (status, polled) = polled_by(|| stopping.disk.quiesce());
                assert!(
                    only(&polled, own),
                    "{at}: a stop polls its own pairs alone: {polled:?}"
                );
                if status == QuiesceStatus::Stopped {
                    break;
                }
                assert_eq!(status, QuiesceStatus::Pending, "{at}: call {call}");
                assert_eq!(drive.turn(6), Turn::Closing, "{at}: call {call}");
                assert!(call < 8, "{at}: the stop ends once the device answered");
            }
            assert_eq!(stopping.phase(), SeatPhase::Drained, "{at}");
            assert_eq!(
                held_by_device(own),
                0,
                "{at}: each command has its terminal ahead of `Stopped`"
            );
        }
        assert_eq!(
            controller_calls(),
            0,
            "{at}: each command ended in a poll of its own pair, ahead of the disable: {:?}",
            calls()
        );
        let last = calls().len();
        stopped_within(&mut drive, 6);
        assert!(
            first(Call::Disconnect).is_some_and(|disable| disable >= last),
            "{at}: the disable follows each seat's last native call"
        );
        assert_eq!(count(Call::Free), 4, "{at}: every pair is freed once");
        for stopped in [&mut ending, &mut load.owner] {
            assert!(!stopped.disk.lost(), "{at}: a planned close is no loss");
            let proof = stopped.disk.stop_proof().unwrap();
            stopped.registration.device_stopped(proof).unwrap();
        }
        assert_eq!(
            (load.hits, load.sent),
            (2 * NEIGHBOUR_BURST, 2 * NEIGHBOUR_BURST),
            "{at}: the neighbour got each hit it sent ahead of its stop"
        );
        assert!(drive.detach(&Unregistered::scripted()).is_ok(), "{at}");
    }
}

#[test]
fn two_owners_of_a_drive_take_first_pairs_of_two_parities_below_the_count_and_a_stop_drains_both_pairs()
 {
    let at = u64::from(crate::storage::AttachShape::second_pair_at(
        DeviceKind::Nvme,
    ));
    let mut drive = lender_of("parity", 1024, 192);
    SCRIPT.with_borrow_mut(|script| script.entries = Some(1024));
    let mut owners = [owner(&mut drive, 0), owner(&mut drive, 1)];
    let read = |owner: &mut Owner, token: u64| {
        assert_eq!(owner.submit(false, token, 2 * token), Ok(()));
        stall();
        assert_eq!(owner.pick(4), []);
        SCRIPT.with_borrow(|script| script.submits.last().unwrap().qpair - SCRIPTED_QPAIR)
    };
    for (owner, (first, other)) in owners.iter_mut().zip([(0, 1), (3, 2)]) {
        for lane in [None, Some((0, 1))] {
            owner.disk.write_lane(lane);
            assert_eq!(owner.submit(true, 0, 0), Ok(()));
            assert_eq!(owner.pick(1), [(0, 0)]);
            let sent = SCRIPT.with_borrow(|script| script.submits.last().unwrap().qpair);
            assert_eq!(
                sent - SCRIPTED_QPAIR,
                first,
                "a lone write of the fill {lane:?}"
            );
        }
        for token in 0..at {
            assert_eq!(read(owner, token), first, "{token} reads are out");
        }
        assert_eq!(
            [at, at + 1].map(|token| read(owner, token)),
            [other; 2],
            "{at} on the first"
        );
        finish();
        let ended = [owner.pick(1), owner.pick(1)].concat();
        let of_first = ended.iter().filter(|(token, _)| *token < at).count();
        assert_eq!(
            (ended.len(), of_first),
            (2, 1),
            "one read of each pair ends"
        );
        assert_eq!(
            [at + 2, at + 3].map(|token| read(owner, token)),
            [first, other],
            "the first pair is one short of the count, and then it holds the count again"
        );
        let from = calls().len();
        assert_eq!(owner.disk.quiesce(), QuiesceStatus::Pending);
        finish();
        let mut tries = 0;
        while owner.disk.quiesce() != QuiesceStatus::Stopped {
            tries += 1;
            assert!(tries < 100, "the stop drains");
        }
        assert_eq!(owner.phase(), SeatPhase::Drained);
        let polled = pairs_of(Call::Poll, from);
        assert!(
            polled.contains(&first) && polled.contains(&other),
            "the stop polls each pair that holds a command: {polled:?}"
        );
    }
}

#[test]
fn an_owner_of_a_shared_drive_keeps_what_belongs_together_on_one_pair_past_the_count_and_fills_both()
 {
    let at = u64::from(crate::storage::AttachShape::second_pair_at(
        DeviceKind::Nvme,
    ));
    let mut drive = lender_of("shared-table", 1024, 192);
    SCRIPT.with_borrow_mut(|script| script.entries = Some(1024));
    let mut owner = owner(&mut drive, 0);
    let mut token = 0;
    let mut send = |write, unit, lane| {
        owner.disk.write_lane(lane);
        assert_eq!(owner.submit(write, token, unit), Ok(()));
        stall();
        assert_eq!(owner.pick(4), []);
        token += 1;
        SCRIPT.with_borrow(|script| script.submits.last().unwrap().qpair - SCRIPTED_QPAIR)
    };
    let (fill, later) = (Some((3, 7)), Some((4, 1)));
    assert_eq!(send(true, 1_000, fill), 0);
    for unit in 1..at {
        assert_eq!(send(false, 2 * unit, None), 0, "{unit} commands are out");
    }
    let order = [
        (false, 500, None, 1, "a read of another object"),
        (
            false,
            3,
            None,
            0,
            "the second read of an object whose first is out",
        ),
        (true, 1_001, fill, 0, "the next write of a fill that is out"),
        (true, 2_000, None, 0, "a write of no fill"),
        (true, 3_000, later, 1, "the first write of another fill"),
    ];
    for (write, unit, lane, pair, why) in order {
        assert_eq!(send(write, unit, lane), pair, "{at} are out: {why}");
    }
    let sent: Vec<usize> = (at + 5..192)
        .map(|unit| send(false, 4_000 + 2 * unit, None))
        .collect();
    assert!(sent.contains(&0) && sent.contains(&1), "{sent:?}");
    assert_eq!(
        owner.submit(false, 0, 9_000),
        Err(RefusalReason::QueueFull),
        "the table's 192 are out over both pairs"
    );
    finish();
}

#[test]
fn a_read_past_one_block_and_every_write_take_the_emptier_pair_and_a_tie_goes_to_each_owner_s_first()
 {
    let mut drive = lender_of("long", 1024, 192);
    let mut owners = [owner(&mut drive, 0), owner(&mut drive, 1)];
    for (owner, (first, other)) in owners.iter_mut().zip([(0, 1), (3, 2)]) {
        let mut token = 0;
        let mut send = |write: bool, units: usize| {
            let len = (units * PAGE) as u32;
            let memory = DmaRange::new(
                NonNull::from(&mut owner.pages[..units * PAGE]).cast(),
                0,
                len,
            );
            let device = DeviceRange::new(token * 100 * PAGE as u64, len).unwrap();
            let named = CommandToken::from_raw(token);
            owner.disk.write_lane(write.then_some((token as u32, 1)));
            // SAFETY: the scripted native layer, whose medium is unset, touches no payload.
            let taken = unsafe {
                match write {
                    true => owner.disk.submit_write(named, device, memory),
                    false => owner.disk.submit_read(named, device, memory),
                }
            };
            assert_eq!(taken.map_err(|refusal| refusal.reason), Ok(()));
            stall();
            assert_eq!(owner.pick(4), []);
            token += 1;
            SCRIPT.with_borrow(|script| script.submits.last().unwrap().qpair - SCRIPTED_QPAIR)
        };
        let order = [
            (true, 32, first, "a long write beside none"),
            (true, 32, other, "a long write, 1 and 0"),
            (true, 1, first, "a write of one block, 1 and 1"),
            (true, 1, other, "a write of one block, 2 and 1"),
            (false, 1, first, "a read of one block, 2 and 2"),
            (false, 1, first, "a read of one block, 3 and 2"),
            (false, 2, other, "a read of two blocks, 4 and 2"),
            (false, 32, other, "a long read, 4 and 3"),
            (false, 32, first, "a long read, 4 and 4"),
            (false, 1, first, "a read of one block, 5 and 4"),
        ];
        for (write, units, pair, why) in order {
            assert_eq!(send(write, units), pair, "{why}");
        }
        finish();
    }
}
