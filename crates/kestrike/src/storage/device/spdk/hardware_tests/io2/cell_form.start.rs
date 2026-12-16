//! The form of `cell_form.rs` for the cell of the start commit that the baseline's executor is built from. No `mod` line names this file and no build of this tree compiles it: the recipe of that executor copies it over `cell_form.rs` when it lays the module over the start commit's tree. It holds the same functions with the same signatures as `cell_form.rs`, each calling the start commit's form of the cell's item. No `cfg`, feature, environment variable or line of a manifest selects a form, so both executors are built with one set of compiler flags. The file holds nothing of the measure.

use std::path::Path;

use super::super::cell::binding::{OwnerLock, Recorded};
use super::super::cell::measure::{self, Steps, Tenures};
use super::super::cell::owner::Shape;
use super::super::cell::record::Unjudged;

/// The cell's guard of a judge run: `judge` runs only where `kept` says the samples file was published, and its lines stand where the reading of `clock` behind it lies inside `limit_us`. The start commit's cell takes what was kept as a `bool` and states the refusal's words itself.
pub(super) fn guarded(
    kept: bool,
    judge: impl FnOnce() -> Result<Vec<String>, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
) -> Result<Vec<String>, Unjudged> {
    measure::guarded(kept, judge, clock, limit_us)
}

/// Takes the owner lock of the state directory `state` and publishes `text` under it as the cell's samples file: the lock where it was taken, and the text's digest where the file was published. The start commit's cell takes the lock itself where its caller hands it none.
pub(super) fn published(state: &Path, text: &str) -> (Option<OwnerLock>, Option<String>) {
    measure::published(state, text, None)
}

/// The cell's values of a tenure in the state directory `state`. `admitted` holds the device and inode numbers of the directory the run was admitted in, or `None` where they could not be read, and the start commit's cell has no member for them. `stand::tenured` takes the same numbers as its own argument and refuses a tenure whose lock holds another directory, or whose numbers were not read, directly behind its bind: over this cell that hold is the only one.
pub(super) fn tenures<'t>(
    (state, admitted): (&'t Path, Option<(u64, u64)>),
    binding: &'t Recorded,
    shape: &'t Shape,
    scope: (&'t str, u64),
    limit_us: u64,
    boot: &'t str,
    binder: &'t dyn Steps,
) -> Tenures<'t> {
    let _ = admitted;
    Tenures {
        state,
        binding,
        shape,
        scope,
        limit_us,
        boot,
        binder,
    }
}
