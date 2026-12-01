//! The module reads workload files and generates a tape for one measured run.
//!
//! The production module files and the `measure-tape` root restrict imports to `std` and this
//! module, and the test `the_sealed_files_name_nothing_outside_the_module_and_std` checks the
//! import restriction.

macro_rules! accessors {
    (copied { $($name:ident: $type:ty),* $(,)? } borrowed { $($by:ident: $view:ty),* $(,)? }) => {
        $(pub fn $name(&self) -> $type { self.$name })*
        $(pub fn $by(&self) -> &$view { &self.$by })*
    };
}

pub mod bounds;
pub mod fio;
pub mod input;
pub mod judge;
pub mod reader;
pub mod samples;
pub mod sha256;
pub mod tape;
pub mod targets;
pub mod workload;
