//! The tenure that a measure of the device kind `io2` runs on, whose own duties run the capture pass. Each serving turn
//! hands the caller's watch the one client of the owner's endpoint.
//!
//! `io2` steps its capture pass itself and publishes nothing, and the gated owner serves one operation at a time over
//! a pool of at most 4,096 slots. `tenure` builds an owner by hand from the product's parts: the store lane on a
//! thread of its own, the duties under a capture policy, and the serving loop with the duties' turn in its hook, so
//! the pass, its encode on the recovery helpers and its Publish on the lane are the duties' own. `sizing` plans that
//! tenure's layout, storage, policy and endpoint for a workload's population, sizes and concurrency. `client` is the
//! product's wire client over the owner's memory link, with a flight for each of the workload's concurrent requests, and
//! `front` plays a tape's rows through it at their intended times, or a load's in a closed loop. Both live on the
//! owner's thread, where the watch steps the front in each of its two calls a serving turn.
//!
//! `hit` plays the timed span of hits from that watch: the load, the span between two namings of a capture, and the
//! naming behind its close. `passes` bounds from below the share of a timed span for which a pass of the duties stood in
//! flight, and `witness` asks the storage for the pass itself, by whose answers a hit span prints its row or none. `fill`
//! plays the timed span of fills behind the one of hits, over the same tenure. `log` samples the suffix log at its two ends
//! and holds the gate by which the log was at work between them, and `gaps` measures the time between its passes. `rows`
//! holds the ids of the measure's rows and finds them in a candidate's targets file, `span` cuts the tape's rows for a span
//! and holds the rule by which a span prints its row, and `record` states the working values of a run. `bound` plays both
//! spans over the volume that a run bound, and `measure` is the run itself.
//!
//! The module's files are laid over the tree of the start commit that the kind's baseline is built from, so they call
//! only what that tree and this one hold with one signature. One file is the exception and has two forms:
//! `host_form.rs`, which the `mod` line names, holds each call whose form differs between the two trees in this
//! tree's form, and `host_form.start.rs`, which no `mod` line names, holds the same functions with the same
//! signatures in the start commit's form. The lay is by hand, beside the one of `io2`'s recipe: it adds this directory
//! and its `mod` line to the start commit's tree, copies the second form over the first and every other file unchanged.
//! It also widens the names of one test switch in that tree, `WAIT_RECOVERY`, by three lines under the test
//! configuration: in `storage/volume/helpers.rs`, `storage/volume/mod.rs` and `storage/mod.rs`.
//! No `cfg`, feature or environment variable selects a form.
//!
//! The cases run over the simulated rig and need no device, but for the ignored case of `measure`, which is the measured run
//! on the kind's cell.

mod bound;
mod bound_tests;
mod client;
mod client_tests;
mod fill;
mod fill_tests;
mod front;
mod front_tests;
mod gaps;
mod gaps_tests;
mod hit;
mod hit_tests;
mod host_form;
mod host_form_tests;
mod log;
mod log_tests;
mod measure;
mod measure_tests;
mod passes;
mod passes_tests;
mod record;
mod rows;
mod rows_tests;
mod sizing;
mod sizing_tests;
mod span;
mod span_tests;
mod tenure;
mod tenure_tests;
mod witness;
mod witness_tests;
