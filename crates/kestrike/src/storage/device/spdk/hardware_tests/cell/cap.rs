//! [`Capped`] is a [`Disk`] that forwards each method to an inner driver and reports a byte limit as its capacity.

use super::seconds::Out;
use std::cell::Cell;

use crate::storage::{
    AttachFacts, CommandToken, CompletionSink, DeviceGeometry, DeviceRange, Disk, DmaRange, Fenced,
    IO_UNIT, QuiesceStatus, RefusalReason, ReportError, ReservationCommand, ReservationLimits,
    SubmitRefusal,
};

#[derive(Debug)]
pub(crate) struct Capped<D> {
    disk: D,
    bytes: u64,
    stopped: bool,
    out: Out,
    #[cfg(test)]
    pub(crate) unlisted: bool,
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
        Ok(Self {
            disk,
            bytes,
            stopped: false,
            out: Out::default(),
            #[cfg(test)]
            unlisted: false,
        })
    }

    fn admit(&self, device: DeviceRange) -> Result<(), SubmitRefusal> {
        if device.end() <= self.bytes {
            return Ok(());
        }
        let reason = if self.stopped {
            RefusalReason::DeviceGone
        } else {
            RefusalReason::InvalidRange
        };
        Err(SubmitRefusal { reason, code: None })
    }

    pub(crate) fn inner(&self) -> &D {
        &self.disk
    }

    pub(crate) fn into_inner(self) -> D {
        self.disk
    }
}

thread_local! {
    static COMMANDS: Cell<u64> = const { Cell::new(0) };
}

fn commanded(more: usize) {
    COMMANDS.set(COMMANDS.get().wrapping_add(more as u64));
}

/// The reads and writes that the thread's capped drivers have taken, and the completions they have handed out.
pub(crate) fn commands() -> u64 {
    COMMANDS.get()
}

// SAFETY: `Capped<D>` forwards every method to the inner driver, whose contract covers each call; a forwarded read or
// write ends at or below the reported capacity, which is at most the inner driver's.
unsafe impl<D: Disk> Disk for Capped<D> {
    fn geometry(&self) -> DeviceGeometry {
        DeviceGeometry {
            capacity: self.bytes,
            ..self.disk.geometry()
        }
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
        self.admit(device)?;
        // SAFETY: For an admitted `device`, the caller must satisfy the inner driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.disk.submit_read(token, device, memory) }?;
        commanded(1);
        (self.out).asked(token, device.byte_len(), || {
            self.disk.geometry().queue_depth
        });
        Ok(())
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.admit(device)?;
        // SAFETY: For an admitted `device`, the caller must satisfy the inner driver's `submit_write` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.disk.submit_write(token, device, memory) }?;
        commanded(1);
        (self.out).sent(token, device.byte_len(), || {
            self.disk.geometry().queue_depth
        });
        Ok(())
    }

    unsafe fn submit_write_list(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        pieces: &[DmaRange],
    ) -> Result<(), SubmitRefusal> {
        self.admit(device)?;
        #[cfg(test)]
        if self.unlisted {
            let reason = RefusalReason::Unsupported;
            return Err(SubmitRefusal { reason, code: None });
        }
        // SAFETY: For an admitted `device`, the caller must satisfy the inner driver's `submit_write_list` preconditions for the unchanged `token`, `device`, and `pieces`.
        unsafe { self.disk.submit_write_list(token, device, pieces) }?;
        commanded(1);
        (self.out).sent(token, device.byte_len(), || {
            self.disk.geometry().queue_depth
        });
        Ok(())
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.disk.reservation_limits()
    }

    super::binding::forward_single_reach!();

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
        unsafe { self.disk.submit_reservation(token, command, memory) }
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        let room = sink.remaining();
        self.out.polled(&mut self.disk, sink);
        commanded(room.saturating_sub(sink.remaining()));
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        let status = self.disk.quiesce();
        self.stopped |= status == QuiesceStatus::Stopped;
        status
    }

    fn service(&mut self) {
        self.disk.service();
    }

    fn service_waits(&self) -> bool {
        self.disk.service_waits()
    }

    fn statistics_handle(&self) -> Option<crate::storage::StatisticsHandle> {
        self.disk.statistics_handle()
    }

    fn ring(&mut self) -> u32 {
        self.disk.ring()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.disk.attach_facts()
    }

    fn write_lane(&mut self, lane: Option<(u32, u64)>) {
        self.disk.write_lane(lane);
    }
}
