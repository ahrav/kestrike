//! If a loss query unwinds under the arm, the volume loses readiness. The arm leaves the volume lost in that case and when the driver's quiesce unwinds in `close`. If a pick unwinds after pushing its terminal, the volume retains that terminal.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::device::sim::{QuiesceMode, Unwind};
use super::super::device::{Admission, QuiesceProgress, Quiesced, Released};
use super::super::readiness::State;
use super::volume_tests::{
    CHUNK, SESSION, TICK, arena, attach, last_submitted, place, record, storage,
};
use super::{ReadEvent, ReadOp, ReadRefusal, ReadStatus};

fn events(out: &mut Vec<ReadEvent<'_>>) -> Vec<(ReadOp, Option<ReadStatus>)> {
    out.drain(..)
        .map(|event| match event {
            ReadEvent::Done { op, status, .. } => (op, Some(status)),
            ReadEvent::Chunk { op, .. } => (op, None),
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Site {
    IsLost,
    Close,
    Service,
    Housekeeping,
}

/// When a loss query unwinds on a live device, the volume arm alone carries the loss. The loss persists after `close` returns `Quiesced::AllReturned`.
#[test]
fn a_driver_call_or_loss_query_that_unwinds_under_the_arm_leaves_the_volume_lost_with_readiness_withdrawn()
 {
    for site in [Site::IsLost, Site::Close, Site::Service, Site::Housekeeping] {
        for unwinds in [true, false] {
            let row = format!("{site:?}, unwinds {unwinds}");
            let storage = storage(1);
            let arena = arena();
            let (mut volume, control) = attach(&storage, &arena, TICK);
            let ready = volume.readiness();
            let at = match site {
                Site::Housekeeping => Unwind::Service,
                Site::IsLost | Site::Close | Site::Service => Unwind::LossQuery,
            };
            if unwinds {
                control.unwind_next(Some(at));
            }
            let queries = control.loss_queries();
            let called = catch_unwind(AssertUnwindSafe(|| match site {
                Site::IsLost => _ = volume.is_lost(),
                Site::Close => _ = volume.close(),
                Site::Service | Site::Housekeeping => volume.service_disk(),
            }));
            assert_eq!(
                (called.is_err(), control.gone()),
                (unwinds, false),
                "premise: {row}: the call unwound where it was scripted to, on a live device"
            );
            if unwinds {
                assert_eq!(
                    control.loss_queries() - queries,
                    usize::from(at == Unwind::LossQuery),
                    "premise: {row}: the call unwound in its first loss query, or in the driver's housekeeping ahead of any"
                );
            }
            assert!(
                !volume.table.recorded_loss(),
                "premise: {row}: the table recorded no loss"
            );
            let readiness = match (site, unwinds) {
                (_, true) => State::Withheld,
                (Site::Close, false) => State::Closed,
                (_, false) => ready,
            };
            assert_eq!(
                volume.readiness(),
                readiness,
                "{row}: the readiness the call leaves, withdrawn where it unwound"
            );
            if unwinds {
                let queries = control.loss_queries();
                volume.service_disk();
                assert_eq!(
                    control.loss_queries() - queries,
                    1,
                    "premise: {row}: a later housekeeping call returns behind its loss query on the live device"
                );
            }
            assert_eq!(
                volume.is_lost(),
                unwinds,
                "{row}: the arm the unwound call left set reads the volume lost, behind a later armed call that returned"
            );
            control.set_quiesce(QuiesceMode::Reset);
            assert_eq!(
                volume.close(),
                QuiesceProgress::Quiesced(Quiesced::AllReturned),
                "{row}"
            );
            assert_eq!(
                volume.is_lost(),
                unwinds,
                "{row}: the loss outlives the close"
            );
            drop(volume);
            assert!(arena.release().is_ok(), "{row}");
        }
    }
}

#[test]
fn a_quiesce_that_unwinds_inside_close_leaves_the_volume_lost_by_the_arm_alone() {
    for at in [Some(Unwind::Quiesce), None] {
        let row = format!("unwind at {at:?}");
        let storage = storage(1);
        let arena = arena();
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let record = record(0, 0, CHUNK, SESSION, 36);
        place(&storage, &control, &record);
        let op = volume.read_raw(&record.read, u64::MAX).expect("admitted");
        control.hold(last_submitted(&control));
        control.unwind_next(at);
        let closed = catch_unwind(AssertUnwindSafe(|| volume.close()));
        assert_eq!(
            (closed.is_err(), control.gone()),
            (at.is_some(), false),
            "premise: {row}: the driver's quiesce unwound where scripted, on a live device"
        );
        let table = volume.table_report();
        assert_eq!(
            (volume.table.recorded_loss(), table.admission, table.pending),
            (false, Admission::Closed, 1),
            "premise: {row}: the table recorded no loss, closed its admission and holds the read's command"
        );
        assert_eq!(
            (volume.readiness(), volume.is_lost()),
            (State::Closed, at.is_some()),
            "{row}: the close applied ahead of its quiesce stands, and the arm left set reads the volume lost"
        );
        let refusal = if at.is_some() {
            ReadRefusal::Lost
        } else {
            ReadRefusal::Closed
        };
        assert_eq!(
            volume.read_raw(&record.read, u64::MAX).err(),
            Some(refusal),
            "{row}: a lost volume refuses a read Lost ahead of Closed"
        );
        control.set_quiesce(QuiesceMode::Reset);
        assert_eq!(
            volume.close(),
            QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
            "{row}"
        );
        let mut out = Vec::with_capacity(4);
        volume.poll_storage(0, &mut out);
        let ended = if at.is_some() {
            ReadStatus::Lost
        } else {
            ReadStatus::Quiesced
        };
        assert_eq!(
            events(&mut out),
            [(op, Some(ended))],
            "{row}: the held read ends once at the proven stop, with no chunk out"
        );
        assert_eq!(
            volume.release().map_err(|_| ()),
            Ok(Quiesced::DeviceStopped),
            "{row}"
        );
        drop(out);
        assert_eq!(
            arena.release().map_err(|_| ()),
            Ok(Released::Complete),
            "{row}"
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    Storage,
    Terminals,
    Close,
}

#[test]
fn a_pick_that_pushes_its_terminal_and_then_unwinds_hands_the_terminal_to_the_volume() {
    for (entry, at) in [
        (Entry::Storage, Unwind::Pushed),
        (Entry::Storage, Unwind::LossQuery),
        (Entry::Terminals, Unwind::Pushed),
        (Entry::Terminals, Unwind::LossQuery),
        (Entry::Close, Unwind::Pushed),
    ] {
        let row = format!("{entry:?}, unwind at {at:?}");
        let storage = storage(1);
        let arena = arena();
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let record = record(0, 0, CHUNK, SESSION, 36);
        place(&storage, &control, &record);
        let op = volume.read_raw(&record.read, u64::MAX).expect("admitted");
        control.tick(64);
        assert_eq!(
            volume.table_report().pending,
            1,
            "premise: {row}: the read's command is outstanding with its completion posted"
        );
        control.unwind_next(Some(at));
        let mut out = Vec::with_capacity(4);
        let polled = catch_unwind(AssertUnwindSafe(|| match entry {
            Entry::Storage => _ = volume.poll_storage(0, &mut out),
            Entry::Terminals => volume.poll_terminals(0, &out),
            Entry::Close => _ = volume.close(),
        }));
        assert_eq!(
            (polled.is_err(), out.len(), control.gone()),
            (true, 0, false),
            "premise: {row}: the call unwound behind the pick, with no event out, on a live device"
        );
        let table = volume.table_report();
        assert_eq!(
            (
                table.pending,
                table.stale,
                volume.table.recorded_loss(),
                volume.is_lost()
            ),
            (0, 0, true, true),
            "{row}: the table delivered the terminal the pick pushed, counted nothing stale and recorded the loss before the unwind resumed"
        );
        volume.poll_storage(0, &mut out);
        assert_eq!(
            (
                events(&mut out),
                volume.report().stale,
                volume.table_report().stale
            ),
            (vec![(op, Some(ReadStatus::Lost))], 0, 0),
            "{row}: the next tick applies the delivered terminal and ends the read Lost once, ahead of any stop and with no chunk out, and no pick reports a completion stale"
        );
        control.set_quiesce(QuiesceMode::Reset);
        assert!(
            matches!(volume.close(), QuiesceProgress::Quiesced(_)),
            "{row}"
        );
        assert!(volume.release().is_ok(), "{row}");
        drop(out);
        assert!(arena.release().is_ok(), "{row}");
    }
}
