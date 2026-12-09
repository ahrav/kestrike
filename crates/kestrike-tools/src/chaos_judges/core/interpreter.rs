//! The frozen judge scripts ran under Python 3.9.25. Under an address space limit
//! (`RLIMIT_AS`), the interpreter's own share of the address space decides which stage of a
//! script's run the limit refuses: its start, the load of the modules beside the script, the hash
//! of the judge's sources, the read of the ledger or a read of an evidence file. A [`Footprint`]
//! holds, for one script, the lowest limit at which the recorder's interpreter got past each of
//! those stages. The judge tool installs the footprint of its family with the room of its own
//! limit ([`install`]), and each stage of a judgement asks [`refused`] whether the script's
//! interpreter would exceed the limit at that stage.
//!
//! The recorder measured the footprints on aarch64 Linux with 4 KiB pages by starting each
//! script under `ulimit -v` in steps of 50 or 100 KiB. A limit within one step of a footprint's
//! value can give the neighbouring stage's result.
//!
//! The figures are those of the recorder's interpreter and C library, with the stored runs'
//! evidence. Those measurements set each stage's threshold on every host; the tool computes
//! the available room using the size of the host's own locale archive ([`room`]). Below a
//! script's load stage the interpreter's result changes with the limit, between a traceback,
//! an `ImportError` and a fatal error of its own; the tool gives `MemoryError` and exit 1 for
//! that whole stage.
//!
//! [`refused`] gives `false` in a process where no footprint is installed: before the first
//! [`install`] and after [`clear`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The kibibytes by which the lowest limit past the ledger's read stood above the lowest limit
/// past the sources' hash on each script the recorder measured it for. The two reservations
/// differ by 12,288 KiB.
const LEDGER_ABOVE_SOURCES: u64 = 12_200;

/// The locale archive the C library maps whole, where the address space has room for it, for a
/// locale other than `C` and `POSIX`.
pub const ARCHIVE: &str = "/usr/lib/locale/locale-archive";

/// The kibibytes the interpreter holds when the C library maps the locale archive.
const AHEAD_OF_ARCHIVE: u64 = 6_946;

/// The kibibytes by which every stage of a script stands higher with the archive mapped, above
/// the archive's own size.
const BESIDE_ARCHIVE: u64 = 446;

/// A stage of a script's run at which a refused reservation ends or turns the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Point {
    /// The interpreter starts and the script imports the standard modules it names itself.
    Start,
    /// The script reads and executes the modules beside it.
    Load,
    /// `main` hashes the judge's sources, each under a reservation of `SOURCE_BYTES + 1` bytes.
    Sources,
    /// `rows_of` reads the ledger under a reservation of `LEDGER_BYTES + 1` bytes.
    Ledger,
    /// The evidence reads `run.json` under a reservation of `EVIDENCE_BYTES + 1` bytes.
    First,
    /// The judge reads another evidence file, in its decision or in the digest pass.
    Later,
}

/// The lowest address space limits, in kibibytes, at which one script got past each stage
/// under `LC_ALL=C` on the recorder's host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Footprint {
    start: u64,
    load: u64,
    sources: u64,
    first: u64,
    later: u64,
}

impl Footprint {
    /// `new` takes the lowest limit past [`Point::Start`], [`Point::Load`], [`Point::Sources`],
    /// [`Point::First`] and [`Point::Later`], in kibibytes.
    ///
    /// # Panics
    ///
    /// `new` panics if a stage's limit is below the limit of the stage ahead of it, or if
    /// `first` is below the limit past [`Point::Ledger`].
    pub const fn new(start: u64, load: u64, sources: u64, first: u64, later: u64) -> Self {
        let made = Self {
            start,
            load,
            sources,
            first,
            later,
        };
        assert!(start <= load && load <= sources, "the stages ascend");
        assert!(made.least(Point::Ledger) <= first && first <= later);
        made
    }

    /// `least` gives the lowest limit, in kibibytes, at which the script got past `point`. The
    /// ledger's limit is the sources' plus [`LEDGER_ABOVE_SOURCES`].
    pub const fn least(&self, point: Point) -> u64 {
        match point {
            Point::Start => self.start,
            Point::Load => self.load,
            Point::Sources => self.sources,
            Point::Ledger => self.sources + LEDGER_ABOVE_SOURCES,
            Point::First => self.first,
            Point::Later => self.later,
        }
    }
}

/// The footprint of `chaos/judges/core/validity.py`.
pub const VALIDITY: Footprint = Footprint::new(17_850, 22_650, 28_500, 286_500, 287_250);

/// The footprint of `chaos/judges/core/invariant.py`.
pub const INVARIANT: Footprint = Footprint::new(18_100, 23_400, 29_300, 287_500, 288_000);

/// The footprint of `chaos/judges/ordering/figure.py`.
pub const FIGURE: Footprint = Footprint::new(19_500, 28_700, 30_200, 288_100, 288_900);

/// The footprint of `chaos/judges/ordering/validity.py`.
pub const ORDERING_VALIDITY: Footprint = Footprint::new(18_000, 27_300, 28_700, 286_900, 287_400);

/// The footprint of `chaos/judges/reach/reach.py`.
pub const REACH: Footprint = Footprint::new(18_000, 23_300, 29_900, 288_150, 288_650);

/// The footprint of `chaos/judges/reach/validity.py`.
pub const REACH_VALIDITY: Footprint = Footprint::new(17_900, 22_700, 29_300, 287_550, 288_050);

/// `room` returns the usable address space in kibibytes that the script's stages share. For
/// `Some(bytes)`, `mapped` is `bytes` rounded up to kibibytes. The C library maps the whole
/// archive for the interpreter when `limit >= mapped.saturating_add(AHEAD_OF_ARCHIVE)`, and
/// `room` then returns `limit.saturating_sub(mapped.saturating_add(BESIDE_ARCHIVE))`. In all
/// other cases, `room` returns `limit`.
pub fn room(limit: u64, archive: Option<u64>) -> u64 {
    match archive.map(|bytes| bytes.div_ceil(1024)) {
        Some(mapped) if limit >= mapped.saturating_add(AHEAD_OF_ARCHIVE) => {
            limit.saturating_sub(mapped.saturating_add(BESIDE_ARCHIVE))
        }
        _ => limit,
    }
}

/// The footprint and the room, in kibibytes, that [`install`] stored.
static HELD: Mutex<Option<(Footprint, u64)>> = Mutex::new(None);

fn held() -> MutexGuard<'static, Option<(Footprint, u64)>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `install` stores `footprint` and `room`, the kibibytes [`room`] gives for the process's
/// address space limit, for [`refused`], in place of what an earlier call stored.
pub fn install(footprint: Footprint, room: u64) {
    *held() = Some((footprint, room));
}

/// `clear` removes what [`install`] stored, so [`refused`] gives `false` again, and ends what
/// [`exhaust`] recorded.
pub fn clear() {
    *held() = None;
    EXHAUSTED.store(false, Ordering::Release);
}

/// `EXHAUSTED` is true if [`exhaust`] has recorded a system refusal of the tool's reservation
/// since the last [`clear`].
static EXHAUSTED: AtomicBool = AtomicBool::new(false);

/// `exhaust` records, in a process with an installed footprint, that the system refused the
/// tool a reservation at a stage the footprint let the script's interpreter pass. The
/// judgement then ends as the script ends at an uncaught `MemoryError`.
pub fn exhaust() {
    if held().is_some() {
        EXHAUSTED.store(true, Ordering::Release);
    }
}

/// `exhausted` returns true if [`exhaust`] has recorded a refusal since the last [`clear`].
pub fn exhausted() -> bool {
    EXHAUSTED.load(Ordering::Acquire)
}

/// `refused` holds where the installed room is below the installed footprint's limit past
/// `point`: the script's interpreter was refused a reservation at that stage under the same
/// limit.
pub fn refused(point: Point) -> bool {
    held().is_some_and(|(footprint, room)| room < footprint.least(point))
}

#[cfg(test)]
#[path = "interpreter_tests.rs"]
mod tests;
