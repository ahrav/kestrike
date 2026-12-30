//! The read commands a volume keeps at its device, followed from the time the device holds them.
//!
//! A device that ends commands at a provisioned rate holds back what it is sent above that rate, and it need not end what it holds in the order it took it. A deeper table then adds no throughput and lengthens the time single commands stand at the device, while a read that waits in the volume for a command is served in slot order. [`ReadDepth`] keeps the read commands out a quarter above the count the device is working on: it estimates how many commands the device holds beyond those, lowers its limit by half of what that estimate stands above the quarter and raises it by one command while the estimate stands under it, as a sender sizes its window from its round trip (Brakmo and Peterson, *TCP Vegas: End to End Congestion Avoidance on a Global Internet*, 1995). The quarter is for a device that paces its rate command by command: working times vary, and with no command held such a device finds none to end at some of its turns. The depth reads the least holding time again at half the commands out, since a time measured at a depth the device cannot serve already holds a wait (Cardwell, Cheng, Gunn, Yeganeh and Jacobson, *BBR: Congestion-Based Congestion Control*, 2016).
//!
//! Invariants owned by this module:
//!
//! - BOUNDED: the limit stays within `floor..=most` and [`ReadDepth::limit`] is at least 1, so a volume with no read command out may submit one.
//! - LITTLE: an epoch's mean holding time is the time-sum of the commands out over the commands that ended in it (Little, *A Proof for the Queuing Formula L = λW*, 1961). Both come from readings of counts the volume keeps, so no command carries a time and a reading's work does not grow with the commands out.
//! - HELD: the commands an epoch reads as held are its time-sum of commands out, less its ended commands times the least holding time, over its time, rounded down; its mean commands out less those are the commands the device worked on, and a quarter of these, rounded down, is the epoch's slack. An epoch that reads [`HELD_MOST`] held commands or more above its slack lowers the limit: from the lesser of the limit and one above the epoch's mean commands out, by half of what the held commands stand above the slack, rounded down. An epoch that reads fewer held commands than its slack, or none, while a reading found the limit reached raises the limit by one. Every other epoch leaves it.
//! - LEAST: the least holding time is the last probe's, lowered by each later epoch that read less. A probe holds the limit at half of the lesser of the limit and one above the last epoch's mean commands out, rounded up, waits until no more commands than that are out and those have ended, and then reads [`PROBE`] ended commands. A probe starts behind the first epoch, then [`WATCH`] epochs behind the probe before it, [`WATCH_SHORT`] epochs where that probe read under seven eighths of the least time before it, and behind two epochs in a row that read enough held commands to lower the limit: a holding time that rose makes every epoch read held commands that the device does not hold, and the probe's reading replaces the least time.

use super::super::device::Disk;
use super::super::os::Platform;
use super::Volume;

/// Read commands that end in one epoch.
const EPOCH: u64 = 1024;

/// Read commands that end in one probe's reading: as many as in an epoch, so that a device which ends its commands in bursts moves a probe's time no further than an epoch's.
const PROBE: u64 = EPOCH;

/// Epochs between two probes while a probe reads no less than seven eighths of the least time before it.
const WATCH: u32 = 128;

/// Epochs behind a probe that read less than seven eighths of the least time before it: such a probe stood above what the device serves, and the next one stands lower.
const WATCH_SHORT: u32 = 8;

/// Held commands above an epoch's slack from which the epoch lowers the limit.
const HELD_MOST: u32 = 2;

/// Fraction bits of a holding time.
const FRACTION: u32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Probe {
    Off,
    /// The limit stands at the probe's until no more commands than that are out.
    Drain,
    /// The limit stands at the probe's while the commands the drain left end and the probe reads.
    Measure,
}

/// One reading of the volume's counts.
#[derive(Debug, Clone, Copy)]
struct Reading {
    at: u64,
    out: u32,
    submitted: u64,
}

/// The most read commands a volume keeps at its device, as the module states.
#[derive(Debug, Clone)]
pub(crate) struct ReadDepth {
    limit: u32,
    floor: u32,
    most: u32,
    last: Option<Reading>,
    /// The sum, over the epoch's readings, of the commands out times the time since the reading before.
    area: u64,
    /// The time the epoch's readings span.
    span: u64,
    /// The commands that ended in the epoch.
    ended: u64,
    /// Whether a reading of the epoch found as many commands out as the limit.
    bound: bool,
    /// Commands that have yet to end before a probe reads: those that were out when its drain ended.
    skip: u64,
    /// The least holding time, with [`FRACTION`] fraction bits; `u64::MAX` until an epoch ended.
    least: u64,
    /// Epochs until the next probe.
    wait: u32,
    /// Whether the epoch before this one read enough held commands to lower the limit.
    high: bool,
    /// The mean commands out of the last epoch, rounded down.
    out: u32,
    probe: Probe,
}

impl ReadDepth {
    /// A depth that starts at `most`, the volume's read share, and never falls under `floor`; `most` counts as at least 1 and `floor` as within `1..=most`.
    pub(crate) fn new(floor: u32, most: u32) -> Self {
        let most = most.max(1);
        Self {
            limit: most,
            floor: floor.clamp(1, most),
            most,
            last: None,
            area: 0,
            span: 0,
            ended: 0,
            bound: false,
            skip: 0,
            least: u64::MAX,
            wait: 1,
            high: false,
            out: 0,
            probe: Probe::Off,
        }
    }

    /// The most read commands out now: the limit, or while a probe runs the probe's, which LEAST states, and no fewer than the floor.
    #[inline]
    pub(crate) fn limit(&self) -> u32 {
        match self.probe {
            Probe::Off => self.limit,
            Probe::Drain | Probe::Measure => {
                let from = self.limit.min(self.out.saturating_add(1));
                from.div_ceil(2).max(self.floor)
            }
        }
    }

    /// Whether `out` read commands reach the limit.
    #[inline]
    pub(crate) fn full(&self, out: u32) -> bool {
        out >= self.limit()
    }

    /// Takes one reading: at `now`, on the timeline of the volume's ticks, `out` read commands stand at the device, those whose terminals the tick at `now` applies among them, and the volume has submitted `submitted` read commands in all. Readings come in the order of their times; one at the time of the reading before adds no time.
    pub(crate) fn read(&mut self, now: u64, out: u32, submitted: u64) {
        let reading = Reading {
            at: now,
            out,
            submitted,
        };
        let Some(last) = self.last.replace(reading) else {
            return;
        };
        let span = now.saturating_sub(last.at);
        // The commands submitted since the last reading are out or ended, so the rest of what was out ended.
        let ended = (submitted.saturating_sub(last.submitted) + u64::from(last.out))
            .saturating_sub(u64::from(out));
        if self.probe == Probe::Drain {
            if out <= self.limit() {
                self.probe = Probe::Measure;
                self.restart();
                self.skip = u64::from(out);
            }
            return;
        }
        if self.skip > 0 {
            self.skip = self.skip.saturating_sub(ended);
            return;
        }
        self.area = (self.area).saturating_add(u64::from(out).saturating_mul(span));
        self.span = self.span.saturating_add(span);
        self.ended = self.ended.saturating_add(ended);
        self.bound |= self.full(out);
        let epoch = match self.probe {
            Probe::Measure => PROBE,
            Probe::Off | Probe::Drain => EPOCH,
        };
        if self.ended < epoch || self.span == 0 {
            return;
        }
        let time = (u128::from(self.area) << FRACTION) / u128::from(self.ended);
        let time = u64::try_from(time).unwrap_or(u64::MAX);
        if self.probe == Probe::Measure {
            self.wait = match time < self.least - self.least / 8 {
                true => WATCH_SHORT,
                false => WATCH,
            };
            (self.least, self.high, self.probe) = (time, false, Probe::Off);
        } else {
            self.least = self.least.min(time);
            let high = self.step();
            self.wait = self.wait.saturating_sub(1);
            if self.wait == 0 || (high && self.high) {
                self.probe = Probe::Drain;
            }
            self.high = high;
        }
        self.restart();
    }

    /// Moves the limit by the epoch's held commands, as HELD states, and returns whether it read enough of them to lower the limit.
    fn step(&mut self) -> bool {
        let worked = (u128::from(self.ended) * u128::from(self.least)) >> FRACTION;
        let held = u128::from(self.area).saturating_sub(worked) / u128::from(self.span);
        let held = u32::try_from(held).unwrap_or(u32::MAX);
        self.out = u32::try_from(self.area / self.span).unwrap_or(u32::MAX);
        let slack = self.out.saturating_sub(held) / 4;
        if held >= slack.saturating_add(HELD_MOST) {
            let from = self.limit.min(self.out.saturating_add(1));
            self.limit = from.saturating_sub((held - slack) / 2).max(self.floor);
            return true;
        }
        if held < slack.max(1) && self.bound && self.limit < self.most {
            self.limit += 1;
        }
        false
    }

    /// Starts an epoch's sums again.
    fn restart(&mut self) {
        (self.area, self.span, self.ended, self.bound) = (0, 0, 0, false);
    }
}

impl<P: Platform, D: Disk> Volume<'_, '_, P, D> {
    /// From this call on the volume keeps no more read commands out than a [`ReadDepth`] between `floor` and its read share admits; a read past that limit waits in the waiting set as a read past the share does. A read command that is out stays out.
    pub(crate) fn follow_read_depth(&mut self, floor: u32) {
        self.depth = Some(ReadDepth::new(floor, self.read_commands));
    }

    /// The most read commands the followed depth admits now, or `None` on a volume that follows none.
    pub(crate) fn read_depth(&self) -> Option<u32> {
        self.depth.as_ref().map(ReadDepth::limit)
    }

    /// Whether the read commands out reach the limit of a followed depth.
    #[inline]
    pub(super) fn depth_full(&self) -> bool {
        (self.depth.as_ref()).is_some_and(|depth| depth.full(self.read_commands - self.read_free))
    }

    /// Gives the followed depth its reading at `now`, ahead of the terminals a tick at `now` applies.
    #[inline]
    pub(super) fn read_depth_at(&mut self, now: u64) {
        if let Some(depth) = &mut self.depth {
            let submitted = self.report.reads_submitted + self.report.following_sent;
            depth.read(now, self.read_commands - self.read_free, submitted);
        }
    }
}
