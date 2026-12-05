//! A device-gone refusal, or a driver unwind in a tick or in `close`, loses the volume for good.
//!
//! A table admission of `Lost`, or unwinding from a tick or from `close`, permanently loses the volume, and
//! a lost volume returns `Lost` from `read` and from a fill's `receive`.
//!
//! One script runs under each of three losses and, for comparison, under none:
//!
//! - `Loss::Gone`: the device refuses a fill's write `DeviceGone`, which latches the table's admission `Lost`.
//! - `Loss::Tick`: a driver call unwinds while `poll_storage` picks terminals, which leaves the table's
//!   admission `Open`, so only the volume's own flag records the loss.
//! - `Loss::Close`: a driver call unwinds inside `close`, which closed the table's admission before the call
//!   and leaves it `Closed`, so again only the volume's own flag records the loss.
//!
//! The script publishes one object, admits a read of it and holds that read's command, reserves a second
//! fill, and applies the loss. It then probes the volume three times: at once, after three more ticks, and
//! after `close` proved the device's stop. A probe reads `is_lost`, offers the fill the rest of its payload
//! and offers `read` a lease looked up before the loss. The script decides every observation into plain
//! values, ends its fixtures, and returns the values; each test asserts on them afterwards, so a failed
//! check ends in the test's own result line.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::attempt_tests::service;
use super::super::device::BufferArena;
use super::super::device::sim::{QuiesceMode, Unwind};
use super::super::device::{Admission, PoolKind, QuiesceProgress};
use super::super::hit_tests::{last_read, published};
use super::super::lease::ExtentLease;
use super::super::lookup_tests::lookup;
use super::super::owner::Storage;
use super::super::publish_tests::{RETRIES, key};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{Device, ample_io, arena};
use super::super::writable_tests::{bytes, reserve, wide};
use super::super::{ReceiveError, WritableFill};
use super::{ReadEvent, ReadOp, ReadRefusal, ReadStatus};

/// The payload length of the published object and of the second fill.
const LEN: usize = 100;

/// Probes of one run: at once after the loss, after further ticks, and after the proven stop.
const PROBES: usize = 3;

/// How a run loses its volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loss {
    /// The device refuses the fill's write `DeviceGone`.
    Gone,
    /// A driver call unwinds while a tick picks terminals.
    Tick,
    /// A driver call unwinds inside `close`.
    Close,
}

/// What one probe of the volume saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Probe {
    lost: bool,
    /// The answer to the fill's receive of the rest of its payload.
    receive: Result<usize, ReceiveError>,
    /// The refusal of the offered read; `None` when the read was admitted.
    read: Option<ReadRefusal>,
    /// Whether the refusal handed the lease back.
    lease_returned: bool,
    /// Whether the two calls left the submitted write and read counts, the free receive-write and
    /// read-response buffers and the fill's received count where they were.
    took_nothing: bool,
    /// Whether the object's slot counts as many rights after the read's answer as before the call, with
    /// the offered lease's right among them.
    right_kept: bool,
}

/// The probe of a lost volume: both calls refuse `Lost`, the lease comes back whole, and nothing is taken.
const REFUSED_LOST: Probe = Probe {
    lost: true,
    receive: Err(ReceiveError::Lost),
    read: Some(ReadRefusal::Lost),
    lease_returned: true,
    took_nothing: true,
    right_kept: true,
};

/// What one run of the script saw.
#[derive(Debug)]
struct Observed {
    /// The rights on the object's slot before the loss step: the anchor, the publisher's lease, the admitted
    /// read and one looked-up lease per probe.
    rights_before_loss: usize,
    /// Whether the fill's write was refused by the device (`Loss::Gone` only).
    write_refused: bool,
    /// Whether the tick or the `close` of the loss step unwound.
    unwound: bool,
    /// The table's admission after the loss step, read before the first probe: the device's proven stop later
    /// moves it to `Stopped`.
    admission_after_loss: Admission,
    probes: [Probe; PROBES],
    /// Whether the `close` after the further ticks reported the quiesce proven.
    stop_proven: bool,
    /// Every status the read admitted before the loss ended with, in order.
    early_ends: Vec<ReadStatus>,
}

/// The submitted write and read counts, the free receive-write and read-response buffers, and the fill's
/// received count: what a refused call must leave where it was.
fn taken(
    dev: &Device<'_, '_>,
    buffers: &BufferArena<TestPlatform>,
    fill: &WritableFill<'_, '_, TestPlatform>,
) -> (u64, u64, u32, u32, u64) {
    let report = dev.volume.report();
    (
        report.writes_submitted,
        report.reads_submitted,
        buffers.report(PoolKind::ReceiveWrite).free,
        buffers.report(PoolKind::ReadResponse).free,
        fill.received(),
    )
}

/// Moves the statuses the read `early` ended with from `out` to `ends` and drops every other event.
fn early_ends(out: &mut Vec<ReadEvent<'_>>, early: ReadOp, ends: &mut Vec<ReadStatus>) {
    for event in out.drain(..) {
        if let ReadEvent::Done { op, status, .. } = event
            && op == early
        {
            ends.push(status);
        }
    }
}

/// The fixtures of one run and what its probes need.
struct Script<'s, 'a> {
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
    dev: Device<'s, 'a>,
    fill: WritableFill<'s, 'a, TestPlatform>,
    payload: Vec<u8>,
    /// The slot of the published object.
    slot: usize,
    /// Leases looked up before the loss, one per probe.
    offered: Vec<ExtentLease<'s, TestPlatform>>,
    /// Leases a refused read handed back, kept so their rights stay counted until the run ends.
    returned: Vec<ExtentLease<'s, TestPlatform>>,
}

impl Script<'_, '_> {
    fn rights(&self) -> usize {
        self.storage
            .live_pool()
            .map_or(0, |pool| pool.refs(self.slot))
    }

    /// Reads `is_lost`, offers the fill the rest of its payload and offers `read` one looked-up lease.
    fn probe(&mut self) -> Probe {
        let lost = self.dev.volume.is_lost();
        let lease = self.offered.pop().expect("one looked-up lease per probe");
        let before = (taken(&self.dev, self.buffers, &self.fill), self.rights());
        let rest = &self.payload[(self.fill.received() as usize).min(LEN)..];
        let receive = self
            .fill
            .receive(&mut self.dev.volume, rest, &mut ample_io());
        let (read, lease_returned) = match self.dev.volume.read(lease, u64::MAX) {
            Ok(_) => (None, false),
            Err(refused) => {
                let lease_returned = refused.lease.is_some();
                self.returned.extend(refused.lease);
                (Some(refused.refusal), lease_returned)
            }
        };
        let after = (taken(&self.dev, self.buffers, &self.fill), self.rights());
        Probe {
            lost,
            receive,
            read,
            lease_returned,
            took_nothing: after.0 == before.0,
            right_kept: after.1 == before.1,
        }
    }
}

/// Runs the script with `loss` applied when `fault` is set, and with the same steps and no loss otherwise.
/// The storage and the arena end after every fixture that borrows them.
fn run(loss: Loss, fault: bool) -> Observed {
    let storage = wide(2, 8);
    let buffers = arena();
    let observed = script(&storage, &buffers, loss, fault);
    drop(buffers);
    drop(storage);
    observed
}

/// The script over `storage` and `buffers`; every fixture it builds over them ends before it returns.
fn script(
    storage: &Storage<TestPlatform>,
    buffers: &BufferArena<TestPlatform>,
    loss: Loss,
    fault: bool,
) -> Observed {
    let mut dev = Device::new(storage, buffers);
    let publisher = published(storage, &mut dev, &key(1), 0, &bytes(LEN, 1));
    let slot = publisher.id().slot_index();
    service(storage);
    // Every metadata command settles here, so the next read command the device sees is the early read's.
    dev.persist_journal();
    let mut reader = storage
        .register()
        .expect("a reader registers on a live storage");
    let offered: Vec<_> = (0..PROBES)
        .map(|_| lookup(&mut reader, &key(1), RETRIES).expect("the published object is found"))
        .collect();
    let early_lease = lookup(&mut reader, &key(1), RETRIES).expect("the published object is found");
    let early = dev
        .volume
        .read(early_lease, u64::MAX)
        .map_err(|refused| refused.refusal)
        .expect("a live volume admits the read");
    dev.control.hold(last_read(&dev.control));
    let fill = reserve(storage, &key(2), 0, LEN).expect("a second fill reserves");
    let mut script = Script {
        storage,
        buffers,
        dev,
        fill,
        payload: bytes(LEN, 2),
        slot,
        offered,
        returned: Vec::new(),
    };
    let rights_before_loss = script.rights();

    let mut out = Vec::with_capacity(8);
    let mut ends = Vec::new();
    let (mut write_refused, mut unwound) = (false, false);
    match loss {
        Loss::Gone => {
            if fault {
                script
                    .dev
                    .control
                    .refuse_next(crate::storage::SubmitRefusal {
                        reason: crate::storage::RefusalReason::DeviceGone,
                        code: None,
                    });
            }
            // The call that takes the last payload byte keeps a refused segment staged and still counts the bytes.
            let _ = script
                .fill
                .receive(&mut script.dev.volume, &script.payload, &mut ample_io());
            write_refused = script.dev.volume.report().writes_refused == 1;
        }
        Loss::Tick => {
            if fault {
                script.dev.control.unwind_next(Some(Unwind::Pick));
            }
            unwound = catch_unwind(AssertUnwindSafe(|| {
                script.dev.volume.poll_storage(0, &mut out)
            }))
            .is_err();
            script.dev.control.unwind_next(None);
            early_ends(&mut out, early, &mut ends);
        }
        Loss::Close => {
            if fault {
                script.dev.control.unwind_next(Some(Unwind::Pick));
            }
            unwound = catch_unwind(AssertUnwindSafe(|| script.dev.volume.close())).is_err();
            script.dev.control.unwind_next(None);
        }
    }
    let admission_after_loss = script.dev.volume.table_report().admission;

    let at_once = script.probe();
    for now in 1..=3 {
        script.dev.volume.poll_storage(now, &mut out);
        early_ends(&mut out, early, &mut ends);
    }
    let after_ticks = script.probe();
    script.dev.control.set_quiesce(QuiesceMode::Reset);
    let stop_proven = matches!(script.dev.volume.close(), QuiesceProgress::Quiesced(_));
    for now in 4..=7 {
        script.dev.volume.poll_storage(now, &mut out);
        early_ends(&mut out, early, &mut ends);
    }
    let after_stop = script.probe();

    drop(out);
    let Script {
        storage: _,
        buffers: _,
        dev,
        fill,
        payload,
        slot: _,
        offered,
        returned,
    } = script;
    fill.abort();
    drop((payload, returned, offered, publisher, reader));
    drop(dev);
    Observed {
        rights_before_loss,
        write_refused,
        unwound,
        admission_after_loss,
        probes: [at_once, after_ticks, after_stop],
        stop_proven,
        early_ends: ends,
    }
}

/// Asserts what every loss must leave: the volume lost at once and for good, each probe refused `Lost` with
/// nothing taken and the lease's right kept, and the read admitted before the loss ended `Lost` once.
fn assert_lost_for_good(observed: &Observed, loss: Loss) {
    assert_eq!(
        observed.rights_before_loss,
        3 + PROBES,
        "{loss:?}: the anchor, the publisher's lease, the admitted read and the offered leases each count one right"
    );
    assert_eq!(
        observed.probes, [REFUSED_LOST; PROBES],
        "{loss:?}: a lost volume refuses read and receive Lost, at once, after ticks and after the proven stop"
    );
    assert!(
        observed.stop_proven,
        "{loss:?}: close proves the quiesce of a lost volume"
    );
    assert_eq!(
        observed.early_ends,
        [ReadStatus::Lost],
        "{loss:?}: a read admitted before the loss ends Lost exactly once"
    );
}

/// A write the device refuses `DeviceGone` loses the volume for good, and latches the table's admission `Lost`.
#[test]
fn a_device_gone_refusal_loses_the_volume_for_good() {
    let observed = run(Loss::Gone, true);
    assert!(
        observed.write_refused,
        "the gone device refused the fill's write: {observed:?}"
    );
    assert_eq!(
        observed.admission_after_loss,
        Admission::Lost,
        "premise: the refused write latched the table's admission Lost: {observed:?}"
    );
    assert_lost_for_good(&observed, Loss::Gone);
}

/// A driver call that unwinds while a tick picks terminals loses the volume for good, although the table's
/// admission stays `Open`.
#[test]
fn a_driver_unwind_in_a_tick_loses_the_volume_for_good() {
    let observed = run(Loss::Tick, true);
    assert!(observed.unwound, "the tick unwound: {observed:?}");
    assert_eq!(
        observed.admission_after_loss,
        Admission::Open,
        "premise: the unwound tick left the table's admission Open, so the volume's own flag alone records the loss: {observed:?}"
    );
    assert_lost_for_good(&observed, Loss::Tick);
}

/// A driver call that unwinds inside `close` loses the volume for good, although the table's admission stays
/// `Closed`, where `close` put it before the call.
#[test]
fn a_driver_unwind_in_close_loses_the_volume_for_good() {
    let observed = run(Loss::Close, true);
    assert!(observed.unwound, "the close unwound: {observed:?}");
    assert_eq!(
        observed.admission_after_loss,
        Admission::Closed,
        "premise: the unwound close left the table's admission Closed, so the volume's own flag alone records the loss: {observed:?}"
    );
    assert_lost_for_good(&observed, Loss::Close);
}

/// The same steps with no loss never lose the volume: it stays live until the script's `close` under `Gone`
/// and `Tick`, and is closed from the first probe under `Close`. No probe reads it lost. Each probe after a
/// `close` is refused `Closed` by `read` and by `receive`. Under `Gone` and `Tick` the first probe's read is
/// admitted and the second's is refused `OpsExhausted`, since the read admitted first and the first probe's
/// hold the volume's two read operations, and both probes' receives accept the rest of the payload: all of it
/// at the first probe under `Tick`, and nothing where the fill already holds every byte. The read admitted
/// first ends `Quiesced` once, at the proven stop.
#[test]
fn the_same_steps_without_a_loss_keep_the_volume() {
    for loss in [Loss::Gone, Loss::Tick, Loss::Close] {
        let observed = run(loss, false);
        assert!(
            !observed.write_refused && !observed.unwound,
            "{loss:?}: {observed:?}"
        );
        for probe in observed.probes {
            assert!(!probe.lost, "{loss:?}: {observed:?}");
        }
        let (reads, receives) = match loss {
            Loss::Gone | Loss::Tick => (
                [
                    None,
                    Some(ReadRefusal::OpsExhausted),
                    Some(ReadRefusal::Closed),
                ],
                [
                    Ok(if loss == Loss::Tick { LEN } else { 0 }),
                    Ok(0),
                    Err(ReceiveError::Closed),
                ],
            ),
            Loss::Close => (
                [Some(ReadRefusal::Closed); PROBES],
                [Err(ReceiveError::Closed); PROBES],
            ),
        };
        assert_eq!(
            observed.probes.map(|probe| probe.read),
            reads,
            "{loss:?}: a live volume admits the read while an operation is free, and a closed one refuses Closed: {observed:?}"
        );
        assert_eq!(
            observed.probes.map(|probe| probe.receive),
            receives,
            "{loss:?}: a live volume accepts the rest of the payload, and a closed one refuses Closed: {observed:?}"
        );
        assert!(observed.stop_proven, "{loss:?}: {observed:?}");
        assert_eq!(
            observed.early_ends,
            [ReadStatus::Quiesced],
            "{loss:?}: the read admitted first ends Quiesced exactly once, at the proven stop: {observed:?}"
        );
    }
}
