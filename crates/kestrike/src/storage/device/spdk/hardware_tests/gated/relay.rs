//! `Sampled` and `Relayed` share a loss cell for the gated owner's driver.

use std::cell::Cell;
use std::rc::Rc;

use super::super::cell::cap::Capped;
use super::cut::ring::{Kind, Ring, now_ns};
use crate::storage::{
    AttachFacts, CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange, Disk,
    DmaRange, Fenced, LossLatch, LossWord, QuiesceStatus, ReportError, ReservationCommand,
    ReservationLimits, SingleReach, SubmitRefusal,
};

/// `Sampled` updates its loss cell after each `&mut self` call to the inner driver returns, behind a pick that unwinds
/// under an armed ring, and at each `geometry` and `drained` call.
pub(crate) struct Sampled<D> {
    disk: D,
    lost: Rc<Cell<bool>>,
    /// A configured `tap` receives every reservation report, including reports the inner driver rejects.
    tap: Option<Tap>,
    unwound: Rc<Cell<bool>>,
    /// Polls reuse the buffer so the armed cut's ring can observe completions before the caller receives them.
    ring: Option<(Rc<Ring>, Vec<Completion>)>,
    hold: Option<Rc<super::cut::Hold>>,
}

pub(crate) type Tap = Rc<dyn Fn(&[u8])>;

impl<D: Disk> Sampled<D> {
    pub(super) fn new(disk: D) -> Self {
        let armed = super::cut::armed_here();
        Self {
            disk,
            lost: Rc::new(Cell::new(false)),
            tap: None,
            unwound: Rc::new(Cell::new(false)),
            ring: (armed.as_ref().and_then(|armed| armed.ring.clone()))
                .map(|ring| (ring, Vec::with_capacity(256))),
            hold: armed.and_then(|armed| armed.hold),
        }
    }

    fn counted(&self, token: CommandToken, kind: Kind, submitted: &Result<(), SubmitRefusal>) {
        if let (Some((ring, _)), Ok(())) = (&self.ring, submitted) {
            ring.submitted(token.raw(), kind);
        }
    }

    /// `sample` stores `true` when the inner driver reports a loss or its loss query unwinds. A stored `true` stays.
    fn sample(&self) {
        let answer = crate::storage::contain(|| self.disk.lost());
        self.unwound.set(self.unwound.get() || answer.is_err());
        self.lost.set(self.lost.get() || answer.unwrap_or(true));
    }
}

// SAFETY: `Sampled<D>` passes each unsafe submission's arguments unchanged to `D`, so the caller's `Disk` obligations
// cover the inner call.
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
        let kind = (self.ring.as_ref())
            .map_or(Kind::Read, |(ring, _)| ring.at(device.start(), Kind::Read));
        self.counted(token, kind, &submitted);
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
        let kind = (self.ring.as_ref()).map_or(Kind::Write, |(ring, _)| {
            ring.at(device.start(), Kind::Write)
        });
        self.counted(token, kind, &submitted);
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
        let Some((ring, mut picked)) = self.ring.take() else {
            self.disk.pick_completions(sink);
            self.sample();
            return;
        };
        picked.clear();
        // An unwind of the inner pick waits until the ring has looked at what that pick pushed and the caller's sink
        // holds it: the inner driver counts each completion it pushed as reported.
        let unwound = {
            let mut inner = CompletionSink::new(&mut picked, sink.remaining());
            let disk = &mut self.disk;
            let pick = std::panic::AssertUnwindSafe(|| disk.pick_completions(&mut inner));
            std::panic::catch_unwind(pick).err()
        };
        let at_ns = now_ns();
        self.sample();
        ring.looked(at_ns, &picked, self.lost.get());
        // The inner sink took at most `sink.remaining()` completions, so each push lands.
        for completion in picked.drain(..) {
            let _ = sink.push(completion);
        }
        self.ring = Some((ring, picked));
        if let Some(payload) = unwound {
            std::panic::resume_unwind(payload);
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
        Self::tapped(capped, None)
    }

    pub(crate) fn tapped(capped: Capped<D>, tap: Option<Tap>) -> Self {
        let bytes = capped.geometry().capacity;
        let sampled = Sampled {
            tap,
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
