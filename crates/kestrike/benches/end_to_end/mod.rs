//! The program `kestrike-end-to-end`: the measuring driver of the tools crate, run over the hosted
//! client through an adapter, with the driver's samples file as its output. The root under
//! `src/bin` takes this module by a `path` attribute, and this module takes the driver's eight
//! files the same way, beside each other in one module, as those files are written to be
//! compiled outside their crate.
//!
//! Invariants owned by this module:
//!
//! - ABOVE THE HANDLE: the adapter reaches a cache through [`adapter::Hosted`] alone, the seam
//!   whose every call is one call of the hosted client's public handle. No file here names the
//!   request driver, its transport or an engine's client.
//! - A CLIENT AND NO OWNER: the program starts one hosted client through the library's own
//!   start, as a service does, and starts no owner and names no gate.
//! - THE DRIVER'S FILES AS THEY STAND: the eight files are compiled from the tools crate's own
//!   directory and changed by nothing here. What the driver needs of a build, of a patch set
//!   and of a clock it takes from this program through the values of its entry and through its
//!   client interface.

// The interface names the driver's own thread for a client that has none; this program's client
// states its runtime's thread, so a build of this program can construct no such value.
#[allow(
    dead_code,
    reason = "an item of the driver's interface that this client does not use"
)]
#[path = "../../../kestrike-tools/src/tools/measure_drive/client.rs"]
mod client;
#[path = "../../../kestrike-tools/src/tools/measure_drive/closed.rs"]
mod closed;
#[path = "../../../kestrike-tools/src/tools/measure_drive/content.rs"]
mod content;
#[path = "../../../kestrike-tools/src/tools/measure_drive/driver.rs"]
mod driver;
#[path = "../../../kestrike-tools/src/tools/measure_drive/plan.rs"]
mod plan;
#[path = "../../../kestrike-tools/src/tools/measure_drive/samples.rs"]
mod samples;
#[path = "../../../kestrike-tools/src/tools/measure_drive/steady.rs"]
mod steady;
#[path = "../../../kestrike-tools/src/tools/measure_drive/tape.rs"]
mod tape;

mod adapter;
mod hosted;
mod program;
mod settings;

#[cfg(test)]
mod adapter_tests;
#[cfg(test)]
mod double_tests;
#[cfg(test)]
mod hosted_tests;
#[cfg(test)]
mod program_tests;
#[cfg(test)]
mod settings_tests;

pub(crate) use program::main;
