#![cfg(target_os = "linux")]
//! Recorded validator invocations compare both streams, the exit status and the files left by each call.

mod command;
mod contract;
mod contract_child;
mod contract_freeze;
mod contract_host;
mod harness;
mod limit_streams;
mod locale_host;
mod provenance;
mod roots;
mod stopper;
mod support;
mod terminal;
mod whole;
