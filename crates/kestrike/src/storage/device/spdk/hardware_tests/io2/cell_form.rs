//! The module's calls of the cell's items whose form differs between the two trees the module is built in, each as one function that takes what both forms need. This file is the form for this tree's cell, and the module's `mod` line names it. `cell_form.start.rs` holds the same functions with the same signatures for the cell of the start commit that the baseline's executor is built from, and the recipe of that executor copies it over this file when it lays the module over that tree. No `cfg`, feature, environment variable or line of a manifest selects a form, so both executors are built with one set of compiler flags. Every other file of the module calls these functions and writes none of these calls itself. The file holds nothing of the measure.

use std::path::Path;

use super::super::cell::binding::Recorded;
use super::super::cell::measure::{Steps, Tenures};
use super::super::cell::owner::Shape;

/// The cell's values of a tenure in the state directory `state`. `admitted` holds the device and inode numbers of the directory the run was admitted in, or `None` where they could not be read. This tree's cell has a member for them, which its own tenure holds its lock to, and the start commit's cell has none. Where the numbers were not read the member holds zeros, and no step reads them: `stand::tenured` takes the same numbers as its own argument and refuses a tenure without them directly behind its bind, ahead of every step that takes these values. Over the start commit's cell that hold of `stand::tenured` is the only one. The numbers name the admitted directory only while their reader holds a descriptor of that directory open, from the read to the tenure's comparison of its lock with them: the numbers of a directory that was removed can pass to another.
pub(super) fn tenures<'t>(
    (state, admitted): (&'t Path, Option<(u64, u64)>),
    binding: &'t Recorded,
    shape: &'t Shape,
    scope: (&'t str, u64),
    limit_us: u64,
    boot: &'t str,
    binder: &'t dyn Steps,
) -> Tenures<'t> {
    Tenures {
        state,
        admitted: admitted.unwrap_or_default(),
        binding,
        shape,
        scope,
        limit_us,
        boot,
        binder,
    }
}

/// Whether `of`, the cell's values of a tenure, state the admitted directory by the numbers `admitted`. This tree's cell holds the numbers in a member, so values that were built for one directory are told from a tenure that is asked for in another; the start commit's cell holds none, and its form agrees with every numbers.
pub(super) fn agreed(of: &Tenures<'_>, admitted: (u64, u64)) -> bool {
    of.admitted == admitted
}
