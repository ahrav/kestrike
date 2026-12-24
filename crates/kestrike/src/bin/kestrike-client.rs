//! `crates/kestrike/help/kestrike-client.md`, the text below, is the
//! program's one statement of its steps and their words, its records, its
//! lines and its reason codes. `--help` or `-h` as the one word prints it.
//!
#![doc = include_str!("../../help/kestrike-client.md")]

use std::ffi::OsString;
use std::process::ExitCode;

use kestrike::failover::rollout::Family;
use kestrike::version::{self, Access, Format};

const REVISION: Option<&str> = version::revision(option_env!("KESTRIKE_SOURCE_REVISION"));

const FORMATS: [Format; 2] = [
    Format::Family(Family::Mappings, Access::Reads),
    Format::Family(Family::Frame, Access::Both),
];

fn main() -> ExitCode {
    let words: Vec<OsString> = std::env::args_os().skip(1).collect();
    let own = words.iter().position(|word| word == "--");
    let own = &words[..own.unwrap_or(words.len())];
    if version::asked(own) || own.first().is_some_and(|word| word == "version") {
        return ExitCode::from(version::answer("kestrike-client", REVISION, &FORMATS));
    }
    let notify = std::env::var_os("NOTIFY_SOCKET");
    ExitCode::from(kestrike::native::run_client(words, notify))
}
