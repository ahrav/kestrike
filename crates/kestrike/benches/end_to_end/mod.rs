//! The program `kestrike-end-to-end`: the measuring driver of the tools crate, run over the hosted
//! client through an adapter, with the driver's samples file as its output. The root beside this
//! file, which one bin table of the crate's manifest names, takes this module by a `path`
//! attribute, and this module takes the driver's eight files the same way, beside each other in
//! one module, as those files are written to be compiled outside their crate.
//!
//! Invariants owned by this module:
//!
//! - ABOVE THE HANDLE: the adapter reaches a cache through [`adapter::Hosted`] alone, the seam
//!   whose every call of a cache is one call of the hosted client's public handle, and for the
//!   peer rows two. From the handle the seam reads the runtime's clock, the counters, with a
//!   span of turns opened or without, and at a phase's bound the CPU time of the runtime's
//!   polling thread, which the handle reads from that thread's own clock; beside the handle
//!   it reads the host's wall clock alone, for the header. No file
//!   here names the request driver, its transport or an engine's client. The volume's
//!   statistics page is no call of a cache: the adapter asks it of a child of the program,
//!   which runs the command the settings file names, and reads the seam's clock for the wait.
//!   Neither is the stop request: the adapter and the program read it of the library's guard
//!   of the process's stop signals, which the program holds around its client.
//! - A CLIENT AND NO OWNER: the program starts one hosted client through the library's own
//!   start, as a service does, and starts no owner and names no gate. Ahead of that start it
//!   makes the two children of `page_command`, where the settings file names one, and it
//!   makes no process behind it.
//! - THE DRIVER'S FILES AS THEY STAND: the eight files are compiled from the tools crate's own
//!   directory and changed by nothing here. What the driver needs of a build, of a patch set
//!   and of a clock it takes from this program through the values of its entry and through its
//!   client interface.
//!
//! The directory holds no `main.rs`, so Cargo infers no bench target from it.

// The interface names the driver's own thread for a client that takes its turns in the driver's
// calls alone. This program's client states its runtime's thread and the interface's provided
// answer states neither, so no build of this program constructs that value.
#[expect(
    dead_code,
    reason = "an item of the driver's interface that this client does not use"
)]
#[path = "../../../kestrike-tools/src/tools/measure_drive/client.rs"]
mod client;
#[path = "../../../kestrike-tools/src/tools/measure_drive/closed.rs"]
mod closed;
#[path = "../../../kestrike-tools/src/tools/measure_drive/content.rs"]
mod content;
// The driver calls one method of the determinism lint's list, `std::thread::Builder::spawn`, for
// the thread that writes the lines of the load's progress, so that no turn of the load waits for
// the write of a line. The expectation stands at the declaration and so covers the
// whole file in this program.
#[expect(
    clippy::disallowed_methods,
    reason = "the writer of the load's progress is a thread of a measuring program on a host, which no simulated code runs"
)]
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
mod page;
mod program;
mod settings;

#[cfg(test)]
mod adapter_tests;
#[cfg(test)]
mod double_tests;
#[cfg(test)]
mod hosted_tests;
#[cfg(test)]
mod page_tests;
#[cfg(test)]
mod program_tests;
#[cfg(test)]
mod settings_tests;

pub(crate) use program::main;
