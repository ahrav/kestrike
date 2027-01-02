//! The fixture clock: a scripted physical-clock provider for tests, and the lab clock, the one provider of this
//! module that a lab build reaches. The module compiles in the test build, under the lab cfg and under the
//! feature `measure`, so a default build's one provider is `SegmentV2`. A build under the feature `measure`
//! reaches the scripted provider, as the test build does.
//!
//! The scripted provider hands out queued readings in order, repeats the last one once the queue is spent, and reads untrusted with `Untrusted::NoSnapshot` until a reading is queued.
//!
//! A test keeps the `ClockScript` handle to queue readings, count reads and record, at each read, a value an observer returns, such as the number of monotonic samples a test platform handed out, which orders the reading against those samples.
//!
//! The lab clock (`lab_clock`) reads the fixture's fixed trusted interval on every read. It has no queue, no
//! observer, no untrusted form and no runtime override. A lab owner reads it where the key `clock` of its
//! configuration reads `fixture` or is absent, and reads `SegmentV2` where the key reads `segment`: the owner
//! binary's start builds its providers of the kind the word names, and this module holds no switch. A process
//! that reads the lab clock does not advance its portable
//! deadlines across a restart, a warm restart under it counts only with the filled keys covered by a published
//! checkpoint, and a volume written under it is wiped before any use outside the lab: no run under it is
//! evidence for a trusted clock or for expiry across a restart or a takeover. Every tenure that loads a
//! checkpoint or a suffix written under it reads it as well: no record names the provider that wrote a
//! deadline, so a change of provider, inside the lab too, starts on a wiped volume and an emptied store. The
//! lab door, `host::lab`, states both directions of that mismatch and holds the whole list of the limits a
//! run's record states.

#[cfg(any(test, feature = "measure"))]
use std::collections::VecDeque;
#[cfg(any(test, feature = "measure"))]
use std::sync::{Arc, Mutex};

#[cfg(any(test, feature = "measure"))]
use super::clock::Untrusted;
use super::clock::{ClockScale, PhysicalClock, Reading, Trust};

#[cfg(any(test, feature = "measure"))]
type Observer = Box<dyn Fn() -> usize + Send>;

/// The earliest bound of `ScriptedClock::trusted`'s reading and of the lab clock's: 2023-11-14T22:13:20Z in nanoseconds since the Unix epoch.
pub(crate) const TEST_EARLIEST: u64 = 1_700_000_000_000_000_000;

/// The width of that reading, in nanoseconds: 2 ms.
pub(crate) const TEST_WIDTH: u64 = 2_000_000;

#[cfg(any(test, feature = "measure"))]
#[derive(Default)]
struct Script {
    queue: VecDeque<Reading>,
    last: Option<Reading>,
    observer: Option<Observer>,
    observed: Vec<usize>,
}

/// The shared handle to a [`ScriptedClock`]'s script.
#[cfg(any(test, feature = "measure"))]
#[derive(Clone, Default)]
pub(crate) struct ClockScript(Arc<Mutex<Script>>);

#[cfg(any(test, feature = "measure"))]
impl ClockScript {
    /// Appends `readings` to the queue.
    pub(crate) fn queue(&self, readings: &[Reading]) {
        self.0
            .lock()
            .unwrap()
            .queue
            .extend(readings.iter().copied());
    }

    /// Queues one trusted reading `[earliest, latest]`.
    pub(crate) fn trusted(&self, earliest: u64, latest: u64) {
        self.queue(&[Reading {
            earliest,
            latest,
            trust: Trust::Trusted,
        }]);
    }

    /// Records `observer`'s value at every later read.
    #[cfg(test)]
    pub(crate) fn observe(&self, observer: impl Fn() -> usize + Send + 'static) {
        self.0.lock().unwrap().observer = Some(Box::new(observer));
    }

    /// The observer's value at each read since [`observe`](Self::observe), in read order.
    #[cfg(test)]
    pub(crate) fn observed(&self) -> Vec<usize> {
        self.0.lock().unwrap().observed.clone()
    }
}

/// A provider that reads its [`ClockScript`] on its own scale.
#[cfg(any(test, feature = "measure"))]
pub(crate) struct ScriptedClock(ClockScript, ClockScale);

#[cfg(any(test, feature = "measure"))]
impl ScriptedClock {
    /// A boxed provider on [`ClockScale::UtcSmeared`] with an empty script, and the script's handle.
    pub(crate) fn with_script() -> (Box<dyn PhysicalClock>, ClockScript) {
        Self::on(ClockScale::UtcSmeared)
    }

    /// A boxed provider on `scale` with an empty script, and the script's handle.
    pub(crate) fn on(scale: ClockScale) -> (Box<dyn PhysicalClock>, ClockScript) {
        let script = ClockScript::default();
        (Box::new(Self(script.clone(), scale)), script)
    }

    /// A boxed provider whose script stays empty, so every reading is untrusted.
    #[cfg(test)]
    pub(crate) fn untrusted() -> Box<dyn PhysicalClock> {
        Self::with_script().0
    }

    /// A boxed provider that reads `[TEST_EARLIEST, TEST_EARLIEST + 2 ms]`, trusted, on every read.
    pub(crate) fn trusted() -> Box<dyn PhysicalClock> {
        let (clock, script) = Self::with_script();
        script.trusted(TEST_EARLIEST, TEST_EARLIEST + TEST_WIDTH);
        clock
    }

    /// A boxed provider whose `count` readings, trusted, stand 1 ms apart from `from_ms` behind [`TEST_EARLIEST`] on.
    /// Each read past the last returns the last.
    #[cfg(test)]
    pub(crate) fn running(from_ms: u64, count: u64) -> Box<dyn PhysicalClock> {
        let (clock, script) = Self::with_script();
        for at in from_ms..from_ms + count {
            let earliest = TEST_EARLIEST + at * 1_000_000;
            script.trusted(earliest, earliest + TEST_WIDTH);
        }
        clock
    }
}

#[cfg(any(test, feature = "measure"))]
impl super::clock::sealed::Sealed for ScriptedClock {}

#[cfg(any(test, feature = "measure"))]
impl PhysicalClock for ScriptedClock {
    fn scale(&self) -> ClockScale {
        self.1
    }

    fn read(&mut self) -> Reading {
        let mut script = self.0.0.lock().unwrap();
        if let Some(value) = script.observer.as_ref().map(|observer| observer()) {
            script.observed.push(value);
        }
        if let Some(reading) = script.queue.pop_front() {
            script.last = Some(reading);
        }
        script
            .last
            .unwrap_or(Reading::untrusted(Untrusted::NoSnapshot))
    }
}

/// The lab clock's provider: it holds no state, so every read returns the same reading.
#[cfg(kestrike_lab)]
struct LabClock;

#[cfg(kestrike_lab)]
impl super::clock::sealed::Sealed for LabClock {}

#[cfg(kestrike_lab)]
impl PhysicalClock for LabClock {
    fn scale(&self) -> ClockScale {
        ClockScale::UtcSmeared
    }

    fn read(&mut self) -> Reading {
        Reading {
            earliest: TEST_EARLIEST,
            latest: TEST_EARLIEST + TEST_WIDTH,
            trust: Trust::Trusted,
        }
    }
}

/// The lab clock: a boxed provider on [`ClockScale::UtcSmeared`] that reads
/// `[TEST_EARLIEST, TEST_EARLIEST + 2 ms]`, trusted, on every read, the reading of the test build's
/// `ScriptedClock::trusted`. It is the one item through which a lab build gets a provider of this module, for
/// an owner and for a standby alike, and it stands under the lab cfg alone.
#[cfg(kestrike_lab)]
pub fn lab_clock() -> Box<dyn PhysicalClock> {
    Box::new(LabClock)
}
