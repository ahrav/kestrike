//! The lab build's word `run`: the command line of one incarnation of an owner, its configuration and its key
//! file, each judged ahead of every access, and one line behind them that says where the word ends.
//!
//! `run --config FILE --incarnation N --ended LABEL`, in this order:
//!
//! 1. The command line is read: `N` is the incarnation its starter assigns the run, and `LABEL` the label of
//!    the volume's last end, or `none`. Another form ends the run with status 2 and the usage text.
//! 2. The configuration at `FILE` is loaded, and then the key file its `keys` line names, for that
//!    configuration's own clients and PUT grant. A refusal of either ends the run with status 2 and the
//!    loader's refusal.
//! 3. Behind the three the word ends: one line says so, with the incarnation and the label as they were read,
//!    and the status is 1.
//!
//! What a run keeps: of the host's files it reads the configuration and the key file and no other. Their
//! loader (`kestrike::host::config`) also reads, under `/proc`, the caller's user and the kernel's overflow
//! user ID, holds each directory above the two files by an open that opens nothing of it, and reaches each
//! file a second time through the descriptor it holds. A run builds no start value, takes no lock, constructs
//! no gate and reaches no device, store or port, so it starts no owner. The statuses stand in one table
//! (`exits`), which the usage text prints.

mod exits;
mod start;

pub(crate) use start::invoked;

#[cfg(test)]
#[path = "../run_tests.rs"]
mod tests;
