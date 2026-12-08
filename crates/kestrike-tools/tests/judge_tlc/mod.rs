#![cfg(target_os = "linux")]
//! Each case runs `judge-tlc` on the checkout's top and on an evidence directory that
//! [`fixture::Fixture`] writes.

mod credit;
pub(crate) mod fixture;
mod identity;
mod logs;
mod refusals;
mod replay;
mod words;
