//! The stand-in runs in a private directory for each row, including its backing and state files.

#![cfg(target_os = "linux")]

mod recorded;
mod setup;
mod sleeping;
mod texts;
mod tool;

/// The namespace case that `scripts/test-inventory.json` schedules beside the eight of the recorded
/// consoles. A run of the binder over the stand-in names it in `FAKE_NAMESPACE_CASE`, and the
/// stand-in reports it with the eight.
pub(crate) const LATER_CASE: &str =
    "bind::network_tests::a_namespace_finds_a_proxy_entry_by_its_key_or_shows_it_absent";
