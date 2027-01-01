//! The tenure that a measure of the device kind `io2` runs on, whose own duties run the capture pass. Each serving turn
//! hands the caller's watch the one client of the owner's endpoint.
//!
//! `io2` steps its capture pass itself and publishes nothing, and the gated owner serves one operation at a time over
//! a pool of at most 4,096 slots. `tenure` builds an owner by hand from the product's parts: the store lane on a
//! thread of its own, the duties under a capture policy, and the serving loop with the duties' turn in its hook, so
//! the pass, its encode on the recovery helpers and its Publish on the lane are the duties' own. `sizing` plans that
//! tenure's layout, storage, policy and endpoint for a workload's population, sizes and concurrency. The owner is a
//! fixture's owner: its endpoint is the wire fixture's with a place for each request of the shape's concurrency, and no
//! value of it is a deployed host's. `client` is the
//! product's wire client over the owner's memory link, with a flight for each request that a front lets stand at once, and
//! `front` starts a tape's rows through it from their intended times on, or a load's in a closed loop. A row that falls due
//! while every flight is taken starts behind its intended time, with its wait inside its sample. Both live on the
//! owner's thread, where the watch steps the front in each of its two calls a serving turn. The module holds no timed span
//! of a measure.
//!
//! The module's files are laid over the tree of the start commit that the kind's baseline is built from, so they call
//! only what that tree and this one hold with one signature. One file is the exception and has two forms:
//! `host_form.rs`, which the `mod` line names, holds each call whose form differs between the two trees in this
//! tree's form, and `host_form.start.rs`, which no `mod` line names, holds the same functions with the same
//! signatures in the start commit's form. The lay is by hand, beside the one of `io2`'s recipe: it adds this directory
//! and its `mod` line to the start commit's tree, copies the second form over the first and every other file unchanged.
//! No `cfg`, feature or environment variable selects a form.
//!
//! Three files name what the start commit's tree lacks, so the module builds over this tree alone until those calls stand
//! in the form file. `tenure.rs` names `Endpoint::body_check_cpus`, `Release::Refused` and `Storage::stray`. `client.rs`
//! names the wire client's `put_first` with the cut of a fill's fragments, the two classes of an endpoint's PUTs, and the
//! cell's `Outcome::Mismatched`. The case files name those members of the client too, and the front's cases three members
//! of this tree's frame header beside them.
//!
//! The cases run over the simulated rig and need no device.

mod client;
mod client_tests;
mod front;
mod front_tests;
mod host_form;
mod host_form_tests;
mod sizing;
mod sizing_tests;
mod tenure;
mod tenure_tests;
