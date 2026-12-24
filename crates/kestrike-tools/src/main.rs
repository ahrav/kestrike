//! The binary takes the checkout's top level and a tool name, runs the tool with the remaining arguments
//! and exits with the tool's code. A missing or unknown tool name exits 2.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use kestrike_tools::tools;

// `process::spawned` reads the library's `crt-static` flag, so the Linux executable must match that flag.
#[cfg(target_os = "linux")]
const _: () = assert!(kestrike_tools::process::CRT_STATIC == cfg!(target_feature = "crt-static"));

/// The binary allocates from the system allocator through `Refusing`, which passes each call on
/// and, once a tool has armed it, ends the process with that tool's line where the system
/// allocator returns null.
#[global_allocator]
static HEAP: tools::chaos_validate_contract::Refusing<std::alloc::System> =
    tools::chaos_validate_contract::Refusing(std::alloc::System);

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let [top, tool, rest @ ..] = args.as_slice() else {
        let _ = writeln!(
            io::stderr(),
            "kestrike-tools: usage: kestrike-tools TOP TOOL [ARGUMENT ...]"
        );
        return ExitCode::from(2);
    };
    #[cfg(target_os = "linux")]
    if tool == tools::reach_measure::NAME
        && let Some((word, words)) = rest.split_first()
        && word == "hold"
    {
        return ExitCode::from(unsafe { tools::reach_measure::hold(words) });
    }
    let Some(entry) = tool.to_str().and_then(tools::entry) else {
        let _ = writeln!(
            io::stderr(),
            "kestrike-tools: no tool is named {}; the tools are {}",
            tool.to_string_lossy(),
            tools::NAMES.join(", ")
        );
        return ExitCode::from(2);
    };
    ExitCode::from(entry(&PathBuf::from(top), rest))
}
