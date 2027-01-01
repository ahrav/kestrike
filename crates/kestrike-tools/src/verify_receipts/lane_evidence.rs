//! The evidence files a completed receipt of each lane binds by digest. Credit refuses a
//! completed receipt that lacks the digest of one of them, so a lane's verdict rests on the raw
//! files its judge reads.

use super::checker::TAG_COMPARE;
use super::fault::Fault;
use super::receipt::declared_lanes;
use super::values::member;
use crate::json::{Text, Value};
use crate::python;

/// The selection judge reads these raw files.
pub(super) const SELECTED: [&str; 4] = ["list.txt", "ignored.txt", "run.txt", "exit.txt"];

const REPORTED: [&str; 2] = ["report.json", "pins.txt"];
const IDENTIFIED: [&str; 3] = ["report.json", "identity.json", "pins.txt"];

/// A fuzz lane's record, pins and exit code, each target's timed run, each worker target's seed
/// pass, and the planted control's run.
const FUZZ: [&str; 11] = [
    "fuzz.json",
    "pins.txt",
    "exit.txt",
    "run.txt",
    "campaign.txt",
    "record.txt",
    "wire.txt",
    "campaign-seeded.txt",
    "record-seeded.txt",
    "wire-seeded.txt",
    "campaign-control.txt",
];

/// `fixed` returns the files a lane of `job` binds whatever its module, or nothing for a job
/// with no declared evidence. `qualified` and `fuzz` say whether the inventory declares the job
/// as a qualified test lane or as a fuzz lane; a job's own entry decides ahead of both.
fn fixed(job: &str, qualified: bool, fuzz: bool) -> Vec<&'static str> {
    let with = |head: &[&'static str], tail: &[&'static str]| [head, tail].concat();
    match job {
        job if TAG_COMPARE.contains(&job) => {
            with(&IDENTIFIED, &["extents.json", "callers.txt", "exit.txt"])
        }
        "quint" => with(&IDENTIFIED, &["quint.txt", "results.json"]),
        "tlc" => with(&IDENTIFIED, &["tlc.txt", "results.json"]),
        "kani" => with(
            &IDENTIFIED,
            &["kani-list.json", "kani-list.d", "Cargo.lock"],
        ),
        "rc11" | "genmc" => IDENTIFIED.to_vec(),
        "verus" => with(
            &IDENTIFIED,
            &["verus.txt", "verus.d", "cargo.d", "tree.txt"],
        ),
        "sweep" => with(&REPORTED, &SELECTED),
        "miri" => with(&with(&REPORTED, &["controls.txt"]), &SELECTED),
        "qemu" => with(
            &with(&REPORTED, &["qualified.json", "guest.json"]),
            &SELECTED,
        ),
        "asan" => with(&with(&REPORTED, &["qualified.json"]), &SELECTED),
        _ if fuzz => FUZZ.to_vec(),
        _ if qualified => with(&REPORTED, &SELECTED),
        "loom" => with(&with(&REPORTED, &["loom-env.txt"]), &SELECTED),
        "workspace" => with(
            &with(
                &REPORTED,
                &["unheld.txt", "contract.txt", "peak-rss.txt", "lab-test.txt"],
            ),
            &SELECTED,
        ),
        _ => Vec::new(),
    }
}

/// `lane_evidence` returns the evidence files a completed receipt of `job` binds, in the
/// lane's declared order: the job's fixed files; for the Miri lane also `control-<N>.txt` for
/// each control of the inventory, from 1; and for the Kani lane also `profile_files`, the run
/// record and the batch files the Kani judge declares for a declared profile, which the caller
/// passes empty for every other lane and for a profile the declaration lacks.
///
/// # Errors
///
/// `lane_evidence` returns a fault where the inventory's `qualified` lanes are no object of
/// objects, and for the Miri lane where the inventory holds no `miri.controls` with a length.
pub fn lane_evidence(
    inventory: &Value,
    job: &Text,
    profile_files: &[Text],
) -> Result<Vec<Text>, Fault> {
    let qualified = declared_lanes(inventory, true)?.contains(job);
    let fuzz = declared_lanes(inventory, false)?.contains(job);
    let name = job.to_str().unwrap_or_default();
    let mut files: Vec<Text> = fixed(name, qualified, fuzz)
        .into_iter()
        .map(Text::from)
        .collect();
    if name == "kani" {
        files.extend(profile_files.iter().cloned());
    }
    if name == "miri" {
        let controls = member(member(inventory, "miri")?, "controls")?;
        let count = python::len(controls).ok_or_else(|| {
            Fault::new(
                "TypeError",
                format!(
                    "object of type '{}' has no len()",
                    python::type_name(controls)
                ),
            )
        })?;
        files.extend((1..=count).map(|index| Text::from(format!("control-{index}.txt"))));
    }
    Ok(files)
}

#[cfg(test)]
#[path = "lane_evidence_tests.rs"]
mod tests;
