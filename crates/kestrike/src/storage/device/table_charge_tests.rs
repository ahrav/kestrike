//! `CommandTable::new` charges the budget the bytes its metadata allocates:
//! the charge grows by one slot's bytes per slot of depth, and a driver with
//! reservation limits adds its reservation slots to the same charge. A table
//! over such a driver holds the arena's reservation buffers while it is alive
//! and returns them when it drops. The construction's two halves are held
//! apart as well: the borrowed half makes the charge and every allocation,
//! and the half that takes the driver calls nothing.

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::sim::{Mode, SimConfig, SimDisk, StatusForm, sim};
use super::sim_tests::LEN;
use super::{
    AttachFacts, BufferArena, BufferConfig, CommandTable, CommandToken, CompletionSink,
    DeviceGeometry, DeviceRange, Disk, DmaRange, LossWord, PoolKind, PoolSpec, QuiesceStatus,
    ReportError, ReservationCommand, ReservationLimits, SingleReach, StatisticsHandle,
    SubmitRefusal,
};
use crate::instrument;
use std::cell::Cell;

const QUEUE_DEPTH: u16 = 20;

const POOLS: [PoolSpec; 4] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: 16,
        buffer_len: LEN,
    },
    PoolSpec {
        kind: PoolKind::ReceiveWrite,
        count: 16,
        buffer_len: LEN,
    },
    PoolSpec {
        kind: PoolKind::Maintenance,
        count: 1,
        buffer_len: 4096,
    },
    PoolSpec {
        kind: PoolKind::Reservation,
        count: 2,
        buffer_len: 4096,
    },
];

fn arena() -> BufferArena<TestPlatform> {
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &POOLS,
    }
    .validate()
    .unwrap();
    BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .unwrap()
}

fn plain_disk() -> SimDisk {
    sim(SimConfig {
        seed: 1,
        capacity: 64 * u64::from(LEN),
        queue_depth: u32::from(QUEUE_DEPTH),
        max_transfer: LEN,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: super::sim::SCRIPT,
    })
    .0
}

/// A driver that declares reservation limits of two commands and is never
/// given a command. With `answered` set, only that many reads of its limits
/// answer them and every later read answers `None`.
#[derive(Default)]
struct Reserving {
    answered: Option<usize>,
    reads: Cell<usize>,
}

// SAFETY: the read and write submits panic before any device access and the default reservation submit refuses; the
// tests construct a table over this driver, read the table's report and read the driver's reservation limits. With
// `answered` unset every read of `reservation_limits` answers the same limits. With `answered` set to `Some(n)`, the
// first `n` reads answer the limits and every later read answers `None`, against the trait's rule that the limits stay
// constant for the driver's life.
unsafe impl Disk for Reserving {
    fn geometry(&self) -> DeviceGeometry {
        DeviceGeometry {
            capacity: 1 << 20,
            max_transfer: LEN,
            block_size: 4096,
            queue_depth: u32::from(QUEUE_DEPTH),
        }
    }
    fn reservation_limits(&self) -> Option<ReservationLimits> {
        let read = self.reads.get();
        self.reads.set(read + 1);
        self.answered
            .is_none_or(|answered| read < answered)
            .then(|| ReservationLimits::new(2, 2, 10, 10).unwrap())
    }
    unsafe fn submit_read(
        &mut self,
        _: CommandToken,
        _: DeviceRange,
        _: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        unreachable!("construction never submits")
    }
    unsafe fn submit_write(
        &mut self,
        _: CommandToken,
        _: DeviceRange,
        _: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        unreachable!("construction never submits")
    }
    fn pick_completions(&mut self, _: &mut CompletionSink<'_>) {}
    fn quiesce(&mut self) -> QuiesceStatus {
        QuiesceStatus::Pending
    }

    fn ring(&mut self) -> u32 {
        0
    }
}

/// What one construction showed.
struct Seen {
    /// The bytes `CommandTable::new` alone charged to a fresh budget.
    charged: usize,
    /// The bytes it allocated on this thread.
    allocated: usize,
    /// The reservation buffers the arena held free while the table was alive.
    free_alive: u32,
    /// The same after the table dropped.
    free_dropped: u32,
}

/// Measures `CommandTable::new` alone at `depth`, over a driver and an arena
/// built before the measurement. The charge, the depth and the reservation
/// pool are read while the table is alive, and the pool again once it dropped.
fn construction<D: Disk>(disk: D, arena: &BufferArena<TestPlatform>, depth: u16) -> Seen {
    let mut budget = EngineBudget::new(usize::MAX);
    let (table, charged, allocated) = instrument::charged(&mut budget, |budget| {
        CommandTable::new(disk, arena, depth, budget).map_err(|(error, _)| error)
    });
    let table = table.unwrap();
    assert_eq!(table.report().depth, depth);
    assert_eq!(budget.used(), charged);
    let free_alive = arena.report(PoolKind::Reservation).free;
    drop(table);
    Seen {
        charged,
        allocated,
        free_alive,
        free_dropped: arena.report(PoolKind::Reservation).free,
    }
}

/// Over a driver without reservation limits the charge is per slot and
/// covers what the table allocates: at depths 1, 2, 4 and 8 the bytes charged
/// equal the bytes the construction allocated on this thread, the depth
/// times the charge of a one-slot table, and `metadata_bytes` of the depth.
/// The allocated bytes are the growth of this thread's allocator byte counter
/// across the construction, which counts the records, the free list and the
/// completion scratch; the equality holds the charge to all three. No
/// reservation buffer leaves the arena, while a table is alive or after it.
#[test]
fn a_table_without_reservations_charges_what_its_slots_allocate_at_each_depth() {
    let arena = arena();
    let slot = construction(plain_disk(), &arena, 1).charged;
    assert!(slot > 0, "one slot has metadata");
    for depth in [1u16, 2, 4, 8] {
        let seen = construction(plain_disk(), &arena, depth);
        assert_eq!(
            seen.charged, seen.allocated,
            "depth {depth}: the charge is the records, free list and completion scratch allocated"
        );
        assert_eq!(
            seen.charged,
            usize::from(depth) * slot,
            "depth {depth}: the charge is per slot"
        );
        assert_eq!(
            seen.charged,
            CommandTable::<SimDisk>::metadata_bytes(depth),
            "depth {depth}: the documented charge is the one made"
        );
        assert_eq!(
            (seen.free_alive, seen.free_dropped),
            (2, 2),
            "depth {depth}: a table without reservations takes no reservation buffer"
        );
    }
}

/// A driver with reservation limits adds its reservation slots to the same
/// charge: at depths 4 and 8 the bytes charged equal the bytes allocated,
/// and they exceed the charge of a table without reservations at that depth
/// by `reservation_metadata_bytes`. The table holds both reservation buffers
/// while it is alive, and a dropped table returns both to the arena.
#[test]
fn a_table_with_reservations_charges_its_slots_and_reservation_slots_together() {
    let arena = arena();
    super::loss_pairing::unlatched::<Reserving>(&Reserving::default());
    let reservation = CommandTable::<Reserving>::reservation_metadata_bytes(&Reserving::default());
    assert!(reservation > 0, "two reservation slots have metadata");
    for depth in [4u16, 8] {
        let plain = construction(plain_disk(), &arena, depth).charged;
        let seen = construction(Reserving::default(), &arena, depth);
        one_charge_covers(depth, seen.charged, seen.allocated);
        assert_eq!(
            seen.charged,
            plain + reservation,
            "depth {depth}: the reservation slots add to the per-slot charge"
        );
        assert_eq!(
            seen.free_alive, 0,
            "depth {depth}: a live table holds both reservation buffers"
        );
        assert_eq!(
            seen.free_dropped, 2,
            "depth {depth}: a dropped table returns its reservation buffers"
        );
    }
    assert_eq!(
        arena.report(PoolKind::Reservation).free,
        2,
        "a dropped table returns its reservation buffers"
    );
}

/// Asserts that the bytes `charged` for a table over the reserving driver equal the bytes its construction
/// `allocated`.
fn one_charge_covers(depth: u16, charged: usize, allocated: usize) {
    assert_eq!(
        charged, allocated,
        "depth {depth}: one charge covers the table and its reservation slots"
    );
}

/// The planted driver: the reserving driver answers its limits to the table's first two reads, the reserve check and
/// the reservation share, and answers none to the read behind the charge and every later read, so the table acquires
/// and allocates its two reservation slots while charging the slots alone, as a construction that left out the
/// reservation slots' metadata would, and the allocation check rejects the charge at depth 4.
#[test]
#[should_panic(expected = "depth 4: one charge covers the table and its reservation slots")]
fn negative_control_a_charge_without_the_reservation_slots_misses_their_allocation() {
    let arena = arena();
    let reservation = CommandTable::<Reserving>::reservation_metadata_bytes(&Reserving::default());
    let plain = construction(plain_disk(), &arena, 4).charged;
    let planted = Reserving {
        answered: Some(2),
        ..Reserving::default()
    };
    let seen = construction(planted, &arena, 4);
    if seen.charged != seen.allocated {
        assert_eq!(
            (seen.charged, seen.allocated.checked_sub(seen.charged)),
            (plain, Some(reservation)),
            "the planted table charges a plain table's slots and allocates its reservation slots beyond that charge"
        );
    }
    one_charge_covers(4, seen.charged, seen.allocated);
}

/// A driver over `D` whose every method unwinds once the wrapper is spent, naming the method: what a step that
/// runs behind a caller's move of its driver meets if it calls the driver. Until then each method forwards to
/// the wrapped driver.
struct Spent<D>(D, bool);

impl<D> Spent<D> {
    fn live(&self, method: &str) {
        assert!(!self.1, "`{method}` was called on a spent driver");
    }
}

// SAFETY: until it is spent, `Spent` forwards every call to the wrapped driver with the caller's arguments
// unchanged, so that driver's contract holds. Once spent it unwinds ahead of every call of the wrapped driver,
// its picks and its `quiesce` among them, so it does not stay usable behind an unwind as I10 and I12 ask. The
// cases spend it with no command outstanding on it and submit none behind that, so the device holds no memory
// and owes no completion when its methods stop answering.
unsafe impl<D: Disk> Disk for Spent<D> {
    fn geometry(&self) -> DeviceGeometry {
        self.live("geometry");
        self.0.geometry()
    }
    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.live("submit_read");
        // SAFETY: the caller satisfies `submit_read`'s preconditions for the unchanged arguments.
        unsafe { self.0.submit_read(token, device, memory) }
    }
    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.live("submit_write");
        // SAFETY: the caller satisfies `submit_write`'s preconditions for the unchanged arguments.
        unsafe { self.0.submit_write(token, device, memory) }
    }
    unsafe fn submit_write_list(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        pieces: &[DmaRange],
    ) -> Result<(), SubmitRefusal> {
        self.live("submit_write_list");
        // SAFETY: the caller satisfies `submit_write_list`'s preconditions for the unchanged arguments.
        unsafe { self.0.submit_write_list(token, device, pieces) }
    }
    fn long_write(&self) -> u32 {
        self.live("long_write");
        self.0.long_write()
    }
    fn long_read(&self) -> u32 {
        self.live("long_read");
        self.0.long_read()
    }
    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.live("reservation_limits");
        self.0.reservation_limits()
    }
    fn single_reach(&self) -> Option<SingleReach<'_>> {
        self.live("single_reach");
        self.0.single_reach()
    }
    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.live("check_reservation_report");
        self.0.check_reservation_report(bytes)
    }
    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.live("submit_reservation");
        // SAFETY: the caller satisfies `submit_reservation`'s preconditions for the unchanged arguments.
        unsafe { self.0.submit_reservation(token, command, memory) }
    }
    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        self.live("pick_completions");
        self.0.pick_completions(sink);
    }
    fn pick_arrived(&mut self, sink: &mut CompletionSink<'_>) -> usize {
        self.live("pick_arrived");
        self.0.pick_arrived(sink)
    }
    fn drained(&self) -> bool {
        self.live("drained");
        self.0.drained()
    }
    fn admit_medium(&mut self, gate: &crate::storage::Fenced) {
        self.live("admit_medium");
        self.0.admit_medium(gate);
    }
    fn quiesce(&mut self) -> QuiesceStatus {
        self.live("quiesce");
        self.0.quiesce()
    }
    fn service(&mut self) {
        self.live("service");
        self.0.service();
    }
    fn service_waits(&self) -> bool {
        self.live("service_waits");
        self.0.service_waits()
    }
    fn statistics_handle(&self) -> Option<StatisticsHandle> {
        self.live("statistics_handle");
        self.0.statistics_handle()
    }
    fn ring(&mut self) -> u32 {
        self.live("ring");
        self.0.ring()
    }
    fn lost(&self) -> bool {
        self.live("lost");
        self.0.lost()
    }
    fn loss_word(&self) -> Option<LossWord> {
        self.live("loss_word");
        self.0.loss_word()
    }
    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.live("attach_facts");
        self.0.attach_facts()
    }
    fn write_lane(&mut self, lane: Option<(u32, u64)>) {
        self.live("write_lane");
        self.0.write_lane(lane);
    }
}

#[test]
fn the_spent_wrapper_forwards_its_simulated_device_s_loss_and_word() {
    use super::loss_pairing::{Subject, reports};
    reports::<Spent<SimDisk>>(|| {
        let (disk, control) = sim(super::sim_tests::config(37, Mode::Direct));
        Subject::simulated(Spent(disk, false), control)
    });
}

/// The build's two halves: `planned` reads the driver through a borrow, charges the budget, takes the
/// reservation buffers and allocates the table's vectors, and `assembled` moves the driver and the plan into
/// the table and calls nothing. Over a driver whose every method unwinds once the plan stands, the assembly
/// still builds the table, and it allocates nothing on this thread: a caller that moved its driver out of its
/// own state for the assembly meets no unwind before the table holds the driver. The plan's charge is the
/// bytes the plan allocated, so the whole of the table's metadata stands ahead of the move; the table holds
/// both reservation buffers, and returns them to the arena as it drops, as a plan does that drops unassembled.
/// An assembly that read its driver again,
/// or that allocated the records, the free list or the completion scratch, fails here. The wrapper defines each
/// method the `Disk` trait declares, by the two sources' texts, so no call of the spent driver passes the
/// wrapper's check through a default of the trait.
#[test]
fn the_table_s_assembly_calls_no_method_of_its_driver_and_allocates_nothing() {
    // The names of the `fn` and `unsafe fn` items that open a line four blanks deep between the one `open` line
    // and the next line that holds a closing brace alone.
    let methods = |source: &'static str, open: &str| {
        assert_eq!(source.matches(open).count(), 1, "{open:?}");
        let from = source.find(open).unwrap() + open.len();
        let block = &source[from..from + source[from..].find("\n}\n").unwrap()];
        let items = block.lines().filter_map(|line| line.strip_prefix("    "));
        let items = items.map(|item| item.strip_prefix("unsafe ").unwrap_or(item));
        let named = items.filter_map(|item| item.strip_prefix("fn "));
        let names = named.filter_map(|rest| rest.split_once('('));
        let mut names: Vec<&str> = names.map(|(name, _)| name).collect();
        names.sort_unstable();
        names
    };
    let declared = methods(include_str!("disk.rs"), "\npub unsafe trait Disk {\n");
    let wrapped = "\nunsafe impl<D: Disk> Disk for Spent<D> {\n";
    let wrapped = methods(include_str!("table_charge_tests.rs"), wrapped);
    let defaulted = declared.contains(&"write_lane");
    assert!(defaulted, "premise: the trait is read to its last method");
    assert_eq!(wrapped, declared, "the wrapper's methods, then the trait's");
    let arena = arena();
    let unassembled = Spent(Reserving::default(), false);
    let plan = CommandTable::<Spent<Reserving>>::planned(
        &unassembled,
        &arena,
        4,
        &mut EngineBudget::new(usize::MAX),
    );
    let taken = arena.report(PoolKind::Reservation).free;
    drop(plan.unwrap());
    assert_eq!(
        (taken, arena.report(PoolKind::Reservation).free),
        (0, 2),
        "a plan holds both reservation buffers and returns them as it drops"
    );
    let mut disk = Spent(Reserving::default(), false);
    let mut budget = EngineBudget::new(usize::MAX);
    let (planned, charged, allocated) = instrument::charged(&mut budget, |budget| {
        CommandTable::<Spent<Reserving>>::planned(&disk, &arena, 4, budget)
    });
    let planned = planned.unwrap();
    disk.1 = true;
    let before = instrument::allocations();
    let table = CommandTable::assembled(disk, planned);
    let assembling = instrument::allocations() - before;
    let (report, held) = (table.report(), arena.report(PoolKind::Reservation).free);
    drop(table);
    assert_eq!(assembling, 0, "the assembly allocates nothing");
    assert_eq!(
        (report.depth, report.free_slots, held),
        (4, 4, 0),
        "the table stands at its depth with both reservation buffers"
    );
    one_charge_covers(4, charged, allocated);
    assert_eq!(
        arena.report(PoolKind::Reservation).free,
        2,
        "a dropped table returns its reservation buffers"
    );
}
