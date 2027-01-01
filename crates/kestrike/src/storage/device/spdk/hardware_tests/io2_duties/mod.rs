//! The tenure that a measure of the device kind `io2` runs on, whose own duties run the capture pass. No client reaches
//! it in this module.
//!
//! `io2` steps its capture pass itself and publishes nothing, and the gated owner serves one operation at a time over
//! a pool of at most 4,096 slots. `tenure` builds an owner by hand from the product's parts: the store lane on a
//! thread of its own, the duties under a capture policy, and the serving loop with the duties' turn in its hook, so
//! the pass, its encode on the recovery helpers and its Publish on the lane are the duties' own. `sizing` plans that
//! tenure's layout, storage, policy and endpoint for a workload's population, sizes and concurrency.
//!
//! The module's files are laid over the tree of the start commit that the kind's baseline is built from, so they call
//! only what that tree and this one hold with one signature. One file is the exception and has two forms:
//! `host_form.rs`, which the `mod` line names, holds each call whose form differs between the two trees in this
//! tree's form, and `host_form.start.rs`, which no `mod` line names, holds the same functions with the same
//! signatures in the start commit's form. The lay is by hand, beside the one of `io2`'s recipe: it adds this directory
//! without its two ceiling files, and its `mod` line, to the start commit's tree, takes the `mod` lines of `ceiling` and
//! `ceiling_tests` out of the copy of this file, copies the second form over the first and every other file unchanged.
//! No `cfg`, feature or environment variable selects a form.
//!
//! `ceiling` calls the sibling `io2_ceiling`, which that tree does not hold, so a copy of this file that declares it does
//! not build there. The two ceiling files are laid there by themselves, on the lay that the doc of `io2_ceiling` states
//! for its own files: beside the whole `io2` directory of commit `70364d3588b8`, its case files included, and not this
//! tree's later `io2`, which calls cell items that the start tree lacks, and beside this tree's `io2_ceiling`, each of
//! the two with its `cell_form.start.rs` copied over its `cell_form.rs`, with the `mod` lines of the three modules and a
//! root of this one that declares `ceiling` and `ceiling_tests` alone. A build of that lay shows nothing of the lay of
//! the whole directory.
//!
//! The cases of `tenure_tests` run over the simulated rig, and those of `sizing_tests` hold the plan by its figures and
//! against such a rig. The case of `host_form_tests` and the third of `ceiling_tests` compare two source files each and
//! start no tool, and the first two of `ceiling_tests` run the driver over the stand-in of `io2_ceiling`. None needs a
//! device. The ignored case of `ceiling` alone runs on a volume, and it opens no tenure.

mod host_form;
mod host_form_tests;
mod sizing;
mod sizing_tests;
mod tenure;
mod tenure_tests;

mod ceiling;
mod ceiling_tests;
