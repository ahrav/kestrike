//! `Lump` holds what headroom needs to complete one free run of the largest charge from neighbours: where the run it is growing ends, and how long the policy's victims alone have left the placeable units short.
//!
//! A full volume of small objects returns its SIEVE victims wherever they lie, so their units join no run of the largest charge `c` however many are evicted. The lump is the page allocator's lumpy reclaim. While the placeable units read short, each victim is the policy's until those victims have given up [`PATIENCE`] charges of units with no placeable unit gained; an object of the largest size among them returns a whole charge by itself, and a workload that holds such objects seldom waits that long. Past that wait the next policy victim starts a run, and each further victim is the resident whose extent starts where the run so far ends, until the run and the free units beside it cover `c` units. A lump therefore costs at most `c` units of residents for one whole charge, whatever the volume holds.
//!
//! The state is five words of process memory beside the maintenance cursor. The selection finds a run's next neighbour by one pass over the slot records, which a step funds only where its allowance covers a visit of every record. A step that cannot fund the pass leaves the run waiting for the next step; a second such step in a row ends the run, and headroom goes on with the policy's victims.
//!
//! Every writer holds the pool gate or runs between two gate holds of the one maintenance caller, so the orderings are relaxed.

use std::sync::atomic::{AtomicU64, Ordering};

const NONE: u64 = u64::MAX;

/// Charges of units the policy's victims give up, with the placeable units short and none gained, before a run starts. A working value: a run's neighbours leave whatever their visited bits, so the wait bounds the share of victims the policy did not choose.
pub(crate) const PATIENCE: u64 = 16;

#[derive(Debug)]
pub(crate) struct Lump {
    /// The unit behind the growing run's last victim, [`NONE`] while no run grows.
    end: AtomicU64,
    /// Units the growing run covers: its victims' extents and the free units beside them.
    len: AtomicU64,
    /// Units the policy's victims gave up since the placeable units last rose or covered the watermark.
    waited: AtomicU64,
    /// The placeable units at the last reading.
    seen: AtomicU64,
    /// Nonzero while the run waits for a step that funds the pass over the slot records.
    owed: AtomicU64,
}

impl Lump {
    pub(crate) const fn new() -> Self {
        Self {
            end: AtomicU64::new(NONE),
            len: AtomicU64::new(0),
            waited: AtomicU64::new(0),
            seen: AtomicU64::new(0),
            owed: AtomicU64::new(0),
        }
    }

    /// A headroom reading: `placeable` units stand, and `covered` says they cover the watermark with no eviction in flight counted. The wait starts over where they cover it or rose since the last reading.
    pub(crate) fn watch(&self, placeable: u64, covered: bool) {
        if covered || placeable > self.seen.load(Ordering::Relaxed) {
            self.waited.store(0, Ordering::Relaxed);
        }
        self.seen.store(placeable, Ordering::Relaxed);
    }

    /// A policy victim gave up `units` while the placeable units read short.
    pub(crate) fn wait(&self, units: u64) {
        let waited = self.waited.load(Ordering::Relaxed).saturating_add(units);
        self.waited.store(waited, Ordering::Relaxed);
    }

    /// Whether the policy's victims have given up [`PATIENCE`] charges of `charge` units since the wait started.
    pub(crate) fn spent(&self, charge: u64) -> bool {
        self.waited.load(Ordering::Relaxed) >= PATIENCE.saturating_mul(charge)
    }

    /// The growing run's end and the units it covers so far, `None` while no run grows.
    pub(crate) fn cursor(&self) -> Option<(u64, u64)> {
        let end = self.end.load(Ordering::Relaxed);
        (end != NONE).then(|| (end, self.len.load(Ordering::Relaxed)))
    }

    /// The run now ends at `end` and covers `len` units.
    pub(crate) fn grow(&self, end: u64, len: u64) {
        self.end.store(end, Ordering::Relaxed);
        self.len.store(len, Ordering::Relaxed);
        self.owed.store(0, Ordering::Relaxed);
    }

    /// A step could not fund the pass for the run's next neighbour. Returns whether the run waits for the next step; a second such step in a row ends the run.
    pub(crate) fn owe(&self) -> bool {
        let waits = self.owed.load(Ordering::Relaxed) == 0;
        if waits {
            self.owed.store(1, Ordering::Relaxed);
        } else {
            self.stop();
        }
        waits
    }

    /// Ends the run: it is complete, or its next neighbour cannot leave.
    pub(crate) fn stop(&self) {
        self.end.store(NONE, Ordering::Relaxed);
        self.owed.store(0, Ordering::Relaxed);
    }
}
