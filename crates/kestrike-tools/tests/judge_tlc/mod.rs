#![cfg(target_os = "linux")]
//! Each case runs `judge-tlc` on the checkout's top, or on a scratch copy of its registry and models,
//! and on an evidence directory that [`fixture::Fixture`] writes.

mod credit;
pub(crate) mod fixture;
mod identity;
mod logs;
mod refusals;
mod words;
