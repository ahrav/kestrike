//! The form of `cell_form.rs` for the cell of the start commit that the baseline's executor is built from. No `mod` line names this file and no build of this tree compiles it: the recipe of that executor copies it over `cell_form.rs` when it lays the module over the start commit's tree. It holds the same functions with the same signatures as `cell_form.rs`, each calling the start commit's form of the cell's item: `guarded`, the judge's guard, `tenures`, the cell's values of a tenure, and `agreed`, which holds for every numbers over this cell. No `cfg`, feature, environment variable or line of a manifest selects a form, so both executors are built with one set of compiler flags. The file holds nothing of the measure.

use std::path::Path;

use super::super::cell::binding::Recorded;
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

/// The cell's values of a tenure in the state directory `state`. `admitted` holds the device and inode numbers of the directory the run was admitted in, or `None` where they could not be read, and the start commit's cell has no member for them. `stand::tenured` takes the same numbers as its own argument and refuses a tenure whose numbers were not read ahead of its bind, and one whose lock holds another directory directly behind it: over this cell that hold is the only one. The numbers name the admitted directory only while their reader holds a descriptor of that directory open, from the read to the tenure's comparison of its lock with them: the numbers of a directory that was removed can pass to another.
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

/// Whether `of`, the cell's values of a tenure, state the admitted directory by the numbers `admitted`. The start commit's cell holds no member for the numbers, so its values agree with every numbers: `stand::tenured` holds a tenure to the numbers it is handed and to nothing in these values.
pub(super) fn agreed(of: &Tenures<'_>, admitted: (u64, u64)) -> bool {
    let _ = (of, admitted);
    true
}
