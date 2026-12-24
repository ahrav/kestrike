//! A delegating wrapper over the restart's device trait: it keeps the times of the self Preempt-and-Abort and the
//! bytes of every Report, and changes no step of the sequence it carries.

use std::time::Instant;

use crate::failover::evidence::Pair;
use crate::failover::identity::Exhid;
use crate::failover::restart::{Device, Driver, Failed};
use crate::storage::{LineagePreempt, SelfPreempt};

/// What a [`Tapped`] device saw of one restart.
#[derive(Debug, Default)]
pub(crate) struct Taps {
    /// The self Preempt-and-Abort: the time taken ahead of its step, the time behind its return, and how it ended.
    pub(crate) preempt: Option<(Instant, Instant, Result<(), Failed>)>,
    /// Each Report that ended with success, whole, with the time of its return: Report #1, then Report #2.
    pub(crate) reports: Vec<(Instant, Vec<u8>)>,
}

/// A restart device that passes every step to `device` unchanged and notes what [`Taps`] holds.
pub(crate) struct Tapped<'d, D: Device> {
    device: &'d mut D,
    taps: Taps,
}

impl<'d, D: Device> Tapped<'d, D> {
    pub(crate) fn new(device: &'d mut D) -> Self {
        Self {
            device,
            taps: Taps::default(),
        }
    }

    pub(crate) fn into_taps(self) -> Taps {
        self.taps
    }
}

impl<D: Device> Device for Tapped<'_, D> {
    fn start(&mut self) -> Result<(), Driver> {
        self.device.start()
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.device.ready()
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.device.set_host_id(exhid)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        let bytes = self.device.report()?;
        self.taps.reports.push((Instant::now(), bytes.clone()));
        Ok(bytes)
    }

    fn preempt(&mut self, preempt: SelfPreempt) -> Result<(), Failed> {
        let start = Instant::now();
        let ended = self.device.preempt(preempt);
        self.taps.preempt = Some((start, Instant::now(), ended));
        ended
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.device.register(own)
    }

    fn preempt_lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.device.preempt_lineage(preempt)
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        self.device.acquire(own)
    }
}
