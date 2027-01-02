//! The raw driver of the class `characterization`, which runs fio on the kernel node of a Multi-Attach io2 volume and prints the volume's figures under the ids of a table that its caller hands in. The driver of the kind `io2` is private to the module `io2`. This module writes it again for the cases of its siblings: such a case calls `driver::characterized` with a `conversion::Table` of its own measure's ids.
//!
//! `stand_in` stands for the two tools, and a sibling's case runs the driver over it with no device. It is visible in the hardware tests and no further.
//!
//! The module calls the cell and the module `io2` through what they show their siblings, and no other sibling. Its files build in this tree and in the tree of the io2 kind's start commit. There they stand beside the whole `io2` directory of commit `70364d3588b8`, its case files included: its sealed files have the digests that `verification/measurement/targets/workload-io2.json` pins, which alone select no commit, and its `tenure_tests.rs` holds the helpers that this module's cases take. This tree's later `io2` calls cell items that the start tree lacks, and the compiled form also forwards to `serial_named` of this tree's `io2::measure`, which the start tree's `io2` lacks. So the module's own files call items that both trees hold with one signature. `cell_form` holds the calls that differ, in this tree's form, and `cell_form.start.rs`, which no `mod` line names, holds the same functions in that commit's form and is laid over it there.
//!
//! `forms_tests` holds each function, constant and macro that is written again to the one it repeats in this tree's `io2/characterize.rs` or `io2/measure.rs`, the read of an attribute in `node.rs` to the one of `io2/cell_form.start.rs`, and the probe in `probe.rs` to the one of `cell/measure.rs`, but for the differences it lists. It holds the two forms of `cell_form` to each other by their names and signatures, and the start form's rule on a program's supplier to the cell's and its `serial_named` to the one of `io2/measure.rs`. The pinned files word some refusals otherwise, so the first of the two cases fails in the start tree, and so does the case of `admission_tests` on a discarded record, which that commit's cell does not know.

mod admission;
mod admission_tests;
mod alone;
mod cell_form;
pub(super) mod conversion;
pub(super) mod driver;
mod end;
mod fio;
mod forms_tests;
mod held;
mod left;
mod node;
mod notes;
mod own_node;
mod own_node_tests;
mod pinned;
mod probe;
mod raw;
mod receipt;
mod reserved;
mod run_tests;
pub(super) mod stand_in;
mod sums;
