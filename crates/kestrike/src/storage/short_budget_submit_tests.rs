//! Each segment submit first debits the caller's budget for one write command, one operation and the
//! segment's aligned bytes; a short budget refuses `Budget` before the submit. A refused submit leaves its
//! buffer staged with the fill, copies nothing further, and leaves the set, the token map and the slot's
//! count as they were; the next `receive`, with or without new bytes, retries it first.
//!
//! Three scenes run over a `WritableFill` on the simulated disk, each once with a budget short of one
//! operation and once with a budget one byte short of the segment's aligned bytes:
//!   - `Later`: a record of three segments takes its whole payload under the short budget; the submit of
//!     segment 1, a later segment that fills in the middle of the stream, is refused.
//!   - `Header`: a record of one segment takes its whole payload; the submit of the header segment is refused.
//!   - `LongHeader`: a record of three segments whose budget funds the last later segment and is short for the
//!     header segment that follows it in the same call.
//!
//! After the refusal the same short budget is offered twice more, with the rest of the payload and with no
//! byte, and then a funded call follows. The control of each scene runs the same calls with funded budgets.
//! Every expected value comes from the scene's own arithmetic over the record's header length, the segment
//! length and the unit; the device's accepted writes are read from the simulated disk's capture.

use super::budget::{BudgetDimension, BudgetShort, WorkBudget};
use super::device::sim::Captured;
use super::device::{IO_UNIT, Operation};
use super::publish_tests::{TRIES, budget, key, refs};
use super::test_platform::TestPlatform;
use super::volume_fixture::{BUFFER, Device, ample_io, arena, settle};
use super::writable_tests::{bytes, reserve, wide};
use super::{ReceiveError, TableReport, WritableFill};

/// Bytes of one segment: the write command length of the fixture's volume, checked as a premise.
const SEGMENT: usize = BUFFER as usize;
/// A payload whose record is three segments: the header segment, one full later segment and a tail.
const LONG: usize = 2 * SEGMENT + 1000;
/// A payload whose record is one segment of one unit.
const SHORT: usize = 1000;
/// Bytes of a record's last segment in every scene: one unit, checked as a premise.
const TAIL: usize = IO_UNIT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scene {
    Later,
    Header,
    LongHeader,
}

/// What one call of `receive` returned and left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Call {
    result: Result<usize, ReceiveError>,
    /// Whether the fill reports that a submit the call made was refused.
    submit_refused: bool,
    /// `(operations_used, bytes_used)` of the call's budget since the scene created it.
    used: (usize, usize),
    /// Whether the call left the budget's remaining operations and bytes as it found them.
    budget_kept: bool,
    /// Payload bytes the fill holds after the call.
    received: u64,
    /// Whether the call left the command table's report, the slot's count and the set's submitted and
    /// outstanding units as it found them.
    state_kept: bool,
    /// Write commands the device accepted for the fill so far, in acceptance order: `(first byte, length)`
    /// on the device.
    writes: Vec<(u64, u64)>,
}

#[derive(Debug)]
struct Seen {
    segment: usize,
    header: usize,
    len_units: u32,
    /// The funded call before the scene's first judged call; `LongHeader` alone has one.
    primed: Option<Call>,
    calls: Vec<Call>,
    /// The published record reads back equal to the payload.
    reads_back: bool,
}

/// The write commands the device accepted after the first `skip` events of its capture.
fn writes(dev: &Device<'_, '_>, skip: usize) -> Vec<(u64, u64)> {
    let capture = dev.control.capture();
    assert!(!capture.overflow, "premise: the capture holds every event");
    capture.events[skip..]
        .iter()
        .filter_map(|event| match *event {
            Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } => Some((device.start(), device.end() - device.start())),
            _ => None,
        })
        .collect()
}

/// The command table's report, the slot's count, and the set's submitted and outstanding units.
fn state<'s, 'a>(
    dev: &Device<'s, 'a>,
    fill: &WritableFill<'s, 'a, TestPlatform>,
) -> (TableReport, usize, u32, u32) {
    let progress = fill.progress(&dev.volume);
    (
        dev.volume.table_report(),
        refs(fill.storage(), fill.id()),
        progress.submitted_units,
        progress.outstanding_units,
    )
}

/// Runs `receive` on `input` under `turn` and reports the call.
fn call<'s, 'a>(
    dev: &mut Device<'s, 'a>,
    fill: &mut WritableFill<'s, 'a, TestPlatform>,
    skip: usize,
    input: &[u8],
    turn: &mut WorkBudget,
) -> Call {
    let before = state(dev, fill);
    let left = (turn.operations_remaining(), turn.bytes_remaining());
    let result = fill.receive(&mut dev.volume, input, turn);
    Call {
        result,
        submit_refused: fill.submit_refused(),
        used: (turn.operations_used(), turn.bytes_used()),
        budget_kept: left == (turn.operations_remaining(), turn.bytes_remaining()),
        received: fill.received(),
        state_kept: before == state(dev, fill),
        writes: writes(dev, skip),
    }
}

/// The budget the scene's refused submit meets: no operation for it, or one byte less than its segment's
/// aligned bytes, after the tail segment `LongHeader` funds in the same call.
fn short_budget(scene: Scene, dimension: BudgetDimension) -> WorkBudget {
    let (funded, refused) = match scene {
        Scene::Later => ((0, 0), SEGMENT),
        Scene::Header => ((0, 0), IO_UNIT),
        Scene::LongHeader => ((1, TAIL), SEGMENT),
    };
    match dimension {
        BudgetDimension::Operations => WorkBudget::with_io(0, funded.0, usize::MAX),
        _ => WorkBudget::with_io(0, usize::MAX, funded.1 + refused - 1),
    }
}

fn payload_len(scene: Scene) -> usize {
    match scene {
        Scene::Header => SHORT,
        Scene::Later | Scene::LongHeader => LONG,
    }
}

/// Runs the scene's four calls: the first three under one budget, short in `short`'s dimension or funded
/// for the control, the fourth under a funded budget. The third call offers no byte; the others offer
/// every payload byte the fill has not taken.
fn run(scene: Scene, short: Option<BudgetDimension>) -> Seen {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let len = payload_len(scene);
    let payload = bytes(len, 5);
    let header = storage.record.layout(0, len as u32).header_bytes();
    let mut fill = reserve(&storage, &key(1), 0, len).unwrap();
    let skip = dev.control.capture().events.len();
    let primed = (scene == Scene::LongHeader).then(|| {
        call(
            &mut dev,
            &mut fill,
            skip,
            &payload[..len - 1],
            &mut ample_io(),
        )
    });
    let mut turn = match short {
        Some(dimension) => short_budget(scene, dimension),
        None => ample_io(),
    };
    let mut calls = Vec::new();
    for (empty, last) in [(false, false), (false, false), (true, false), (false, true)] {
        let at = if empty { len } else { fill.received() as usize };
        let mut fresh = ample_io();
        let turn = if last { &mut fresh } else { &mut turn };
        calls.push(call(&mut dev, &mut fill, skip, &payload[at..], turn));
    }
    let segment = dev.volume.segment_len();
    let len_units = fill.progress(&dev.volume).len_units;
    settle(&mut dev.volume, &dev.control);
    let reads_back = match fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget()) {
        Ok(lease) => dev.read(&lease) == payload,
        Err(_) => false,
    };
    Seen {
        segment,
        header,
        len_units,
        primed,
        calls,
        reads_back,
    }
}

/// Checks the premises of the scene's arithmetic and returns each segment's write command as
/// `(first byte, length)` from the record's first byte, in the order the fill submits them: the later
/// segments in order, the header's command last.
fn commands(scene: Scene, seen: &Seen) -> Vec<(u64, u64)> {
    assert_eq!(seen.segment, SEGMENT, "premise: a segment is one buffer");
    assert!(
        seen.header > 0 && seen.header + SHORT <= TAIL,
        "premise: the header and the last 1000 payload bytes fit one unit"
    );
    let units = (seen.header + payload_len(scene)).div_ceil(IO_UNIT);
    assert_eq!(
        seen.len_units as usize, units,
        "premise: the record's units"
    );
    let (segment, tail) = (SEGMENT as u64, TAIL as u64);
    match scene {
        Scene::Header => vec![(0, tail)],
        Scene::Later | Scene::LongHeader => {
            vec![(segment, segment), (2 * segment, tail), (0, segment)]
        }
    }
}

/// The operations and bytes the submits of `commands` debit: one operation and its aligned bytes each.
fn debit(commands: &[(u64, u64)]) -> (usize, usize) {
    (
        commands.len(),
        commands.iter().map(|command| command.1 as usize).sum(),
    )
}

/// The scene's calls with each write as an offset from the device byte of the record's first unit, which
/// is where the last write the device accepted starts when the header's command came last.
fn from_record(seen: &Seen) -> (Option<Call>, Vec<Call>) {
    let base = seen.calls[3].writes.last().map_or(0, |write| write.0);
    let offsets = |call: &Call| Call {
        writes: call
            .writes
            .iter()
            .map(|&(start, len)| (start.wrapping_sub(base), len))
            .collect(),
        ..call.clone()
    };
    (
        seen.primed.as_ref().map(offsets),
        seen.calls.iter().map(offsets).collect(),
    )
}

/// Judges one scene under a budget short in `dimension`.
fn refused(scene: Scene, dimension: BudgetDimension) {
    let seen = run(scene, Some(dimension));
    let commands = commands(scene, &seen);
    let (primed, calls) = from_record(&seen);
    let len = payload_len(scene);
    // `taken`: the bytes the first call under the short budget takes. `received`: the bytes the fill
    // holds when the refused submit stops it. `primed_by`: the commands the priming call submits.
    // `funded`: the commands the short budget funds before the one it refuses.
    let (taken, received, primed_by, funded) = match scene {
        Scene::Later => (2 * SEGMENT - seen.header, 2 * SEGMENT - seen.header, 0, 0),
        Scene::Header => (SHORT, SHORT, 0, 0),
        Scene::LongHeader => (1, LONG, 1, 1),
    };
    if scene == Scene::LongHeader {
        assert_eq!(
            primed.map(|primed| (primed.result, primed.writes)),
            Some((Ok(len - 1), commands[..primed_by].to_vec())),
            "premise: the priming call takes all but the last byte and submits segment 1 alone"
        );
    }
    let staged = primed_by + funded;
    let spent = debit(&commands[primed_by..staged]);
    assert_eq!(
        calls[0],
        Call {
            result: Ok(taken),
            submit_refused: true,
            used: spent,
            budget_kept: funded == 0,
            received: received as u64,
            state_kept: funded == 0,
            writes: commands[..staged].to_vec(),
        },
        "{scene:?}, short {dimension:?}: the refused submit debits and submits nothing, stays staged \
         and stops the copy"
    );
    let retried = Call {
        result: Err(ReceiveError::Budget(BudgetShort { dimension })),
        submit_refused: false,
        used: spent,
        budget_kept: true,
        received: received as u64,
        state_kept: true,
        writes: commands[..staged].to_vec(),
    };
    assert_eq!(
        calls[1], retried,
        "{scene:?}, short {dimension:?}: the next receive retries the staged submit first and \
         takes no byte"
    );
    assert_eq!(
        calls[2], retried,
        "{scene:?}, short {dimension:?}: a receive with no byte retries the staged submit"
    );
    assert_eq!(
        calls[3],
        Call {
            result: Ok(len - received),
            submit_refused: false,
            used: debit(&commands[staged..]),
            budget_kept: false,
            received: len as u64,
            state_kept: false,
            writes: commands.clone(),
        },
        "{scene:?}, short {dimension:?}: a funded receive submits the staged segment before any new \
         byte, the header's command last"
    );
    assert!(
        seen.reads_back,
        "{scene:?}, short {dimension:?}: the record publishes and reads back equal"
    );
}

#[unit_fixture]
/// Judges one scene's control: the same calls under funded budgets.
fn funded(scene: Scene) {
    let seen = run(scene, None);
    let commands = commands(scene, &seen);
    let (_, calls) = from_record(&seen);
    let len = payload_len(scene);
    let (taken, primed_by) = match scene {
        Scene::Later => (LONG, 0),
        Scene::Header => (SHORT, 0),
        Scene::LongHeader => (1, 1),
    };
    let spent = debit(&commands[primed_by..]);
    assert_eq!(
        calls[0],
        Call {
            result: Ok(taken),
            submit_refused: false,
            used: spent,
            budget_kept: false,
            received: len as u64,
            state_kept: false,
            writes: commands.clone(),
        },
        "{scene:?}: a funded call submits every segment, the header's command last"
    );
    let idle = Call {
        result: Ok(0),
        submit_refused: false,
        used: spent,
        budget_kept: true,
        received: len as u64,
        state_kept: true,
        writes: commands.clone(),
    };
    assert_eq!(calls[1], idle, "{scene:?}: nothing is staged for a retry");
    assert_eq!(calls[2], idle, "{scene:?}: nothing is staged for a retry");
    assert_eq!(
        calls[3],
        Call {
            used: (0, 0),
            ..idle
        },
        "{scene:?}: nothing is staged for a retry"
    );
    assert!(
        seen.reads_back,
        "{scene:?}: the record publishes and reads back equal"
    );
}

/// The refusal for a later segment that fills in the middle of the stream.
#[test]
fn a_short_budget_leaves_a_later_segment_staged_and_the_next_receive_retries_it_first() {
    refused(Scene::Later, BudgetDimension::Operations);
    refused(Scene::Later, BudgetDimension::Bytes);
}

/// The refusal for the header segment of a record of one segment.
#[test]
fn a_short_budget_leaves_the_header_segment_staged_and_the_next_receive_retries_it_first() {
    refused(Scene::Header, BudgetDimension::Operations);
    refused(Scene::Header, BudgetDimension::Bytes);
}

/// The refusal for the header segment that follows a funded later segment in the same call.
#[test]
fn a_budget_spent_on_the_last_later_segment_leaves_the_header_segment_staged() {
    refused(Scene::LongHeader, BudgetDimension::Operations);
    refused(Scene::LongHeader, BudgetDimension::Bytes);
}

/// The controls: the same calls under funded budgets submit every segment at once and stage nothing.
#[test]
fn funded_receives_submit_every_segment_and_stage_nothing() {
    funded(Scene::Later);
    funded(Scene::Header);
    funded(Scene::LongHeader);
}
