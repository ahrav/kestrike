//! `release-profile write RECORDING --build WORDS... [--build WORDS...]` writes the committed profile
//! and its record from the raw profiles of a recording.
//!
//! `RECORDING` is a JSON object with the members `commit`, 40 hexadecimal digits, and `programs`, a
//! list. A program holds `program`, `command`, `source`, `host` and `drive`, each a text; `phases`,
//! a list of objects with a text `phase` and an integer `seconds`; `profiles`, a list of the paths
//! of its raw profiles; and, where `source` is `outside`, a text `ground`, the reason the program
//! is none of the repository. Every other member, and a repeated one, is refused.
//!
//! Each `--build` names one build that takes the profile. The tool builds it instrumented, reads its
//! names and carries each recorded name to it ([`crate::names`]). The profile holds a recorded
//! function under each name of a build that has its symbol with the same shape hash, with the counts
//! of the records that meet in one name added. A recorded function that no build names so is left
//! out and counted in the record.

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use kestrike_tools::python::hexdigest;

use super::built::Run;
use super::carry::{Build, Program, carried};
use super::names::Places;
use super::records::{record, recording, text};
use super::text::written;

pub const PROFILE: &str = "crates/kestrike/profile/aarch64.profdata";

const RECORD: &str = "crates/kestrike/profile/aarch64.json";

/// `published` writes `bytes` to a new file beside `path`, syncs it and renames it over `path`.
fn published(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let staged = path.with_extension(format!("staged-{}", std::process::id()));
    let failed = |error: std::io::Error| format!("{}: {error}", staged.display());
    let mut file = fs::File::create_new(&staged).map_err(failed)?;
    let written = std::io::Write::write_all(&mut file, bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&staged, path));
    written.map_err(|error| {
        let _ = fs::remove_file(&staged);
        failed(error)
    })
}

/// The scan passes a profile of at most this many bytes.
const BOUND: usize = 4 << 20;

/// `write` reads the recording at `recording`, builds each of `builds` instrumented and publishes
/// the profile and its record in the checkout.
pub fn write(run: &mut Run, recording_at: &Path, builds: &[Vec<OsString>]) -> Result<(), String> {
    let stated = fs::read_to_string(recording_at)
        .map_err(|error| format!("{}: {error}", recording_at.display()))?;
    let (commit, stated) = recording(&stated)?;
    let mut programs = Vec::new();
    for (stated, profiles) in stated {
        let name = text(&stated, "program", "a program")?.to_owned();
        let profile = run.profile(&profiles)?;
        programs.push(Program {
            stated,
            name,
            profile,
        });
    }
    let mut built = Vec::new();
    for (at, words) in builds.iter().enumerate() {
        let (programs, profile) = run.built(at, words)?;
        let places = Places::new(&profile);
        built.push(Build { programs, places });
    }
    let (profile, given) = carried(&programs, &built)?;
    let (as_text, sparse) = (run.file(".txt"), run.file(".profdata"));
    fs::write(&as_text, written(&profile))
        .map_err(|error| format!("{}: {error}", as_text.display()))?;
    run.merged("-sparse", &[as_text], &sparse)?;
    let bytes = fs::read(&sparse).map_err(|error| format!("{}: {error}", sparse.display()))?;
    if bytes.len() > BOUND {
        return Err(format!(
            "the profile holds {} bytes, over the {BOUND} a tree may hold",
            bytes.len()
        ));
    }
    let digest = hexdigest(&bytes);
    let compiler = run.compiler()?;
    let record = record(&digest, &compiler, &commit, &programs, &built, &given)?;
    published(&run.top.join(PROFILE), &bytes)?;
    published(&run.top.join(RECORD), record.as_bytes())?;
    println!(
        "release-profile: wrote {PROFILE}: {} bytes, sha256 {digest}, {} functions",
        bytes.len(),
        profile.records.len()
    );
    for (build, given) in built.iter().zip(&given) {
        for carried in given {
            println!(
                "release-profile: {} takes {} functions of {} and leaves {}",
                build.programs.join(" and "),
                carried.functions,
                carried.program,
                carried.left
            );
        }
    }
    Ok(())
}
