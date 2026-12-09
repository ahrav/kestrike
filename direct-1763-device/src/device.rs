//! After SPDK admits medium I/O, zeroes the reserved root units before the first probe.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use kestrike::failover::records::ROOT_UNITS;
use kestrike::storage::*;

#[derive(Default)]
pub(crate) struct Witness {
    pub cleared: Cell<bool>,
    pub zero_writes: Cell<u64>,
    pub error: RefCell<Option<String>>,
    pub formats: Cell<[[u8; 16]; 2]>,
    /// Each reservation command up to the gate's admission, with its submit result and terminal status.
    pub gate: RefCell<Vec<String>>,
}

pub(crate) struct Device<'d, 'a> {
    pub spdk: SpdkDisk<'d>,
    arena: &'a BufferArena<LinuxPlatform>,
    witness: &'a Witness,
    /// Reservation commands submitted ahead of the gate's admission that have no terminal yet.
    pending: Vec<(CommandToken, &'static str)>,
    scratch: Vec<Completion>,
}

impl<'d, 'a> Device<'d, 'a> {
    pub(crate) fn new(
        spdk: SpdkDisk<'d>,
        arena: &'a BufferArena<LinuxPlatform>,
        witness: &'a Witness,
    ) -> Self {
        Self {
            spdk,
            arena,
            witness,
            pending: Vec::with_capacity(8),
            scratch: Vec::with_capacity(64),
        }
    }
}

impl Device<'_, '_> {
    fn clear(&mut self) -> Result<(), String> {
        if self.spdk.medium_withheld() {
            return Err("SPDK withheld the medium".into());
        }
        let mut dma = self.arena.acquire(PoolKind::Maintenance).map_err(debug)?;
        dma.bytes_mut()[..IO_UNIT].fill(0);
        let mut completions = Vec::with_capacity(1);
        for unit in 0..ROOT_UNITS {
            let token = CommandToken::from_raw(u64::MAX - unit);
            let range = DeviceRange::new(unit * IO_UNIT as u64, IO_UNIT as u32).map_err(debug)?;
            let memory = dma.range(IO_UNIT as u32).map_err(debug)?;
            // SAFETY: the registered maintenance buffer remains exclusive until this token ends.
            // The gate's Report is terminal and the first volume probe follows this callback.
            unsafe { self.spdk.submit_write(token, range, memory) }.map_err(debug)?;
            let start = Instant::now();
            loop {
                self.spdk
                    .pick_completions(&mut CompletionSink::new(&mut completions, 1));
                if let Some(done) = completions.pop() {
                    if done.token != token {
                        crate::hold("foreign terminal during root invalidation");
                    }
                    if done.status.classify(IO_UNIT as u32) != Classification::Success {
                        return Err(format!("root zero write {unit}: {:?}", done.status));
                    }
                    break;
                }
                if start.elapsed() >= Duration::from_secs(5) {
                    let stopping = Instant::now();
                    while self.spdk.quiesce() != QuiesceStatus::Stopped {
                        if stopping.elapsed() >= Duration::from_secs(30) {
                            crate::hold("root zero write timed out and device stop is unproven");
                        }
                    }
                    return Err(format!(
                        "root zero write {unit} timed out; controller stopped"
                    ));
                }
            }
            self.witness.zero_writes.set(unit + 1);
        }
        Ok(())
    }
}

fn debug(value: impl std::fmt::Debug) -> String {
    format!("{value:?}")
}

// SAFETY: SPDK owns the queue and completion custody. Private writes finish or prove a stop
// before the maintenance buffer returns. Forwarded submits keep the native DMA contract.
unsafe impl Disk for Device<'_, '_> {
    #[inline]
    fn geometry(&self) -> DeviceGeometry {
        self.spdk.geometry()
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.spdk.admit_medium(gate);
        self.witness
            .gate
            .borrow_mut()
            .push(format!("admitted pending={}", self.pending.len()));
        if self.witness.cleared.get() || self.witness.error.borrow().is_some() {
            return;
        }
        match self.clear() {
            Ok(()) => self.witness.cleared.set(true),
            Err(error) => *self.witness.error.borrow_mut() = Some(error),
        }
    }

    #[inline]
    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        if !self.witness.cleared.get() {
            return Err(SubmitRefusal {
                reason: RefusalReason::NotVerified,
                code: None,
            });
        }
        // SAFETY: the caller holds the DMA range for the forwarded command.
        unsafe { self.spdk.submit_read(token, device, memory) }
    }

    #[inline]
    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        if !self.witness.cleared.get() {
            return Err(SubmitRefusal {
                reason: RefusalReason::NotVerified,
                code: None,
            });
        }
        let mut formats = self.witness.formats.get();
        let root = device.start() < ROOT_UNITS * IO_UNIT as u64 && memory.byte_len() >= 40;
        if root {
            // SAFETY: the caller gives exclusive access to this live range before issuing DMA.
            let header = unsafe { std::slice::from_raw_parts(memory.addr().as_ptr(), 40) };
            if &header[..8] == b"IMGCMETA" {
                formats[usize::from(device.start() != 0)].copy_from_slice(&header[24..40]);
            }
        }
        // SAFETY: the header borrow ended and the caller holds the range until completion.
        let accepted = unsafe { self.spdk.submit_write(token, device, memory) };
        if root && accepted.is_ok() {
            self.witness.formats.set(formats);
        }
        accepted
    }

    #[inline]
    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.spdk.reservation_limits()
    }
    #[inline]
    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.spdk.check_reservation_report(bytes)
    }
    #[inline]
    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        let name = match &command {
            ReservationCommand::Register { .. } => "Register",
            ReservationCommand::Acquire { .. } => "Acquire",
            ReservationCommand::Report { .. } => "Extended Report",
            _ => "Preempt",
        };
        // SAFETY: the caller holds the range for the forwarded command.
        let accepted = unsafe { self.spdk.submit_reservation(token, command, memory) };
        if !self.witness.cleared.get() {
            match &accepted {
                Ok(()) if self.pending.len() < self.pending.capacity() => {
                    self.pending.push((token, name));
                }
                Ok(()) => self
                    .witness
                    .gate
                    .borrow_mut()
                    .push(format!("{name} submitted untracked")),
                Err(refusal) => self
                    .witness
                    .gate
                    .borrow_mut()
                    .push(format!("{name} refused {:?}", refusal.reason)),
            }
        }
        accepted
    }
    #[inline]
    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        if self.pending.is_empty() {
            self.spdk.pick_completions(sink);
            return;
        }
        self.scratch.clear();
        let limit = sink.remaining().min(self.scratch.capacity());
        self.spdk
            .pick_completions(&mut CompletionSink::new(&mut self.scratch, limit));
        for done in self.scratch.drain(..) {
            if let Some(at) = self
                .pending
                .iter()
                .position(|(token, _)| *token == done.token)
            {
                let (_, name) = self.pending.swap_remove(at);
                self.witness.gate.borrow_mut().push(format!(
                    "{name} {:?} {:?}",
                    done.status.classify(0),
                    done.status
                ));
            }
            if sink.push(done).is_err() {
                crate::hold("a completion found no room in the caller's sink");
            }
        }
    }
    fn quiesce(&mut self) -> QuiesceStatus {
        self.spdk.quiesce()
    }
    fn service(&mut self) {
        self.spdk.service();
    }
    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.spdk.attach_facts()
    }
}
