//! The device kind `io2`: one Multi-Attach io2 volume on its owner host, bound as the binder's kind `ebs`. The ignored case `measure` runs two arms on one tape and one seed: the arm "capture", a tenure of its own whose hits run with a stepped capture pass in flight, and then the arm "none", the cell's five phases. The ignored case `characterize` runs fio on the volume's kernel node through the cell's tools runner and prints the raw volume's figures under the ids of the kind's rows, and the ignored case `judged` reads the record a measure run published and prints the one result line the cell's controller reads. Every item of the cell is called through its `pub(crate)` surface.
//!
//! The module's files are laid over the tree of the start commit that the baseline's executor is built from, so they call only items of the cell that both that tree and this one hold with one signature. One file is the exception and has two forms: `cell_form.rs` holds each call of a cell item whose form differs between the two cells, in the form this tree's cell takes, and `cell_form.start.rs`, which no `mod` line names, holds the same functions in the form the start commit's cell takes. The recipe of the baseline's executor copies the second over the first, and every other file is laid unchanged. That rule makes the module write again what the newer cell alone holds or what the cell keeps private: the gate (`measure::gate`), the hand-back of an unfinished bind (`measure::unwound`), the driver (`measure::measured`) and the tenure over the bound volume (`stand::tenured`, `stand::driven`). The tenure's setup and the capture tenure's zeroing and open call the cell's steps that take a directory and hand them the held form of the owner lock's directory (`tenure::held_form`), a path through the lock's own descriptor: each step acts in the locked directory, whatever its name leads to by then, through items that both cells hold.
//!
//! Four fixtures of the module's cases are open to one sibling module of the hardware tests in this tree, the cases of `batch`, which take them from `tenure_tests` and write none of them again: `Entry` and `entries`, the listing of every entry below a directory, `names`, the names in a directory, and `furnished`, which gives a directory what a cell's state directory holds between two runs. The `mod` line of `tenure_tests` is open to the hardware tests for them.

pub(super) mod admission;
mod admission_tests;
pub(super) mod cell_form;
mod characterize;
mod characterize_tests;
mod judged;
mod judged_tests;
pub(super) mod measure;
mod measure_tests;
pub(super) mod pass;
mod pass_tests;
pub(super) mod relay;
mod relay_tests;
pub(super) mod stand;
pub(super) mod stand_tests;
pub(super) mod tenure;
pub(super) mod tenure_tests;
