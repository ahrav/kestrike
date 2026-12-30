//! A fill is ready only when every unit of its record completed, not when every unit was
//! submitted. Over the simulated disk a fill of a 33,768-byte body receives its whole payload
//! in one call, so every unit is submitted. The record's first write command, a full buffer of
//! four units, is held before its terminal and the device runs until that command alone is
//! outstanding. While it is held the fill is not ready and its publication is refused
//! `Incomplete` with the index unchanged; once it is released and completes the same fill is
//! ready and publishes. The same steps with no hold end ready and published.

use super::FillPublishError;
use super::device::IO_UNIT;
use super::owner::Storage;
use super::owner_fixture::write_tokens;
use super::publish_tests::{TRIES, budget, candidates, key, report};
use super::test_platform::TestPlatform;
use super::volume::SAMPLE_ASKS;
use super::volume_fixture::{BUFFER, Device, ample_io, arena_with, settle, step};
use super::writable_tests::{bytes, reserve, wide};
use crate::index::Key;

/// The body: two full buffers and a part of a third, so the record takes several write commands.
const BODY: usize = 2 * BUFFER as usize + 1000;
/// Units of the held command: one whole buffer.
const HELD_UNITS: u32 = BUFFER / IO_UNIT as u32;
/// Device steps after the hold, enough for every command that is not held to reach its terminal.
const STEPS: usize = 8;

/// A write set's counts, copied out of `WritableFill::progress`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Counts {
    len: u32,
    submitted: u32,
    completed: u32,
    failed: bool,
    outstanding_units: u32,
    outstanding_commands: u32,
}

/// What publication showed: the refusal, if any, and the key's candidates, the shard's visible objects and
/// whether the shard's sequence is the one read before the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Published {
    refusal: Option<FillPublishError>,
    candidates: usize,
    visible: usize,
    sequence_kept: bool,
}

/// What one run showed.
#[derive(Debug)]
struct Shown {
    /// Bytes the one `receive` call took.
    received: Result<usize, super::ReceiveError>,
    /// The counts after the device ran `STEPS` steps with the first command held, or not held.
    stepped: Counts,
    ready_stepped: bool,
    /// Publication attempted at that point, when the run asks for it.
    early: Option<Published>,
    /// The counts and readiness after the hold ended and the device settled, when the fill was kept.
    settled: Option<(Counts, bool)>,
    /// Publication after the device settled, when the fill was kept.
    late: Option<Published>,
}

type Fill<'s, 'a> = super::WritableFill<'s, 'a, TestPlatform>;

fn counts<'s, 'a>(fill: &Fill<'s, 'a>, dev: &Device<'s, 'a>) -> Counts {
    let progress = fill.progress(&dev.volume);
    Counts {
        len: progress.len_units,
        submitted: progress.submitted_units,
        completed: progress.completed_units,
        failed: progress.failed,
        outstanding_units: progress.outstanding_units,
        outstanding_commands: progress.outstanding_commands,
    }
}

/// Publishes `fill` and reads the index of `storage` for `k` after the call.
fn publish<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    fill: Fill<'s, 'a>,
    dev: &mut Device<'s, 'a>,
    k: &Key,
) -> Published {
    let sequence = report(storage, 0).sequence;
    let published = fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget());
    let refusal = published.as_ref().err().copied();
    drop(published);
    Published {
        refusal,
        candidates: candidates(storage, k).len(),
        visible: report(storage, 0).visible,
        sequence_kept: report(storage, 0).sequence == sequence,
    }
}

/// One run: the fill receives its whole payload, the record's first write command is held when `hold`, the
/// device runs `STEPS` steps, the fill is published there when `publish_early`, the hold ends, the device
/// settles, and a fill that was kept is published.
fn run(hold: bool, publish_early: bool) -> Shown {
    let storage = wide(8, 8);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    let k = key(1);
    let mut fill = reserve(&storage, &k, 0, BODY).unwrap();
    let before = write_tokens(&dev.control).len();
    let received = fill.receive(&mut dev.volume, &bytes(BODY, 7), &mut ample_io());
    let first = write_tokens(&dev.control)[before];
    if hold {
        dev.control.hold(first);
    }
    let mut out = Vec::with_capacity(16);
    for _ in 0..STEPS {
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    let stepped = counts(&fill, &dev);
    let ready_stepped = fill.is_ready(&dev.volume);
    let (early, fill) = if publish_early {
        (Some(publish(&storage, fill, &mut dev, &k)), None)
    } else {
        (None, Some(fill))
    };
    if hold {
        dev.control.release(first);
    }
    settle(&mut dev.volume, &dev.control);
    let settled = fill
        .as_ref()
        .map(|fill| (counts(fill, &dev), fill.is_ready(&dev.volume)));
    let late = fill.map(|fill| publish(&storage, fill, &mut dev, &k));
    Shown {
        received,
        stepped,
        ready_stepped,
        early,
        settled,
        late,
    }
}

/// The premises of a run whose first write command is held: the whole payload was taken, every unit of the
/// record is submitted, and the held command alone, one whole buffer, has no terminal.
fn held_premises(shown: &Shown) {
    assert_eq!(
        shown.received,
        Ok(BODY),
        "premise: one receive call takes the whole payload"
    );
    let at = shown.stepped;
    assert!(
        at.len as usize >= BODY.div_ceil(IO_UNIT),
        "premise: the record spans at least the body's units: {at:?}"
    );
    assert_eq!(
        at.submitted, at.len,
        "premise: every unit is submitted: {at:?}"
    );
    assert_eq!(
        (at.outstanding_commands, at.outstanding_units),
        (1, HELD_UNITS),
        "premise: the held command alone is outstanding: {at:?}"
    );
    assert_eq!(
        at.completed,
        at.len - HELD_UNITS,
        "premise: every unit but the held command's completed: {at:?}"
    );
    assert!(!at.failed, "premise: no command failed: {at:?}");
}

/// The fill published and its key became visible.
fn published(late: Option<Published>) {
    let late = late.expect("the fill was kept for publication");
    assert_eq!(late.refusal, None, "a ready fill publishes: {late:?}");
    assert_eq!(
        (late.candidates, late.visible),
        (1, 1),
        "the publication made the key visible: {late:?}"
    );
}

#[test]
fn a_fill_whose_every_unit_is_submitted_is_not_ready_until_its_held_command_completes() {
    let shown = run(true, false);
    held_premises(&shown);
    // every unit reached a successful terminal and none failed: the precondition for publishing
    // the record. Four submitted units have no terminal here.
    assert!(
        !shown.ready_stepped,
        "a fill with {HELD_UNITS} submitted units that have no terminal is ready: {:?}",
        shown.stepped
    );
    let (settled, ready) = shown.settled.expect("the fill was kept");
    assert_eq!(
        (
            settled.completed,
            settled.outstanding_commands,
            settled.failed
        ),
        (settled.len, 0, false),
        "the released command completed: {settled:?}"
    );
    assert!(
        ready,
        "a fill whose every unit completed is ready: {settled:?}"
    );
    published(shown.late);
}

#[test]
fn publishing_while_a_command_is_held_refuses_incomplete_and_leaves_the_index_unchanged() {
    let shown = run(true, true);
    held_premises(&shown);
    let early = shown
        .early
        .expect("the run publishes while the command is held");
    assert_eq!(
        early.refusal,
        Some(FillPublishError::Incomplete),
        "publication of a fill with {HELD_UNITS} units that have no terminal: {early:?}"
    );
    assert_eq!(
        (early.candidates, early.visible, early.sequence_kept),
        (0, 0, true),
        "the refused publication left the index as it was: {early:?}"
    );
    assert!(
        shown.settled.is_none() && shown.late.is_none(),
        "the refusal consumed the fill"
    );
}

#[test]
fn the_same_fill_with_no_command_held_is_ready_and_publishes() {
    let shown = run(false, false);
    assert_eq!(
        shown.received,
        Ok(BODY),
        "premise: one receive call takes the whole payload"
    );
    let at = shown.stepped;
    assert_eq!(
        (
            at.submitted,
            at.completed,
            at.outstanding_commands,
            at.failed
        ),
        (at.len, at.len, 0, false),
        "with no command held every unit completes within the same steps: {at:?}"
    );
    assert!(
        shown.ready_stepped,
        "a fill whose every unit completed is ready: {at:?}"
    );
    assert!(shown.early.is_none());
    let (settled, ready) = shown.settled.expect("the fill was kept");
    assert!(
        ready && settled == at,
        "settling changes nothing: {settled:?}"
    );
    published(shown.late);
}

#[test]
fn a_fill_with_a_write_out_asks_no_authority_and_a_token_that_stops_behind_its_writes_ends_ready() {
    let storage = wide(8, 8);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    let time = std::rc::Rc::new(std::cell::Cell::new(0));
    let clock = super::volume_fixture::ServingTime(std::rc::Rc::clone(&time));
    dev.volume.set_serving_clock(Box::new(clock));
    let k = key(1);
    let mut fill = reserve(&storage, &k, 0, BODY).unwrap();
    let before = write_tokens(&dev.control).len();
    let received = fill.receive(&mut dev.volume, &bytes(BODY, 7), &mut ample_io());
    assert_eq!(received, Ok(BODY));
    let first = write_tokens(&dev.control)[before];
    dev.control.hold(first);
    let mut out = Vec::with_capacity(16);
    for _ in 0..STEPS {
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    let asked = |dev: &Device<'_, '_>, fill: &Fill<'_, '_>| {
        SAMPLE_ASKS.set(0);
        let ready = fill.is_ready(&dev.volume);
        (ready, SAMPLE_ASKS.get())
    };
    assert_eq!(asked(&dev, &fill), (false, 0), "a write is out");
    assert!(!fill.holds_staged(&dev.volume), "every unit is submitted");
    assert_eq!(SAMPLE_ASKS.get(), 0, "and that needs no authority");
    dev.control.release(first);
    settle(&mut dev.volume, &dev.control);
    assert_eq!(asked(&dev, &fill), (true, 1), "every write ended");
    time.set(u64::MAX);
    dev.volume.authority_deadlines();
    assert_eq!(asked(&dev, &fill), (false, 1), "the token admits no fill");
    let late = publish(&storage, fill, &mut dev, &k);
    assert_eq!(late.refusal, Some(FillPublishError::Closed));
    assert_eq!((late.candidates, late.visible), (0, 0));
}

#[test]
fn a_fill_whose_submit_found_no_budget_holds_a_segment_until_its_token_admits_no_fill() {
    let storage = wide(8, 8);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    let time = std::rc::Rc::new(std::cell::Cell::new(0));
    let clock = super::volume_fixture::ServingTime(std::rc::Rc::clone(&time));
    dev.volume.set_serving_clock(Box::new(clock));
    let mut fill = reserve(&storage, &key(1), 0, 1000).unwrap();
    let mut none = crate::storage::WorkBudget::with_io(0, 0, 0);
    let received = fill.receive(&mut dev.volume, &bytes(1000, 7), &mut none);
    assert_eq!((received, fill.submit_refused()), (Ok(1000), true));
    assert!(fill.holds_staged(&dev.volume));
    time.set(u64::MAX);
    dev.volume.authority_deadlines();
    assert!(!fill.holds_staged(&dev.volume));
}
