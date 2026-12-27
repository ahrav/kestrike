#![cfg(target_os = "linux")]
//! Cases of the `judge-quint` words `judge`, `pins`, `derive`, `properties` and `shard`, started
//! as this build's binary on evidence that [`evidence`] generates.

mod credit;
mod derive;
mod evidence;
mod judge;
mod launcher;
mod observed;
mod pins;
mod properties;
mod scenarios;
mod shard;

pub(crate) use self::evidence::shard_of;
