//! The library tests write and start `sh` stand-ins; the tests for an ignored SIGCHLD, signals the
//! supervisor receives, standard input and the command line start the built binary, whose tool
//! `scan-research-artifacts` starts the stand-in `git` that its case puts ahead of the host's
//! `PATH`. The cases of `lookups` start the built binary's word `native-install lookups`, which
//! asks the witness of the library's start ahead of its probes, beneath the filters of
//! `support`. A case signals only a child it holds unreaped, through a process descriptor of
//! that child or through its `Child` handle, and reads every other process's end from a holders'
//! FIFO.

#![cfg(target_os = "linux")]

mod binary;
mod ends;
mod lookups;
mod recorders;
mod stalled;
pub(crate) mod support;
