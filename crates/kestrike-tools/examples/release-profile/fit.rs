//! `release-profile fit --build WORDS... [--build WORDS...]` states how much of the committed
//! profile the present tree can still use.
//!
//! The tool builds each `--build` instrumented, reads its names and reads the committed profile
//! against them ([`super::reading`]). It exits 1 where either share of the reading is under the
//! bound, and names the largest functions that do not fit, each with its share of all counts and
//! with what the builds hold of it.

use std::ffi::OsString;

use super::built::Run;
use super::reading::judged;
use super::write::PROFILE;

/// `fit` reads the committed profile against the instrumented builds of `builds`, writes the
/// reading's lines and returns whether the profile fits.
pub fn fit(run: &mut Run, builds: &[Vec<OsString>]) -> Result<bool, String> {
    let profile = run.profile(&[run.top.join(PROFILE)])?;
    let mut built = Vec::new();
    for (at, words) in builds.iter().enumerate() {
        built.push(run.built(at, words)?.1);
    }
    let reading = judged(&profile, &built);
    for line in reading.lines() {
        println!("{line}");
    }
    Ok(reading.fits())
}
