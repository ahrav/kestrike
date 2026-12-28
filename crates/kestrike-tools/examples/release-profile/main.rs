//! `release-profile` writes the profile that guides the release build and states how well it fits
//! the present tree:
//!
//! ```text
//! release-profile write RECORDING --build WORDS... [--build WORDS...]
//! release-profile fit --build WORDS... [--build WORDS...]
//! ```
//!
//! Each `--build` opens the words of one build, as `scripts/release-build.sh` takes them. The tool
//! acts on the checkout it was built from, needs the component `llvm-tools` of the toolchain, and
//! runs on Linux. `write` exits 0 once the profile and its record stand in the checkout. `fit` exits
//! 0 where the profile fits and 1 where it does not. A refused command line, a failed build and a
//! file the tool cannot read exit 2 with one line on standard error.

#[cfg(target_os = "linux")]
mod built;
#[cfg(target_os = "linux")]
mod carry;
#[cfg(target_os = "linux")]
mod fit;
#[cfg(target_os = "linux")]
mod names;
#[cfg(target_os = "linux")]
mod reading;
#[cfg(target_os = "linux")]
mod records;
#[cfg(target_os = "linux")]
mod text;
#[cfg(target_os = "linux")]
mod write;

use std::process::ExitCode;

const USAGE: &str = "usage: release-profile write RECORDING --build WORDS... [--build WORDS...]\n       \
                     release-profile fit --build WORDS... [--build WORDS...]";

#[cfg(not(target_os = "linux"))]
fn main() -> ExitCode {
    eprintln!("release-profile: the tool runs on Linux alone\n{USAGE}");
    ExitCode::from(2)
}

#[cfg(target_os = "linux")]
fn main() -> ExitCode {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut groups = args.split(|word| word == "--build");
    let head = groups.next().unwrap_or_default();
    let builds: Vec<Vec<OsString>> = groups.map(<[OsString]>::to_vec).collect();
    let command = head.first().and_then(|word| word.to_str());
    let recording = match (command, &head[head.len().min(1)..]) {
        (Some("write"), [recording]) => Some(PathBuf::from(recording)),
        (Some("fit"), []) => None,
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    if builds.is_empty() || builds.iter().any(Vec::is_empty) {
        eprintln!("release-profile: each --build names the words of one build\n{USAGE}");
        return ExitCode::from(2);
    }
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let done = top
        .canonicalize()
        .map_err(|error| format!("{}: {error}", top.display()))
        .and_then(built::Run::new)
        .and_then(|mut run| {
            let done = match &recording {
                Some(recording) => write::write(&mut run, recording, &builds).map(|()| true),
                None => fit::fit(&mut run, &builds),
            };
            let _ = std::fs::remove_dir_all(&run.scratch);
            done
        });
    match done {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(sentence) => {
            eprintln!("release-profile: {sentence}");
            ExitCode::from(2)
        }
    }
}
