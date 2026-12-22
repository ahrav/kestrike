//! The right a fill's write set counts through every write interval.
//!
//! The in-flight write right: "while any command of a set is outstanding, the set holds
//! one right in its slot's count. The submit that finds nothing outstanding installs it first ... The
//! terminal that leaves nothing outstanding releases it".
//!
//! The scenario reserves one fill of three receive buffers of payload over the simulated disk, so its
//! record spans four write segments, and opens two write intervals on it:
//! - interval one: the receive that fills segment 1 submits one command; the device settles, the command
//!   reaches its terminal and nothing of the set is outstanding;
//! - interval two: the receive that fills segment 2 submits one command, the interval's first; the last
//!   receive submits the last segment and the header's.
//!
//! In the held run the interval's first command is held on the device while the other two reach their
//! terminals, the fill is aborted, storage service runs once and reservations are taken until one is
//! refused, which the volume's [`UNITS`] payload units make a refusal for want of units; those reservations
//! are then cancelled, so each extent returns at once and the last service has the fill's slot alone to act
//! on; then the command is released and the device settles. In the counterpart run nothing is held: the
//! second interval reaches its last terminal before the abort.
//!
//! The run reads the slot's count, the set's progress, the service report, the slot's state, the
//! reservations' extents, the refusal and the pool ledger's free units into a value. Every step from the
//! second interval's first submit on runs under `catch_unwind`, so a debug assertion of the system that
//! fires there is part of the value, and the fixtures are left undropped in that case. The judgments follow
//! the run. A test judges the first interval before it reads the second, and reads each value of the second
//! through `Run::took`, which names the panic of the step that unwound before that value was read.
//!
//! Judgments:
//! - the count is 0 before the first submit, 1 through interval one, 0 between the intervals, 1 from the
//!   second interval's first submit until its last terminal, and 0 after it;
//! - with the second interval's command held and the fill aborted, service returns nothing and holds the
//!   slot, no reservation overlaps the fill's extent, and the storage refuses the next reservation for want
//!   of units with fewer units free than the extent holds, so an extent returned early would have been
//!   granted in part wherever the allocator places a grant; after the last terminal service frees the slot;
//! - the counterpart, with nothing in flight at the abort: service returns the extent and frees the slot.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::ReserveError;
use super::budget::WorkBudget;
use super::device::IO_UNIT;
use super::owner::Storage;
use super::owner_fixture::write_tokens;
use super::publish_tests::key;
use super::tables::{SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use super::volume_fixture::{BUFFER, Device, ample_io, arena_with, settle, step};
use super::writable_tests::{bytes, partition, reserve, reserve_until_refused, wide_over};

/// Payload bytes of the fill: three receive buffers, so the record is four write segments.
const LEN: usize = 3 * BUFFER as usize;

/// Payload units of the run's volume: the fill's thirteen, one reservation of two and the clean reserve's one.
/// With the fill's extent held, the reservations therefore end for want of units behind the first grant, with the
/// reserve's unit alone left free: a second would charge two units beside that reserve. A smaller volume grants
/// none beside the held extent.
const UNITS: usize = 13 + 2 + 1;

/// The slot's count and the set's outstanding commands at one point of the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct At {
    count: usize,
    outstanding: u32,
}

/// What the run saw from the second interval's first submit on.
#[derive(Debug, Default)]
struct Second {
    /// After the interval's first submit, which the held run then holds.
    first_submit: Option<At>,
    /// After the last receive submitted the interval's other two commands.
    all_submitted: Option<At>,
    /// After every command the run does not hold reached its terminal.
    before_abort: Option<At>,
    /// Write commands the interval's two receives submitted.
    commands: [usize; 2],
    /// The slot's count and state after the abort.
    aborted: Option<(usize, SlotState)>,
    /// Service after the abort: obligations returned, slots held, and the slot's state after it.
    pass: Option<(usize, usize, SlotState)>,
    /// Reservations taken after that service, and whether one overlapped the fill's extent.
    reservations: Option<(usize, bool)>,
    /// Why the storage refused the next reservation, and the units the pool ledger counted free at that refusal.
    refused: Option<(ReserveError, usize)>,
    /// The service after the last terminal: obligations returned and slots held.
    last_pass: Option<(usize, usize)>,
    /// The slot's count after the last terminal, and its state after that service.
    ended: Option<(usize, SlotState)>,
}

#[derive(Debug)]
struct Run {
    held: bool,
    /// Units of the fill's extent.
    len_units: u32,
    /// The slot's count after the reservation, before any submit.
    reserved: usize,
    /// Write commands the first interval's receive submitted.
    first_commands: usize,
    /// After the first interval's submit and after its terminal.
    first: [At; 2],
    /// Units completed and submitted when the first interval ended.
    first_units: (u32, u32),
    second: Second,
    /// The panic message of a step from the second interval's first submit on, if one unwound.
    unwound: Option<String>,
}

impl Run {
    #[unit_fixture]
    /// A reading of the second interval. The run takes the readings in order and stops at the step that
    /// unwinds, so a reading is absent exactly when a step before it unwound: the failure names that panic,
    /// at the line of the reading.
    #[track_caller]
    fn took<T>(&self, reading: Option<T>) -> T {
        match reading {
            Some(reading) => reading,
            None => panic!(
                "a step of the second interval unwound before this reading: {:?}",
                self.unwound
            ),
        }
    }
}

fn count(storage: &Storage<TestPlatform>, slot: usize) -> usize {
    storage.live_pool().unwrap().refs(slot)
}

/// One fill of two write intervals; `held` holds the second interval's first command across the abort.
fn run(held: bool) -> Run {
    let storage = wide_over(4, 8, UNITS);
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
    let payload = bytes(LEN, 1);
    let header = storage.record.layout(0, LEN as u32).header_bytes();
    let mut fill = reserve(&storage, &key(1), 0, LEN).unwrap();
    let slot = fill.id().slot_index();
    let locator = storage.live_pool().unwrap().records()[slot].locator();
    let at = |fill: &super::WritableFill<'_, '_, TestPlatform>, dev: &Device<'_, '_>| At {
        count: count(&storage, slot),
        outstanding: fill.progress(&dev.volume).outstanding_commands,
    };
    let reserved = count(&storage, slot);

    // Interval one: the bytes that fill segment 1, then the terminal of its command.
    let cut = 2 * BUFFER as usize - header;
    let tokens = write_tokens(&dev.control).len();
    assert_eq!(
        fill.receive(&mut dev.volume, &payload[..cut], &mut ample_io()),
        Ok(cut),
        "premise: the fill takes the first interval's bytes"
    );
    let first_commands = write_tokens(&dev.control).len() - tokens;
    let submitted = at(&fill, &dev);
    settle(&mut dev.volume, &dev.control);
    let settled = at(&fill, &dev);
    let progress = fill.progress(&dev.volume);
    let first_units = (progress.completed_units, progress.submitted_units);

    // Interval two: the bytes that fill segment 2, then the rest.
    let mut second = Second::default();
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let next = cut + BUFFER as usize;
        let tokens = write_tokens(&dev.control).len();
        assert_eq!(
            fill.receive(&mut dev.volume, &payload[cut..next], &mut ample_io()),
            Ok(next - cut),
            "premise: the fill takes the bytes that fill segment 2"
        );
        let after = write_tokens(&dev.control);
        second.commands[0] = after.len() - tokens;
        second.first_submit = Some(at(&fill, &dev));
        let command = *after.last().expect("premise: a write command");
        if held {
            dev.control.hold(command);
        }
        assert_eq!(
            fill.receive(&mut dev.volume, &payload[next..], &mut ample_io()),
            Ok(LEN - next),
            "premise: the fill takes its last bytes"
        );
        second.commands[1] = write_tokens(&dev.control).len() - after.len();
        second.all_submitted = Some(at(&fill, &dev));
        // Every command but a held one reaches its terminal.
        let left = u32::from(held);
        let mut out = Vec::with_capacity(16);
        for _ in 0..64 {
            if fill.progress(&dev.volume).outstanding_commands == left {
                break;
            }
            step(&mut dev.volume, &dev.control, &mut out);
            out.clear();
        }
        second.before_abort = Some(at(&fill, &dev));

        fill.abort();
        let state =
            |storage: &Storage<TestPlatform>| storage.slot_state(SlotIndex(slot)).unwrap().0;
        second.aborted = Some((count(&storage, slot), state(&storage)));
        let pass = storage.service(&mut WorkBudget::new(1 << 12)).unwrap();
        second.pass = Some((pass.serviced, pass.held, state(&storage)));
        let (others, refusal) = reserve_until_refused(&storage);
        let overlap = others.iter().any(|other| {
            let taken = other.locator();
            taken.start_unit() < locator.start_unit() + u64::from(locator.len_units())
                && locator.start_unit() < taken.start_unit() + u64::from(taken.len_units())
        });
        second.reservations = Some((others.len(), overlap));
        second.refused = Some((refusal, partition(&storage).0.free / IO_UNIT));
        // A dropped reservation is retired for service to return; a cancelled one returns here.
        for other in others {
            other
                .cancel()
                .expect("premise: a reservation nothing wrote rolls back");
        }

        dev.control.release(command);
        settle(&mut dev.volume, &dev.control);
        let last = count(&storage, slot);
        let pass = storage.service(&mut WorkBudget::new(1 << 12)).unwrap();
        second.last_pass = Some((pass.serviced, pass.held));
        second.ended = Some((last, state(&storage)));
    }));
    let unwound = outcome.err().map(|panic| {
        panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
            .unwrap_or_else(|| "a panic without a message".to_owned())
    });
    let len_units = locator.len_units();
    if unwound.is_some() {
        // A step unwound with the fill's commands in an unknown state: leave the fixtures undropped,
        // so their disposal adds no second failure to the one recorded.
        std::mem::forget(dev);
        std::mem::forget(buffers);
        std::mem::forget(storage);
    }
    Run {
        held,
        len_units,
        reserved,
        first_commands,
        first: [submitted, settled],
        first_units,
        second,
        unwound,
    }
}

#[unit_fixture]
/// The first interval's premises: it was one write command, and it ended with nothing outstanding and
/// part of the record still to submit.
fn first_premises(run: &Run) {
    assert_eq!(
        run.first_commands, 1,
        "premise: the first interval is one write command"
    );
    assert_eq!(
        run.first[0].outstanding, 1,
        "premise: the first interval's command is outstanding after its submit"
    );
    assert_eq!(
        run.first[1].outstanding, 0,
        "premise: the first interval ended, nothing of the set is outstanding"
    );
    let (completed, submitted) = run.first_units;
    assert!(
        0 < completed && completed == submitted && submitted < run.len_units,
        "premise: the first interval wrote part of the record and no more: {completed} completed, {submitted} submitted of {}",
        run.len_units
    );
}

#[unit_fixture]
/// The second interval's premises: its first submit returned, as one write command that is outstanding.
fn second_premises(run: &Run) {
    let opened = run.took(run.second.first_submit);
    assert_eq!(
        run.second.commands[0], 1,
        "premise: the second interval opens with one write command"
    );
    assert_eq!(
        opened.outstanding, 1,
        "premise: the second interval's first command is outstanding after its submit"
    );
}

#[unit_fixture]
/// The held run's reservations, judged from readings the run took while the grants were held: the storage
/// granted a reservation beside the fill's extent, none shares a unit with it, the storage refused the next one
/// for want of units, and the pool ledger counted fewer units free than the extent holds.
fn held_reservations(run: &Run) {
    let second = &run.second;
    let (taken, overlap) = run.took(second.reservations);
    assert!(
        taken > 0,
        "premise: the storage grants reservations beside the held extent"
    );
    assert!(
        !overlap,
        "a reservation received the extent under a write in flight"
    );
    let (refusal, free) = run.took(second.refused);
    assert_eq!(
        refusal,
        ReserveError::CleanReserve,
        "the storage refuses the next reservation for want of free units"
    );
    assert!(
        free < run.len_units as usize,
        "fewer units stay free than the held extent holds: {free} free, {} held",
        run.len_units
    );
}

/// The slot counts the set's right through the first interval, not between the intervals, and again
/// from the second interval's first submit until its last terminal. Behind those counts the held run's
/// reservations are judged as [`held_reservations`] states.
#[test]
fn the_slot_counts_one_right_from_the_second_intervals_first_submit_to_its_last_terminal() {
    let run = run(true);
    first_premises(&run);
    assert_eq!(run.reserved, 0, "no right before the first submit");
    assert_eq!(
        run.first[0].count, 1,
        "the first interval's submit installs the right"
    );
    assert_eq!(
        run.first[1].count, 0,
        "the first interval's last terminal releases the right"
    );
    second_premises(&run);
    let second = &run.second;
    assert_eq!(
        run.took(second.first_submit).count,
        1,
        "the second interval's first submit installs the right again"
    );
    let all_submitted = run.took(second.all_submitted);
    assert_eq!(
        second.commands[1], 2,
        "premise: the last receive submits the last segment and the header's"
    );
    assert_eq!(
        all_submitted,
        At {
            count: 1,
            outstanding: 3
        },
        "three commands outstanding count one right"
    );
    assert_eq!(
        run.took(second.before_abort),
        At {
            count: 1,
            outstanding: 1
        },
        "the right stays counted while the held command is outstanding"
    );
    assert_eq!(
        run.took(second.aborted).0,
        1,
        "the abort of the fill leaves the right of its outstanding command counted"
    );
    assert_eq!(run.unwound, None, "no step of the second interval unwinds");
    assert_eq!(
        run.took(second.ended).0,
        0,
        "the second interval's last terminal releases the right"
    );
    held_reservations(&run);
}

/// With the second interval's command held and the fill aborted, service returns nothing, no reservation
/// overlaps the fill's extent and the storage refuses the next one for want of units, with fewer units free
/// than the extent holds; the last terminal lets service free the slot.
#[test]
fn an_aborted_fill_keeps_its_extent_while_a_second_interval_command_is_in_flight() {
    let run = run(true);
    first_premises(&run);
    second_premises(&run);
    let second = &run.second;
    assert_eq!(
        run.took(second.before_abort).outstanding,
        1,
        "premise: one command of the second interval is in flight at the abort"
    );
    let (_, state) = run.took(second.aborted);
    assert_ne!(
        state,
        SlotState::Free,
        "the aborted fill's slot is not free under its write"
    );
    let (serviced, held, state) = run.took(second.pass);
    assert_eq!(
        (serviced, held),
        (0, 1),
        "service returns nothing and holds the slot whose write is in flight"
    );
    assert_ne!(
        state,
        SlotState::Free,
        "service leaves the slot whose write is in flight"
    );
    held_reservations(&run);
    assert_eq!(run.unwound, None, "no step of the second interval unwinds");
    assert_eq!(
        run.took(second.last_pass),
        (1, 0),
        "the service after the last terminal returns the fill's extent and nothing else"
    );
    assert_eq!(
        run.took(second.ended),
        (0, SlotState::Free),
        "after the last terminal the right is released and service frees the slot"
    );
}

/// The counterpart: the same fill and the same two intervals with no command held. The second interval
/// reaches its last terminal before the abort, so the count is zero and service returns the extent.
#[test]
fn an_aborted_fill_with_nothing_in_flight_returns_its_extent() {
    let run = run(false);
    first_premises(&run);
    second_premises(&run);
    assert!(!run.held);
    let second = &run.second;
    assert_eq!(
        run.took(second.first_submit).count,
        1,
        "the second interval's first submit installs the right again"
    );
    assert_eq!(
        run.took(second.before_abort),
        At {
            count: 0,
            outstanding: 0
        },
        "the second interval's last terminal releases the right"
    );
    let (serviced, held, state) = run.took(second.pass);
    assert_eq!(
        (serviced, held, state),
        (1, 0, SlotState::Free),
        "service returns the extent of an aborted fill with nothing in flight"
    );
    assert_eq!(run.unwound, None, "no step of the second interval unwinds");
    assert_eq!(
        run.took(second.last_pass),
        (0, 0),
        "the last service finds nothing to return: the first service returned the fill's extent and every reservation after it was cancelled"
    );
    assert_eq!(
        run.took(second.ended),
        (0, SlotState::Free),
        "the slot stays free with no right counted"
    );
}
