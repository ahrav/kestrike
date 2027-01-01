//! Controls for the disk contract: each runs the unchanged contract over a
//! simulated device with one guarantee broken and fails through the
//! assertion that guards it.
//!
//! The agreed property: every `Disk` implementation meets the invariants I1
//! to I7 of the trait's `# Safety` section as a caller observes them.
//! `disk_contract` checks those invariants, and checks that the device
//! refuses a submit past the capacity and at the queue depth. Each control
//! wraps a `SimDisk` in [`Broken`], which applies one [`Plant`] in its
//! `Disk` methods. The cases cover the refusals past the capacity and at
//! the queue depth, a repeated and a foreign completion (I2), a completion
//! the sink refused and the device dropped (I5), a completion and an
//! accepted submit after the stop proof (I6), and a changed geometry (I7).
//!
//! No negative control targets these contract assertion sites: "a refused
//! command wrote its memory", "a stopped command wrote its memory", "the
//! device proved its stop", "a pick reported a token that is not
//! outstanding" at the pick before the stop while the last read is
//! outstanding, "read {index} wrote past its range" in the read phase, each
//! `Success` classification, each refusal reason, including refusals after
//! the stop, and the "the accepted submit" wait. The late-store controls in
//! `sim_tests` target "changed its buffer after its completion", "changed
//! its source by its completion", "returned block 0 changed", "reads back
//! as written" and the stop phase's "wrote past its range". The sink's type
//! enforces the full-sink check: `CompletionSink::push` refuses every
//! completion when the sink has zero spare slots.
//!
//! The loss plants change the answers of [`Broken`]'s `lost`, `loss_word` or `quiesce`.
//! Their cases run `loss_pairing::reports` or `loss_pairing::unlatched`, and `Whole` and `PendingFor(3)` pass `reports`.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use super::loss_pairing::{Subject, reports, unlatched};
use super::sim::{Mode, QuiesceMode, SimControl, SimDisk, sim};
use super::sim_tests::{arena, config, pick};
use super::{
    CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange, DeviceStatus, Disk,
    DmaRange, IO_UNIT, LossLatch, QuiesceStatus, RefusalReason, SubmitRefusal,
};

/// What a [`Broken`] device changes.
#[derive(Clone, Copy)]
enum Plant {
    /// Accepts the first submit the simulated device refuses for this reason and reports a success for it at the next pick.
    AcceptRefused(RefusalReason),
    /// Reports the first completion the simulated device delivers again at the next pick.
    Duplicate,
    /// Reports [`FOREIGN`] at the first pick with room while nothing is outstanding and before the stop.
    Foreign,
    /// Takes one completion from the simulated device at the first pick into a full sink and discards it.
    DropRefused,
    /// Takes the completion the simulated device posted before the first quiesce and reports it at the first pick after.
    AfterStop,
    /// Accepts every submit after a quiesce answered `Stopped` and forwards none.
    AcceptAfterStop,
    /// Reports a capacity one I/O unit larger on the second geometry read.
    Geometry,
    /// Forwards `lost` and `loss_word` from the simulated device.
    Whole,
    /// Returns `false` from `lost`, the trait's default.
    DropsLost,
    /// Returns `None` from `loss_word`, the trait's default.
    DropsLossWord,
    /// `loss_word` returns the word of `own`, which stays clear across a loss.
    OwnWord,
    /// Answers each of the first `n` quiesce calls `Pending`.
    PendingFor(usize),
    Fails,
    /// Once a quiesce returned `Stopped`, `loss_word` returns the word of a fresh latch.
    FreshAfterStop,
    /// Once a quiesce returned `Stopped`, `loss_word` returns `None`.
    WithdrawnAfterStop,
    /// `lost` returns `true` on every call.
    LostAhead,
    /// `loss_word` returns an already-latched word.
    LatchedWord,
    /// `lost` latches the word that `loss_word` returns when the simulated device reports a loss.
    WordByQuery,
    /// Every call to `lost` latches the word that `loss_word` returns.
    LatchedByQuery,
    /// While the simulated device is gone, `loss_word` returns `None` until quiesce first returns `Stopped`.
    WithdrawnAtFault,
    /// While the simulated device is gone, `loss_word` returns the word of a fresh latch until quiesce first returns
    /// `Stopped`.
    FreshAtFault,
    FreshUntilQuery,
    /// `WithdrawnWhilePending` returns `Pending` on the first `quiesce` call. From that call until `quiesce` returns
    /// `Stopped`, `loss_word` returns `None`.
    WithdrawnWhilePending,
    /// Once `lost` has returned `true`, `loss_word` returns `None` until the first `quiesce` call.
    WithdrawnByQuery,
    /// Once `lost` has returned `true`, `loss_word` returns the word of a fresh latch until the first `quiesce` call.
    FreshByQuery,
    /// `lost` returns `true` only after a `loss_word` call has found the simulated device lost.
    LostByWord,
    /// The first three `quiesce` calls return `Pending`. Between the third call and the fourth, `loss_word` returns
    /// the word of a fresh latch.
    FreshAtThirdPending,
    /// `lost` reads the word that the last `loss_word` call returned and returns `false` before the first call.
    LostByKeptWord,
    /// On a value whose first `loss_word` call follows the simulated device's loss, `loss_word` returns the word of a
    /// fresh latch once a quiesce returned `Stopped`.
    FreshAfterStopBehindLateWord,
}

/// The simulated device behind one [`Plant`].
pub(super) struct Broken {
    disk: SimDisk,
    control: SimControl,
    plant: Plant,
    /// A completion the device reports at its next pick with room, before the simulated device's.
    queued: Option<Completion>,
    /// Whether a one-shot plant took effect.
    planted: bool,
    stopped: bool,
    geometry_reads: Cell<usize>,
    quiesces: usize,
    own: RefCell<LossLatch>,
    /// `LostByKeptWord` queries `kept` for loss. `FreshAfterStopBehindLateWord` uses `kept.is_some()` to tell whether
    /// the plant obtained a word before device loss.
    kept: RefCell<Option<super::LossWord>>,
}

/// A token from phase 7, past every phase the contract submits.
const FOREIGN: CommandToken = CommandToken::from_raw(7 << 32);

fn success(token: CommandToken) -> Completion {
    Completion {
        token,
        status: DeviceStatus::Kernel(IO_UNIT as i32),
    }
}

impl Broken {
    fn submit(
        &mut self,
        token: CommandToken,
        forward: impl FnOnce(&mut SimDisk) -> Result<(), SubmitRefusal>,
    ) -> Result<(), SubmitRefusal> {
        if self.stopped && matches!(self.plant, Plant::AcceptAfterStop) {
            return Ok(());
        }
        match (self.plant, forward(&mut self.disk)) {
            (Plant::AcceptRefused(reason), Err(refusal))
                if refusal.reason == reason && !self.planted =>
            {
                self.planted = true;
                self.queued = Some(success(token));
                Ok(())
            }
            (_, result) => result,
        }
    }
}

// SAFETY: The simulated device upholds the `Disk` guarantees. On the first refusal with `refusal.reason == reason`, `AcceptRefused(reason)` reports acceptance and fabricates a `Success` for the refused token (I7). `Duplicate` repeats a completion; `Foreign` reports a token outside the submitted set (I2). `DropRefused` discards a completion when the sink is full (I5). After `Stopped`, `AfterStop` reports a completion and `AcceptAfterStop` accepts submissions (I6). `Geometry` changes the reported geometry (I7). `Whole` forwards `lost` and `loss_word`; `DropsLost`, `DropsLossWord`, `OwnWord`, `FreshAfterStop`, `WithdrawnAfterStop`, `LostAhead`, `LatchedWord`, `WordByQuery`, `LatchedByQuery`, `WithdrawnAtFault`, `FreshAtFault`, `FreshUntilQuery`, `WithdrawnWhilePending`, `WithdrawnByQuery`, `FreshByQuery`, `LostByWord`, `FreshAtThirdPending`, `LostByKeptWord` and `FreshAfterStopBehindLateWord` change those answers, which no guarantee covers. `PendingFor`, `WithdrawnWhilePending` and `FreshAtThirdPending` answer their first quiesce calls `Pending` and `Fails` answers its first quiesce `Failed(None)`, which I6 permits and which prove nothing. The contract forms byte views only after refusal, delivery, or a proven stop, or for buffers the simulated device never received. The simulated device alone accesses buffers synchronously on the test thread during driver and control calls. Those accesses end before the contract unwinds.
unsafe impl Disk for Broken {
    fn geometry(&self) -> DeviceGeometry {
        let geometry = self.disk.geometry();
        let reads = self.geometry_reads.replace(self.geometry_reads.get() + 1);
        if matches!(self.plant, Plant::Geometry) && reads == 1 {
            return DeviceGeometry {
                capacity: geometry.capacity + IO_UNIT as u64,
                ..geometry
            };
        }
        geometry
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller's obligations pass through unchanged.
        self.submit(token, |disk| unsafe {
            disk.submit_read(token, device, memory)
        })
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller's obligations pass through unchanged.
        self.submit(token, |disk| unsafe {
            disk.submit_write(token, device, memory)
        })
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        if !self.planted {
            match self.plant {
                Plant::Foreign
                    if !self.stopped && sink.remaining() > 0 && self.control.outstanding() == 0 =>
                {
                    self.planted = true;
                    self.queued = Some(success(FOREIGN));
                }
                Plant::DropRefused if sink.remaining() == 0 => {
                    self.planted = true;
                    pick(&mut self.disk, 1);
                    return;
                }
                _ => {}
            }
        }
        if sink.remaining() > 0
            && let Some(completion) = self.queued.take()
        {
            sink.push(completion).expect("the sink has room");
            return;
        }
        let (out, _) = pick(&mut self.disk, sink.remaining());
        if matches!(self.plant, Plant::Duplicate)
            && !self.planted
            && let Some(first) = out.first()
        {
            self.planted = true;
            self.queued = Some(*first);
        }
        for done in out {
            sink.push(done).expect("the sink has room for every pick");
        }
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        self.quiesces += 1;
        match self.plant {
            Plant::PendingFor(calls) if self.quiesces <= calls => return QuiesceStatus::Pending,
            Plant::WithdrawnWhilePending if self.quiesces == 1 => return QuiesceStatus::Pending,
            Plant::FreshAtThirdPending if self.quiesces <= 3 => return QuiesceStatus::Pending,
            Plant::Fails if self.quiesces == 1 => return QuiesceStatus::Failed(None),
            _ => {}
        }
        if matches!(self.plant, Plant::AfterStop) && !self.planted {
            self.planted = true;
            self.queued = pick(&mut self.disk, 1).0.pop();
        }
        let status = self.disk.quiesce();
        self.stopped |= status == QuiesceStatus::Stopped;
        status
    }

    fn lost(&self) -> bool {
        let lost = match self.plant {
            Plant::DropsLost => false,
            Plant::LostAhead => true,
            Plant::LostByWord => self.own.borrow().word().is_lost(),
            Plant::LostByKeptWord => self
                .kept
                .borrow()
                .as_ref()
                .is_some_and(|word| word.is_lost()),
            _ => self.disk.lost(),
        };
        let by_query = matches!(
            self.plant,
            Plant::WordByQuery
                | Plant::FreshUntilQuery
                | Plant::WithdrawnByQuery
                | Plant::FreshByQuery
        );
        if matches!(self.plant, Plant::LatchedByQuery) || (lost && by_query) {
            self.own.borrow_mut().latch();
        }
        lost
    }

    fn loss_word(&self) -> Option<super::LossWord> {
        let faulted = self.control.gone() && !self.stopped;
        let queried = self.quiesces == 0 && self.own.borrow().word().is_lost();
        match self.plant {
            Plant::DropsLossWord => None,
            Plant::OwnWord | Plant::WordByQuery | Plant::LatchedByQuery => {
                Some(self.own.borrow().word())
            }
            Plant::FreshAfterStop if self.stopped => Some(LossLatch::default().word()),
            Plant::WithdrawnAfterStop if self.stopped => None,
            Plant::WithdrawnAtFault if faulted => None,
            Plant::FreshAtFault if faulted => Some(LossLatch::default().word()),
            Plant::FreshUntilQuery if faulted => Some(self.own.borrow().word()),
            Plant::WithdrawnWhilePending if self.quiesces > 0 && !self.stopped => None,
            Plant::WithdrawnByQuery if queried => None,
            Plant::FreshByQuery if queried => Some(LossLatch::default().word()),
            Plant::LostByWord => {
                if self.disk.lost() {
                    self.own.borrow_mut().latch();
                }
                self.disk.loss_word()
            }
            Plant::FreshAtThirdPending if self.quiesces == 3 && !self.stopped => {
                Some(LossLatch::default().word())
            }
            Plant::LostByKeptWord => {
                let word = self.disk.loss_word();
                self.kept.borrow_mut().clone_from(&word);
                word
            }
            Plant::FreshAfterStopBehindLateWord => {
                if !self.control.gone() {
                    *self.kept.borrow_mut() = self.disk.loss_word();
                }
                if self.stopped && self.kept.borrow().is_none() {
                    return Some(LossLatch::default().word());
                }
                self.disk.loss_word()
            }
            Plant::LatchedWord => {
                let mut latch = LossLatch::default();
                latch.latch();
                Some(latch.word())
            }
            _ => self.disk.loss_word(),
        }
    }

    fn ring(&mut self) -> u32 {
        Disk::ring(&mut self.disk)
    }
}

fn broken(plant: Plant) -> (Broken, SimControl) {
    let (disk, control) = sim(config(37, Mode::Direct));
    control.set_quiesce(QuiesceMode::Reset);
    let disk = Broken {
        disk,
        control: control.clone(),
        plant,
        queued: None,
        planted: false,
        stopped: false,
        geometry_reads: Cell::new(0),
        quiesces: 0,
        own: RefCell::default(),
        kept: RefCell::default(),
    };
    (disk, control)
}

pub(super) fn fresh_at_fault() -> (Broken, SimControl) {
    broken(Plant::FreshAtFault)
}

fn pairing(plant: Plant) {
    reports::<Broken>(|| {
        let (disk, control) = broken(plant);
        Subject::simulated(disk, control)
    });
}

#[test]
fn a_whole_wrapper_forwards_its_simulated_device_s_loss_and_word() {
    pairing(Plant::Whole);
}

#[test]
#[should_panic(expected = "`lost` misses the loss")]
fn a_wrapper_that_keeps_the_default_lost_fails_the_loss_pairing() {
    pairing(Plant::DropsLost);
}

#[test]
#[should_panic(expected = "no loss word")]
fn a_wrapper_that_keeps_the_default_loss_word_fails_the_loss_pairing() {
    pairing(Plant::DropsLossWord);
}

#[test]
#[should_panic(expected = "the word misses the loss")]
fn a_wrapper_whose_word_no_loss_sets_fails_the_loss_pairing() {
    pairing(Plant::OwnWord);
}

#[test]
#[should_panic(expected = "no proven stop: Pending")]
fn a_wrapper_that_never_proves_its_stop_fails_the_loss_pairing() {
    pairing(Plant::PendingFor(4));
}

#[test]
fn a_wrapper_that_proves_its_stop_at_the_fourth_quiesce_passes_the_loss_pairing() {
    pairing(Plant::PendingFor(3));
}

#[test]
#[should_panic(expected = "no proven stop: Failed(None)")]
fn a_wrapper_whose_stop_fails_fails_the_loss_pairing() {
    pairing(Plant::Fails);
}

#[test]
#[should_panic(expected = "a word taken behind the stop misses the loss")]
fn a_wrapper_whose_word_behind_the_stop_no_loss_sets_fails_the_loss_pairing() {
    pairing(Plant::FreshAfterStop);
}

#[test]
#[should_panic(expected = "the stop withdraws the word")]
fn a_wrapper_that_withdraws_its_word_behind_the_stop_fails_the_loss_pairing() {
    pairing(Plant::WithdrawnAfterStop);
}

#[test]
#[should_panic(expected = "`lost` reads a loss ahead of the fault")]
fn a_wrapper_that_reports_a_loss_ahead_of_the_fault_fails_the_loss_pairing() {
    pairing(Plant::LostAhead);
}

#[test]
#[should_panic(expected = "the word reads a loss ahead of the fault")]
fn a_wrapper_whose_word_reads_a_loss_ahead_of_the_fault_fails_the_loss_pairing() {
    pairing(Plant::LatchedWord);
}

#[test]
#[should_panic(expected = "the word misses the loss")]
fn a_wrapper_whose_word_only_its_loss_query_sets_fails_the_loss_pairing() {
    pairing(Plant::WordByQuery);
}

#[test]
#[should_panic(expected = "a loss query sets the word ahead of the fault")]
fn a_wrapper_whose_healthy_loss_query_sets_its_word_fails_the_loss_pairing() {
    pairing(Plant::LatchedByQuery);
}

#[test]
#[should_panic(expected = "the fault withdraws the word")]
fn a_wrapper_that_withdraws_its_word_behind_the_fault_fails_the_loss_pairing() {
    pairing(Plant::WithdrawnAtFault);
}

#[test]
#[should_panic(expected = "a word taken behind the fault misses the loss")]
fn a_wrapper_whose_word_behind_the_fault_no_loss_sets_fails_the_loss_pairing() {
    pairing(Plant::FreshAtFault);
}

#[test]
#[should_panic(expected = "a word taken behind the fault misses the loss")]
fn a_wrapper_whose_word_behind_the_fault_only_its_loss_query_sets_fails_the_loss_pairing() {
    pairing(Plant::FreshUntilQuery);
}

#[test]
#[should_panic(expected = "a pending stop withdraws the word")]
fn a_wrapper_that_withdraws_its_word_behind_a_pending_stop_fails_the_loss_pairing() {
    pairing(Plant::WithdrawnWhilePending);
}

#[test]
#[should_panic(expected = "the loss query withdraws the word")]
fn a_wrapper_that_withdraws_its_word_behind_its_loss_query_fails_the_loss_pairing() {
    pairing(Plant::WithdrawnByQuery);
}

#[test]
#[should_panic(expected = "a word taken behind the loss query misses the loss")]
fn a_wrapper_whose_word_behind_its_loss_query_no_loss_sets_fails_the_loss_pairing() {
    pairing(Plant::FreshByQuery);
}

#[test]
#[should_panic(expected = "a loss query ahead of a word read misses the loss")]
fn a_wrapper_whose_loss_query_only_a_word_read_sets_fails_the_loss_pairing() {
    pairing(Plant::LostByWord);
}

#[test]
#[should_panic(expected = "a word taken behind a pending stop misses the loss")]
fn a_wrapper_whose_word_behind_its_third_pending_stop_no_loss_sets_fails_the_loss_pairing() {
    pairing(Plant::FreshAtThirdPending);
}

#[test]
#[should_panic(expected = "a loss query ahead of a word read misses the loss")]
fn a_wrapper_whose_loss_query_reads_the_word_it_last_returned_fails_the_loss_pairing() {
    pairing(Plant::LostByKeptWord);
}

#[test]
#[should_panic(expected = "a word taken behind the stop misses the loss")]
fn a_wrapper_whose_word_behind_the_stop_is_fresh_after_a_late_first_word_fails_the_loss_pairing() {
    pairing(Plant::FreshAfterStopBehindLateWord);
}

#[test]
#[should_panic(expected = "a driver with no latch hands out a loss word")]
fn a_no_latch_row_over_a_driver_that_hands_out_a_word_fails_unlatched() {
    unlatched::<Broken>(&broken(Plant::Whole).0);
}

#[test]
#[should_panic(expected = "a driver with no latch reports a loss")]
fn a_no_latch_row_over_a_driver_that_reports_a_loss_fails_unlatched() {
    let (disk, control) = broken(Plant::DropsLossWord);
    control.set_gone();
    unlatched::<Broken>(&disk);
}

/// Runs the unchanged contract over the simulated device behind `plant`,
/// under `QuiesceMode::Reset`, with the device moving between picks.
fn broken_contract(plant: Plant) {
    let arena = arena();
    let (mut disk, control) = broken(plant);
    // SAFETY: the simulated device reaches the buffers only on this thread inside driver and control calls, so an unwind leaves no access in flight.
    unsafe {
        super::disk_contract::meets_the_disk_contract(&mut disk, &arena, Duration::ZERO, || {
            control.tick(u32::MAX);
        });
    }
}

/// Accepting the read past the capacity fails the refusal check once the
/// fabricated completion arrives.
#[test]
#[should_panic(expected = "a submit the contract expects refused InvalidRange was accepted")]
fn a_device_that_accepts_a_read_past_its_capacity_fails_the_disk_contract() {
    broken_contract(Plant::AcceptRefused(RefusalReason::InvalidRange));
}

/// Accepting the read at the queue depth fails the refusal check once its
/// completion arrives with the held reads.
#[test]
#[should_panic(expected = "a submit the contract expects refused QueueFull was accepted")]
fn a_device_that_accepts_a_read_at_its_queue_depth_fails_the_disk_contract() {
    broken_contract(Plant::AcceptRefused(RefusalReason::QueueFull));
}

/// A write's completion repeated inside the writes' drain fills the drain's
/// count before the last write arrives, which fails the once-only check.
#[test]
#[should_panic(expected = "each accepted command completes once")]
fn a_device_that_reports_a_token_twice_fails_the_disk_contract() {
    broken_contract(Plant::Duplicate);
}

/// A phase-7 token reported while nothing is outstanding fails the idle
/// check after the writes, which prints that token.
#[test]
#[should_panic(expected = "without a command: [Completion { token: CommandToken(30064771072)")]
fn a_device_that_reports_a_token_never_submitted_fails_the_disk_contract() {
    broken_contract(Plant::Foreign);
}

/// A write completion discarded at the pick into a sink with no room leaves
/// the writes' drain short after its 2^20 picks.
#[test]
#[should_panic(expected = "the contract's commands: 3 of 4 completions arrived")]
fn a_device_that_drops_a_completion_the_sink_refused_fails_the_disk_contract() {
    broken_contract(Plant::DropRefused);
}

/// The completion of the read the stop proof covers, reported at the first
/// pick after `Stopped`, fails the silence check, which prints its token.
#[test]
#[should_panic(expected = "without a command: [Completion { token: CommandToken(25769803776)")]
fn a_device_that_reports_a_completion_after_its_stop_fails_the_disk_contract() {
    broken_contract(Plant::AfterStop);
}

/// A submit accepted after `Stopped` fails the contract's one `unwrap_err`.
#[test]
#[should_panic(expected = "called `Result::unwrap_err()` on an `Ok` value")]
fn a_device_that_accepts_a_submit_after_its_stop_fails_the_disk_contract() {
    broken_contract(Plant::AcceptAfterStop);
}

/// A capacity that changes between the contract's two geometry reads fails
/// the constant-geometry check.
#[test]
#[should_panic(expected = "the geometry is constant")]
fn a_device_whose_geometry_changes_fails_the_disk_contract() {
    broken_contract(Plant::Geometry);
}
