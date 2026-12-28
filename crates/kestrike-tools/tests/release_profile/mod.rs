//! The cases of the tool `release-profile`, an example target of this crate. This test executable
//! compiles the tool's modules that start no child from their own files, so its cases call the
//! functions the tool runs.

#![cfg(target_os = "linux")]

#[path = "../../examples/release-profile/carry.rs"]
mod carry;
#[path = "../../examples/release-profile/names.rs"]
mod names;
#[path = "../../examples/release-profile/reading.rs"]
mod reading;
#[path = "../../examples/release-profile/records.rs"]
mod records;
#[path = "../../examples/release-profile/text.rs"]
mod text;

mod carry_cases;
mod reading_cases;
mod text_cases;
