//! `Sampled` and `Relayed` share a loss cell for the gated owner's driver. `Sampled` also hands [`Replayed`], the
//! count of the suffix records that a restart's recovery read whole, the bytes that its reads of the journal returned.

use std::cell::Cell;
use std::rc::Rc;

use super::super::cell::cap::Capped;
use super::cut::ring::{Kind, Ring, now_ns};
use super::replayed::Replayed;
use crate::storage::{
    AttachFacts, Classification, CommandToken, Completion, CompletionSink, DeviceGeometry,
    DeviceRange, Disk, DmaRange, Fenced, LossLatch, LossWord, QuiesceStatus, ReportError,
    ReservationCommand, ReservationLimits, SingleReach, SubmitRefusal,
};

/// `Sampled` updates its loss cell after each `&mut self` call to the inner driver returns, behind a pick that unwinds
/// under an armed ring or beside an outstanding read that `replayed` takes, and at each `geometry` and `drained` call.
pub(crate) struct Sampled<D> {
    disk: D,
    lost: Rc<Cell<bool>>,
    /// A configured `tap` receives every reservation report, including reports the inner driver rejects.
    tap: Option<Tap>,
    unwound: Rc<Cell<bool>>,
    /// Polls reuse the buffer so the armed cut's ring, and `replayed` while a read it takes is outstanding, can
    /// observe completions before the caller receives them.
    picked: Vec<Completion>,
    ring: Option<Rc<Ring>>,
    replayed: Rc<Replayed>,
    /// The outstanding reads whose bytes `replayed` takes.
    reads: Vec<Read>,
    hold: Option<Rc<super::cut::Hold>>,
}

pub(crate) type Tap = Rc<dyn Fn(&[u8])>;

/// An outstanding read: its token, its range of the device and its memory.
type Read = (CommandToken, DeviceRange, DmaRange);

impl<D: Disk> Sampled<D> {
    pub(super) fn new(disk: D) -> Self {
        let armed = super::cut::armed_here();
        Self {
            disk,
            lost: Rc::new(Cell::new(false)),
            tap: None,
            unwound: Rc::new(Cell::new(false)),
            picked: Vec::new(),
            ring: armed.as_ref().and_then(|armed| armed.ring.clone()),
            replayed: Rc::default(),
            reads: Vec::new(),
            hold: armed.and_then(|armed| armed.hold),
        }
    }

    fn counted(&self, token: CommandToken, kind: Kind, submitted: &Result<(), SubmitRefusal>) {
        if let (Some(ring), Ok(())) = (&self.ring, submitted) {
            ring.submitted(token.raw(), kind);
        }
    }

    fn placed(
        &self,
        token: CommandToken,
        (device, kind): (DeviceRange, Kind),
        submitted: &Result<(), SubmitRefusal>,
    ) {
        let at = |ring: &Rc<Ring>| ring.at(device.start(), kind);
        self.counted(token, self.ring.as_ref().map_or(kind, at), submitted);
    }

    /// `landed` hands `replayed` the bytes of a read of `reads` whose completion states the whole transfer.
    fn landed(&self, reads: &mut Vec<Read>, completion: &Completion) {
        let Some(at) = (reads.iter()).position(|(token, ..)| *token == completion.token) else {
            return;
        };
        let (_, device, memory) = reads.swap_remove(at);
        if completion.status.classify(memory.byte_len()) != Classification::Success {
            return;
        }
        // SAFETY: `memory` is the prefix of one arena buffer that the submit handed the driver, so `byte_len`
        // mapped, initialized bytes stand at its address. The driver reported the read's end, so the device has
        // finished writing the buffer. The submit's caller takes the buffer back when this completion reaches its
        // sink, behind this call, or at a quiesce that returns `Stopped`, and `reads` holds no entry behind such a
        // stop. The slice ends with the call.
        let bytes = unsafe {
            std::slice::from_raw_parts(memory.addr().as_ptr(), memory.byte_len() as usize)
        };
        self.replayed.read(device, bytes);
    }

    /// `sample` stores `true` when the inner driver reports a loss or its loss query unwinds. A stored `true` stays.
    fn sample(&self) {
        let answer = crate::storage::contain(|| self.disk.lost());
        self.unwound.set(self.unwound.get() || answer.is_err());
        self.lost.set(self.lost.get() || answer.unwrap_or(true));
    }
}

// SAFETY: `Sampled<D>` passes each unsafe submission's arguments unchanged to `D`, so the caller's `Disk` obligations
// cover the inner call. `landed` reads a read's memory at that read's completion, ahead of the completion's push to
// the caller's sink, and `quiesce` forgets every outstanding read at a proven stop. A pick hands on each completion
// that the inner driver pushed, behind an unwind too (I12).
unsafe impl<D: Disk> Disk for Sampled<D> {
    fn geometry(&self) -> DeviceGeometry {
        self.sample();
        self.disk.geometry()
    }

    fn long_write(&self) -> u32 {
        self.disk.long_write()
    }

    fn long_read(&self) -> u32 {
        self.disk.long_read()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
        let submitted = unsafe { self.disk.submit_read(token, device, memory) };
        self.placed(token, (device, Kind::Read), &submitted);
        if submitted.is_ok() && self.replayed.takes(device) {
            self.reads.push((token, device, memory));
        }
        self.sample();
        submitted
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_write` preconditions for the unchanged `token`, `device`, and `memory`.
        let submitted = unsafe { self.disk.submit_write(token, device, memory) };
        self.placed(token, (device, Kind::Write), &submitted);
        self.sample();
        submitted
    }

    unsafe fn submit_write_list(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        pieces: &[DmaRange],
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_write_list` preconditions for the unchanged `token`, `device`, and `pieces`.
        let submitted = unsafe { self.disk.submit_write_list(token, device, pieces) };
        self.placed(token, (device, Kind::Write), &submitted);
        self.sample();
        submitted
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.disk.reservation_limits()
    }

    fn single_reach(&self) -> Option<SingleReach<'_>> {
        self.disk.single_reach()
    }

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        if let Some(tap) = &self.tap {
            tap(bytes);
        }
        self.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        if let (ReservationCommand::Register { .. }, Some(hold)) = (&command, &self.hold) {
            hold.park();
        }
        // SAFETY: The caller must satisfy the inner driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
        let submitted = unsafe { self.disk.submit_reservation(token, command, memory) };
        self.counted(token, Kind::Reservation, &submitted);
        self.sample();
        submitted
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        if self.ring.is_none() && self.reads.is_empty() {
            self.disk.pick_completions(sink);
            self.sample();
            return;
        }
        // A pick whose inner pick and observers return puts `ring` and `reads` back. An inner pick that unwinds alone
        // puts `ring` back, drops `reads` and ends `replayed`: the ring looked at what the pick pushed and looks at
        // the next poll, and a completion whose bytes went unseen can be of a block that the count holds from an
        // earlier read. An observer that unwinds puts neither back and ends `replayed`: the ring looks at no later
        // poll of the driver.
        let (ring, mut reads) = (self.ring.take(), std::mem::take(&mut self.reads));
        let mut picked = std::mem::take(&mut self.picked);
        picked.clear();
        picked.reserve(256);
        // An unwind of the inner pick waits until the ring has looked at what that pick pushed and the caller's sink
        // holds it: the inner driver counts each completion it pushed as reported.
        let unwound = {
            let mut inner = CompletionSink::new(&mut picked, sink.remaining());
            let disk = &mut self.disk;
            let pick = std::panic::AssertUnwindSafe(|| disk.pick_completions(&mut inner));
            std::panic::catch_unwind(pick).err()
        };
        let observed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let timed = ring.as_ref().map(|ring| (ring, now_ns()));
            self.sample();
            if let Some((ring, at_ns)) = timed {
                match unwound {
                    None => ring.looked(at_ns, &picked, self.lost.get()),
                    Some(_) => _ = ring.entered(at_ns, &picked, self.lost.get()),
                }
            }
            if unwound.is_none() {
                for completion in &picked {
                    self.landed(&mut reads, completion);
                }
            }
        }));
        // Each push of the inner driver is its token's sole report (I12), so the caller gets it although the pick
        // or an observer unwound. The inner sink took at most `sink.remaining()` completions, so each push lands.
        for completion in picked.drain(..) {
            let _ = sink.push(completion);
        }
        self.picked = picked;
        match (unwound, observed) {
            (None, Ok(())) => (self.ring, self.reads) = (ring, reads),
            (Some(pick), Ok(())) => {
                self.ring = ring;
                self.replayed.ended();
                std::panic::resume_unwind(pick);
            }
            (unwound, Err(observer)) => {
                self.replayed.ended();
                std::panic::resume_unwind(unwound.unwrap_or(observer));
            }
        }
    }

    fn drained(&self) -> bool {
        self.sample();
        self.disk.drained()
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
        self.sample();
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        let status = self.disk.quiesce();
        if status == QuiesceStatus::Stopped {
            self.reads.clear();
        }
        self.sample();
        status
    }

    fn service(&mut self) {
        self.disk.service();
        self.sample();
    }

    fn ring(&mut self) -> u32 {
        let sent = self.disk.ring();
        self.sample();
        sent
    }

    fn lost(&self) -> bool {
        self.disk.lost()
    }

    fn loss_word(&self) -> Option<LossWord> {
        self.disk.loss_word()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.disk.attach_facts()
    }

    fn write_lane(&mut self, lane: Option<(u32, u64)>) {
        self.disk.write_lane(lane);
    }
}

pub(crate) struct Relayed<D> {
    disk: Capped<Sampled<D>>,
    lost: Rc<Cell<bool>>,
    unwound: Rc<Cell<bool>>,
}

impl<D: Disk> Relayed<D> {
    pub(crate) fn over(capped: Capped<D>) -> Self {
        Self::tapped(capped, None, Rc::default())
    }

    pub(crate) fn tapped(capped: Capped<D>, tap: Option<Tap>, replayed: Rc<Replayed>) -> Self {
        let bytes = capped.geometry().capacity;
        let sampled = Sampled {
            tap,
            replayed,
            ..Sampled::new(capped.into_inner())
        };
        let (lost, unwound) = (Rc::clone(&sampled.lost), Rc::clone(&sampled.unwound));
        sampled.sample();
        let disk =
            Capped::new(sampled, bytes).unwrap_or_else(|_| panic!("the cap of a capped disk"));
        Self {
            disk,
            lost,
            unwound,
        }
    }

    pub(crate) fn into_capped(self) -> Capped<D> {
        let bytes = self.disk.geometry().capacity;
        Capped::new(self.disk.into_inner().disk, bytes)
            .unwrap_or_else(|_| panic!("the cap of a capped disk"))
    }
}

// SAFETY: `Relayed<D>` passes each unsafe submission's arguments unchanged to the capped driver, so the caller's
// `Disk` obligations cover that call.
unsafe impl<D: Disk> Disk for Relayed<D> {
    fn geometry(&self) -> DeviceGeometry {
        self.disk.geometry()
    }

    fn long_write(&self) -> u32 {
        self.disk.long_write()
    }

    fn long_read(&self) -> u32 {
        self.disk.long_read()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the capped driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.disk.submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the capped driver's `submit_write` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.disk.submit_write(token, device, memory) }
    }

    unsafe fn submit_write_list(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        pieces: &[DmaRange],
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the capped driver's `submit_write_list` preconditions for the unchanged `token`, `device`, and `pieces`.
        unsafe { self.disk.submit_write_list(token, device, pieces) }
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.disk.reservation_limits()
    }

    fn single_reach(&self) -> Option<SingleReach<'_>> {
        self.disk.single_reach()
    }

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the capped driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
        unsafe { self.disk.submit_reservation(token, command, memory) }
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        self.disk.pick_completions(sink);
    }

    /// The cap forwards `drained` to `Sampled`, which samples the loss before it calls the inner driver's `drained`.
    fn drained(&self) -> bool {
        self.disk.drained()
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        self.disk.quiesce()
    }

    fn service(&mut self) {
        self.disk.service();
    }

    fn ring(&mut self) -> u32 {
        self.disk.ring()
    }

    /// `lost` triggers a sample through the cap's forwarded `geometry` call and returns `true` if any sample observed loss or the inner loss query unwound.
    fn lost(&self) -> bool {
        let _ = self.disk.geometry();
        self.lost.get()
    }

    fn loss_word(&self) -> Option<LossWord> {
        if !self.unwound.get() {
            return self.disk.loss_word();
        }
        let mut latch = LossLatch::default();
        latch.latch();
        Some(latch.word())
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.disk.attach_facts()
    }

    fn write_lane(&mut self, lane: Option<(u32, u64)>) {
        self.disk.write_lane(lane);
    }
}
