//! [`Capped`] is a [`Disk`] that forwards each method to an inner driver and reports a byte limit as its capacity.

use crate::storage::{
    AttachFacts, CommandToken, CompletionSink, DeviceGeometry, DeviceRange, Disk, DmaRange, Fenced,
    IO_UNIT, QuiesceStatus, ReportError, ReservationCommand, ReservationLimits, SubmitRefusal,
};

#[derive(Debug)]
pub(crate) struct Capped<D> {
    disk: D,
    bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CapRefusal {
    Unaligned { bytes: u64 },
    PastDevice { bytes: u64, capacity: u64 },
}

impl<D: Disk> Capped<D> {
    pub(crate) fn new(disk: D, bytes: u64) -> Result<Self, (CapRefusal, D)> {
        if bytes == 0 || !bytes.is_multiple_of(IO_UNIT as u64) {
            return Err((CapRefusal::Unaligned { bytes }, disk));
        }
        let capacity = disk.geometry().capacity;
        if bytes > capacity {
            return Err((CapRefusal::PastDevice { bytes, capacity }, disk));
        }
        Ok(Self { disk, bytes })
    }

    pub(crate) fn into_inner(self) -> D {
        self.disk
    }
}

// SAFETY: every method forwards to the inner driver, whose contract holds each call; the reported capacity is at
// most the inner driver's, so every range the table admits lies inside the inner device.
unsafe impl<D: Disk> Disk for Capped<D> {
    fn geometry(&self) -> DeviceGeometry {
        DeviceGeometry {
            capacity: self.bytes,
            ..self.disk.geometry()
        }
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller holds the read's contract, which the inner driver states.
        unsafe { self.disk.submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller holds the write's contract, which the inner driver states.
        unsafe { self.disk.submit_write(token, device, memory) }
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.disk.reservation_limits()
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
        // SAFETY: the caller holds the reservation command's contract, which the inner driver states.
        unsafe { self.disk.submit_reservation(token, command, memory) }
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        self.disk.pick_completions(sink);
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

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.disk.attach_facts()
    }
}
