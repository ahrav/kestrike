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
//! and its `mod` line to the start commit's tree, copies the second form over the first and every other file unchanged.
//! No `cfg`, feature or environment variable selects a form.
//!
//! Two files of this directory are this tree's alone: the parent declares `ceiling.rs` and `ceiling_tests.rs` by their
//! path and no `mod` line here names them, so a build of a copy of the directory leaves them out.
//!
//! The cases run over the simulated rig and need no device.

mod host_form;
mod host_form_tests;
mod sizing;
mod sizing_tests;
mod tenure;
mod tenure_tests;
