//! The two samples of a span's suffix log, their tries and the gate.

use super::super::gated::owner::BOUNDS;
use super::log::{Moved, Sample, Sampling, TURNS, gate};
use super::sizing::{Plan, RECORD};
use super::sizing_tests::small;
use crate::failover::records::Suffix;
use crate::net::ownership::Shard;
use crate::storage::CaptureError;
use crate::storage::recovery::delta::UNIT_LEN;

pub(super) const SESSION: u64 = 7;

/// A log of [`SESSION`] that starts at block 100, with its certified end, its durable end, its head and its reserved end.
pub(super) fn sample((certified, durable, head, end): (u64, u64, u64, u64)) -> Sample {
    Sample {
        recorded: Suffix {
            session: SESSION,
            start: 100,
            certified,
            end,
        },
        open: true,
        head,
        durable,
    }
}

/// A sample reads each end of the log that its storage holds, through a log whose ends all differ: three blocks sealed
/// behind the start at 100, two of them durable, one certified, and 64 reserved. It leaves the log as it stood. A storage
/// whose log never opened gives the session 0. A try under a held mutex reads nothing.
#[test]
fn a_sample_reads_each_end_of_the_storage_s_log_and_changes_none() {
    let shape = small(4, &[(0, 8_076)], RECORD).unwrap();
    let plan = Plan::new(&shape, &[4], 8, 2).unwrap();
    let storage = plan.storage().unwrap();
    assert_eq!(Sample::read(&storage).unwrap().recorded.session, 0);
    let shard = Shard::new(1).unwrap();
    let suffix = sample((100, 100, 100, 164)).recorded;
    let open = |log: &mut crate::storage::recovery::suffix::SuffixLog| {
        let crc = crate::storage::record::Crc32c::detect();
        log.open((crc, shard), (BOUNDS.limits, &plan.layout), suffix, 0)
    };
    assert_eq!(storage.with_suffix(open), Ok(true));
    for now in 1..=3 {
        storage.probe_append(now).unwrap().unwrap();
        storage.with_suffix(|log| log.seal_cut()).unwrap();
    }
    let drained = storage.with_suffix(|log| {
        for _ in 0..2 {
            let lsn = log.take(&mut [0; UNIT_LEN]).unwrap();
            log.written(lsn);
        }
        log.certified(101);
    });
    assert_eq!(drained, Ok(()));
    let stands = sample((101, 102, 103, 164));
    assert_eq!(Sample::read(&storage), Ok(stands));
    let held = storage.with_suffix(|_| Sample::read(&storage));
    assert_eq!(held, Ok(Err(CaptureError::Unavailable)));
    assert_eq!(Sample::read(&storage), Ok(stands));
    // A close keeps the log's session and every end of it.
    assert_eq!(storage.with_suffix(|log| log.close()), Ok(()));
    let closed = Sample {
        open: false,
        ..stands
    };
    assert_eq!(Sample::read(&storage), Ok(closed));
}

/// A sample is tried again at each later turn whose try finds the mutex held, 1,024 of them. The try of the last one can
/// still read it. Where that one fails as well the sample stays unread. An answer that is the storage's last ends the
/// sample at once.
#[test]
fn a_held_sample_is_tried_at_1024_later_turns_and_at_no_further_one() {
    const HELD: Result<Sample, CaptureError> = Err(CaptureError::Unavailable);
    let read = Ok(sample((100, 100, 100, 164)));
    let behind = |held: u32| {
        let mut sampling = Sampling::default();
        for turn in 0..held {
            assert!(!sampling.turn(HELD), "turn {turn}");
        }
        sampling
    };
    for held in [0, 1, 1_024] {
        let mut sampling = behind(held);
        assert!(sampling.turn(read));
        assert_eq!((sampling.sample(), sampling.held), (read.ok(), held));
    }
    let mut stuck = behind(1_024);
    assert!(stuck.turn(HELD));
    assert_eq!((stuck.sample(), stuck.held), (None, 1_025));
    assert_eq!(TURNS, 1_024);
    let mut closed = Sampling::default();
    assert!(closed.turn(Err(CaptureError::Closed)));
    assert_eq!((closed.sample(), closed.held), (None, 0));
}

/// The gate passes over a log of the tenure whose closing certified end stands two blocks or more above the opening head,
/// and gives the blocks by which each end moved. The reserved end can stand still, and a certified end three blocks above
/// passes as well. Each other pair is held back under its own word:
///
/// - `unread`: one of the samples was not read.
/// - `another`: the samples differ in the session or in the start, or both are of another tenure's log or of one that never
///   opened.
/// - `closed`: the log admitted no record at one of the two instants, though it keeps its session and its ends.
/// - `crossed`: one sample's own ends contradict one another. A log certifies no block that is not durable, holds none as
///   durable that it did not seal, and seals none past its reserved end.
/// - `back`: one of the four ends reads lower at the close.
/// - `idle`: the closing certified end stands one block above the opening head, or the log did not move at all.
///
/// The log's movement is a figure of one log between two readings, so the first four words leave none.
#[test]
fn the_gate_passes_over_one_log_of_the_tenure_that_was_certified_two_blocks_past_the_opening_head()
{
    let opening = sample((110, 118, 120, 184));
    let closing = sample((122, 125, 126, 190));
    let word = |opening, closing| gate(SESSION, (Some(opening), Some(closing)));
    let moved = Moved {
        certified: 12,
        reserved: 6,
        head: 6,
        durable: 7,
    };
    assert_eq!(word(opening, closing), Ok(moved));
    let still = sample((122, 125, 126, 184));
    assert_eq!(
        word(opening, still),
        Ok(Moved {
            reserved: 0,
            ..moved
        })
    );

    assert_eq!(gate(SESSION, (None, Some(closing))), Err("unread"));
    assert_eq!(gate(SESSION, (Some(opening), None)), Err("unread"));

    let logged = |sample: Sample, (session, start)| Sample {
        recorded: Suffix {
            session,
            start,
            ..sample.recorded
        },
        ..sample
    };
    for (first, second) in [
        ((SESSION, 100), (8, 100)),
        ((SESSION, 100), (SESSION, 101)),
        ((8, 100), (8, 100)),
        ((0, 100), (0, 100)),
    ] {
        let pair = (logged(opening, first), logged(closing, second));
        assert_eq!(word(pair.0, pair.1), Err("another"), "{first:?} {second:?}");
    }
    let unopened = (logged(opening, (0, 100)), logged(closing, (0, 100)));
    let none = gate(0, (Some(unopened.0), Some(unopened.1)));
    assert_eq!(none, Err("another"));

    let above = sample((123, 125, 126, 190));
    assert_eq!(word(opening, above).map(|moved| moved.certified), Ok(13));

    let closed = |sample: Sample| Sample {
        open: false,
        ..sample
    };
    assert_eq!(word(closed(opening), closing), Err("closed"));
    assert_eq!(word(opening, closed(closing)), Err("closed"));

    // At the close each of the four ends stands no lower than at the opening, and the first stands two blocks above its head.
    for crossed in [
        (122, 120, 120, 190),
        (122, 127, 126, 190),
        (122, 125, 191, 190),
    ] {
        assert_eq!(
            word(opening, sample(crossed)),
            Err("crossed"),
            "{crossed:?}"
        );
    }
    // The log starts at block 100.
    for crossed in [(99, 118, 120, 184), (110, 109, 120, 184)] {
        assert_eq!(
            word(sample(crossed), closing),
            Err("crossed"),
            "{crossed:?}"
        );
    }

    for (first, second) in [
        ((123, 124, 124, 184), (122, 125, 126, 190)),
        ((110, 126, 126, 184), (122, 125, 126, 190)),
        ((110, 118, 120, 191), (122, 125, 126, 190)),
        ((110, 118, 120, 184), (117, 118, 119, 190)),
    ] {
        assert_eq!(
            word(sample(first), sample(second)),
            Err("back"),
            "{first:?}"
        );
    }

    let one = sample((121, 125, 126, 190));
    assert_eq!(word(opening, one), Err("idle"));
    assert_eq!(word(opening, opening), Err("idle"));
}
