//! Read coalescing at the driver seam. A [`Coalesce`] wraps one [`Disk`] and gives no device command to a read whose device range an accepted read of this value already names: the later read, a follower, waits for the earlier one, its leader. When the inner driver reports the leader, the wrapper copies the leader's memory into each follower's and reports each follower with the leader's status.
//!
//! A processor cache treats a second miss on a line whose fill is outstanding the same way: the miss joins the status register of the first miss and the one fill answers both (Kroft, *Lockup-Free Instruction Fetch/Prefetch Cache Organization*, ISCA 1981).
//!
//! Invariants owned by this module:
//!
//! - LEADER: a read follows only a read of exactly its device range that the inner driver accepted through this value and has not reported, and that no write submitted since overlaps; both reads name memory as long as the range. Every other read this value admits goes to the inner driver.
//! - WRITE-CLOSES: a write's submit closes every leader whose range it overlaps before the inner driver receives the write, whether or not the write is accepted. Reads that follow such a leader already keep it; a read submitted after the write takes a command of its own. So no read is answered by a command that reached the device ahead of a write the read's caller submitted first.
//! - COPY-BEFORE-REPORT: a follower's bytes are copied after the inner driver reported its leader, when the device's writes to the leader's memory are visible (I4), and before either completion reaches a sink, so the caller holds a reference to neither range during the copy.
//! - LEADER'S-STATUS: a follower's completion carries its leader's status unchanged, and its memory holds the leader's bytes, whatever the status. A failed or short leader fails its followers the same way.
//! - ONE-REPORT: each accepted token is reported once, a follower's after its leader's and followers of one leader in the order they joined. A completion the sink refuses stays queued for a later pick, and a proven stop ends every leader, follower and queued completion unreported.
//! - DEPTH: the tokens this value accepted and has neither delivered to a sink nor ended by a proven stop number at most the inner driver's queue depth, followers included. A submit past that is refused `QueueFull` before the inner driver sees it, so the geometry's queue depth bounds a caller's outstanding commands as it does without the wrapper, and a follower takes a place of that depth and no command of the device.
//! - BOUNDED: the leader and follower tables hold the queue depth each and the completion queue twice that. No call after construction allocates while the inner driver reports only tokens it accepted.
//!
//! A follower's completion is evidence of the device's contents and of this host's reach at its leader's execution, which may precede the follower's submit by as long as the leader was in flight. A caller that takes a read's success as proof that the device still admitted this host when the read was submitted gets that proof for the leader's submit only.

use std::collections::VecDeque;

use super::disk::{
    CommandToken, Completion, CompletionSink, Disk, DmaRange, QuiesceStatus, RefusalReason,
    SubmitRefusal,
};
use super::geometry::{DeviceGeometry, DeviceRange};
use super::identify::AttachFacts;
use super::reach::SingleReach;
use super::reservation::{ReportError, ReservationCommand, ReservationLimits};

/// A read the inner driver holds, by the token, range and memory of its submit.
#[derive(Debug, Clone, Copy)]
struct Leader {
    token: CommandToken,
    device: DeviceRange,
    memory: DmaRange,
    /// Whether a later read of `device` may follow: set for a memory range as long as `device`, and cleared by a write that overlaps `device`.
    open: bool,
}

/// A read this value accepted without a device command: its own token and memory, and its leader's token.
#[derive(Debug, Clone, Copy)]
struct Follower {
    token: CommandToken,
    leader: CommandToken,
    memory: DmaRange,
}

/// One driver with read coalescing in front of it; the module states what a follower is and the invariants each call keeps.
pub struct Coalesce<D: Disk> {
    inner: D,
    /// The inner driver's queue depth, read once at construction (I7).
    depth: usize,
    /// Tokens accepted and neither delivered to a sink nor ended by a proven stop.
    outstanding: usize,
    /// The reads the inner driver holds and has not reported.
    leaders: Vec<Leader>,
    /// Reads waiting on a leader, in the order they joined.
    followers: Vec<Follower>,
    /// Completions the inner driver reported and followers' completions that no sink has accepted, oldest first.
    ready: VecDeque<Completion>,
    /// Scratch for one pick from the inner driver; empty between picks that return.
    picked: Vec<Completion>,
    /// Reads accepted as followers since construction.
    followed: u64,
}

impl<D: Disk> Coalesce<D> {
    /// Wraps `inner`, which holds no command.
    pub fn new(inner: D) -> Self {
        let depth = inner.geometry().queue_depth as usize;
        Self {
            inner,
            depth,
            outstanding: 0,
            leaders: Vec::with_capacity(depth),
            followers: Vec::with_capacity(depth),
            ready: VecDeque::with_capacity(2 * depth),
            picked: Vec::with_capacity(depth),
            followed: 0,
        }
    }

    /// Reads this value accepted as followers since construction, each a device command the inner driver never received.
    pub fn followed(&self) -> u64 {
        self.followed
    }

    /// `Ok` while fewer tokens than the queue depth are outstanding, and the `QueueFull` refusal otherwise.
    fn admit(&self) -> Result<(), SubmitRefusal> {
        if self.outstanding < self.depth {
            return Ok(());
        }
        Err(SubmitRefusal {
            reason: RefusalReason::QueueFull,
            code: None,
        })
    }

    /// Moves queued completions into `sink`, oldest first, until it refuses one. A delivered token is outstanding no longer; the count saturates for a driver that reports a token it never accepted.
    fn deliver(&mut self, sink: &mut CompletionSink<'_>) {
        while let Some(&completion) = self.ready.front() {
            if sink.push(completion).is_err() {
                break;
            }
            self.ready.pop_front();
            self.outstanding = self.outstanding.saturating_sub(1);
        }
    }

    /// Queues every completion in the scratch, each through [`report`](Self::report), and empties the scratch.
    fn absorb(&mut self) {
        for at in 0..self.picked.len() {
            self.report(self.picked[at]);
        }
        self.picked.clear();
    }

    /// Queues `completion`, which the inner driver just reported, and behind it the completion of each follower of its token, after copying the leader's memory into the follower's.
    fn report(&mut self, completion: Completion) {
        self.ready.push_back(completion);
        let Some(at) = (self.leaders.iter()).position(|leader| leader.token == completion.token)
        else {
            return;
        };
        let leader = self.leaders.swap_remove(at);
        let ready = &mut self.ready;
        self.followers.retain(|follower| {
            if follower.leader != leader.token {
                return true;
            }
            debug_assert_eq!(follower.memory.byte_len(), leader.memory.byte_len());
            // SAFETY: a leader is open, and a follower accepted, only with a memory range as long as its device
            // range, and the two device ranges are equal, so both memory ranges hold the copied length. Their
            // callers keep them mapped, unreferenced and untouched by any other path until their completions
            // are picked, which makes the two ranges disjoint. The inner driver reported the leader, so the
            // device's access to the leader's memory has ended and its writes are visible here (I4); the
            // follower's memory never reached a device. Neither completion has reached a sink yet.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    leader.memory.addr().as_ptr().cast_const(),
                    follower.memory.addr().as_ptr(),
                    follower.memory.byte_len() as usize,
                );
            }
            ready.push_back(Completion {
                token: follower.token,
                status: completion.status,
            });
            false
        });
    }
}

// SAFETY: every command but a follower passes to the inner driver unchanged or is refused `QueueFull` here, and
// every answer of the inner driver passes back unchanged, so I1 to I11 hold for those commands as they hold for
// `D`. For a follower and for a refusal made here:
// - I1 and I2: a refusal made here reaches no driver and records nothing. A follower is accepted with `Ok` and
//   reported once, when the inner driver reports its leader, which I2 promises for the leader unless a proven
//   stop comes first; a stop ends the follower with its leader.
// - I3 and I4: the one write to a follower's memory is the copy in `report`, which stays inside the range and
//   ends before the follower's completion is queued.
// - I5: a completion taken from the inner driver or made for a follower stays in `ready` until a sink accepts it.
// - I6: `quiesce` forwards the inner driver's answer and on `Stopped` drops every leader, follower and queued
//   completion, so nothing accepted before the stop is reported or written afterwards, and every later submit
//   reaches the stopped driver, which refuses it.
// - I7: a follower's status is its leader's, as the device produced it for the same range.
// - I8: the tables hold tokens and ranges of outstanding commands and no record of who owns a buffer.
// - I9: this value owns `inner`, and with it the one command queue.
// - I10: a submit that unwinds in the inner driver leaves no leader behind and is not counted, since both
//   follow the inner submit's return; its completion, if one comes, passes through like any other.
unsafe impl<D: Disk> Disk for Coalesce<D> {
    fn geometry(&self) -> DeviceGeometry {
        self.inner.geometry()
    }

    /// Accepts the read as a follower of an open leader of exactly `device`, and otherwise submits it to the inner driver and records it as a leader when the driver accepts it.
    ///
    /// # Safety
    ///
    /// As for [`Disk::submit_read`]. A follower's memory is written by this value, not by the device, and under the same obligation.
    ///
    /// # Errors
    ///
    /// `QueueFull` with the queue depth of tokens outstanding, followers included; otherwise the inner driver's refusal.
    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.admit()?;
        // A memory range of another length than its device range is the inner driver's to refuse, and no leader's to answer.
        let whole = memory.byte_len() == device.byte_len();
        let leads = |leader: &&Leader| whole && leader.open && leader.device == device;
        if let Some(leader) = self.leaders.iter().find(leads) {
            self.followers.push(Follower {
                token,
                leader: leader.token,
                memory,
            });
            self.followed += 1;
            self.outstanding += 1;
            return Ok(());
        }
        // SAFETY: the caller's obligations for this submit are the ones the inner submit asks for.
        unsafe { self.inner.submit_read(token, device, memory) }?;
        self.outstanding += 1;
        // The inner driver holds at most its queue depth of commands, so the table has room for each read it accepts.
        if self.leaders.len() < self.depth {
            self.leaders.push(Leader {
                token,
                device,
                memory,
                open: whole,
            });
        }
        Ok(())
    }

    /// Closes every leader whose range `device` overlaps, then submits the write to the inner driver.
    ///
    /// # Safety
    ///
    /// As for [`Disk::submit_write`].
    ///
    /// # Errors
    ///
    /// `QueueFull` with the queue depth of tokens outstanding, followers included; otherwise the inner driver's refusal.
    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        for leader in &mut self.leaders {
            if leader.device.start() < device.end() && device.start() < leader.device.end() {
                leader.open = false;
            }
        }
        self.admit()?;
        // SAFETY: the caller's obligations for this submit are the ones the inner submit asks for.
        unsafe { self.inner.submit_write(token, device, memory) }?;
        self.outstanding += 1;
        Ok(())
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.inner.reservation_limits()
    }

    fn single_reach(&self) -> Option<SingleReach<'_>> {
        self.inner.single_reach()
    }

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.inner.check_reservation_report(bytes)
    }

    /// # Safety
    ///
    /// As for [`Disk::submit_reservation`].
    ///
    /// # Errors
    ///
    /// `QueueFull` with the queue depth of tokens outstanding, followers included; otherwise the inner driver's refusal.
    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.admit()?;
        // SAFETY: the caller's obligations for this submit are the ones the inner submit asks for.
        unsafe { self.inner.submit_reservation(token, command, memory) }?;
        self.outstanding += 1;
        Ok(())
    }

    /// Delivers queued completions first. With room left in `sink`, picks at most that many completions from the inner driver, queues each with its followers' and delivers again, so a leader with followers can leave completions queued for the next pick.
    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        // A pick of the inner driver that unwound left what it had pushed in the scratch.
        self.absorb();
        self.deliver(sink);
        // The queue is empty when the sink still has room, so it holds this pick's completions beside every follower's.
        let limit = sink.remaining().min(self.depth);
        if limit == 0 {
            return;
        }
        self.inner
            .pick_completions(&mut CompletionSink::new(&mut self.picked, limit));
        self.absorb();
        self.deliver(sink);
    }

    fn admit_medium(&mut self, gate: &crate::storage::Fenced) {
        self.inner.admit_medium(gate);
    }

    /// Forwards the request. A `Stopped` answer ends every follower with its leader and drops the completions still queued, which the stop leaves unreported (I6).
    fn quiesce(&mut self) -> QuiesceStatus {
        let status = self.inner.quiesce();
        if status == QuiesceStatus::Stopped {
            self.leaders.clear();
            self.followers.clear();
            self.ready.clear();
            self.picked.clear();
            self.outstanding = 0;
        }
        status
    }

    fn service(&mut self) {
        self.inner.service();
    }

    fn lost(&self) -> bool {
        self.inner.lost()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.inner.attach_facts()
    }
}
