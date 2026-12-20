//! The cases of the FIS controller's checks and bounds, each over decoded inputs that
//! [`crate::fis_support`] builds: the rejection table run through the checks in [`rejections`], the
//! reads the checks make without a check of their own in [`reads`], each bound in [`bounds`], the lane's
//! close over hardware manifests in [`close`], the campaign budget of the checked-in profiles in
//! [`budget`], and the module's source in [`source`].
//!
//! The cases of the FIS controller's library: the section's rules, the whole-file write, the custody
//! marker, the marks, the deadline rules, the fakes of the seam, and the named cases of the write's
//! and the poll's rules. Each expected value is the rule's on the row's input.
//!
//! The cases of the call and what it reads: the real call in [`aws`], the reply readers in
//! [`replies`], the target check in [`targets`], and the template and the binding in [`template`].
//!
//! The cases of the template's end behind a run: the discovery and the deletion in [`deletion`],
//! the listing of the deleted template's experiments in [`listing`], and the binding of a start the
//! listing names in [`late_start`].

#![cfg(target_os = "linux")]

mod admitted;
mod aws;
mod behind_cleanup;
mod binding;
mod bounds;
mod budget;
mod call_sites;
mod campaign;
mod case_support;
mod cleanup;
mod close;
mod close_out;
mod close_out_cleanup;
mod close_out_deletion;
mod deadlines;
mod deletion;
mod entry;
mod entry_lines;
mod fakes;
mod finish;
mod finished;
mod fixed;
mod judge;
mod judged;
mod lane_bounds;
mod lane_case;
mod late_start;
mod launched;
mod listing;
mod marker;
mod marks;
mod process;
mod reads;
mod rejections;
mod replies;
mod requests;
mod restoration;
mod revision;
mod run;
mod run_multi;
mod section;
mod self_test;
mod signalled;
mod source;
mod targets;
mod template;
mod tool;
mod twins;
mod under_the_campaign;
mod watch;
mod whole;

use std::path::Path;

use kestrike_tools::fis_controller::{
    Error, check_attachments, check_episode, check_grace, check_manifest, check_operator,
    check_profiles, positive_seconds,
};
use kestrike_tools::hardware_lane;
use kestrike_tools::json::Text;

use crate::fis_support::Inputs;

/// The check that stops a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Check {
    Poll,
    Operator,
    Manifest,
    Episode,
    Profiles,
    Attachments,
    Grace,
}

/// What stops a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// A rejection, or a refusal of the poll, with its sentence.
    Rejected(Text),
    /// A poll that spells no number.
    NoNumber,
    /// A whole number of seconds past the largest float.
    Overflow,
    /// A lane that names an item past the end of a list of the hardware manifest.
    OutOfRange,
}

/// The checks of a run in the controller's order, over the hardware manifest at `hardware`: the poll,
/// the contract, the profiles file and the episode name, then, for the chosen profiles, their phases
/// against their cases, their attachment modes and their cleanup against the kill grace. The first
/// check that stops the run, with what stops it.
pub(crate) fn checks(inputs: &Inputs, hardware: &Path) -> Result<(), (Check, Stop)> {
    positive_seconds(&inputs.poll).map_err(|error| {
        let stop = match error {
            hardware_lane::Error::Refused(sentence) => Stop::Rejected(sentence),
            hardware_lane::Error::NoNumber => Stop::NoNumber,
            hardware_lane::Error::System(error) => panic!("a text's read fails with {error}"),
        };
        (Check::Poll, stop)
    })?;
    let rejected = |check| {
        move |error: kestrike_tools::fis_controller::Rejected| {
            (check, Stop::Rejected(error.sentence().clone()))
        }
    };
    let failed = |check| move |error: Error| (check, stop(error));
    let (manifest, names, aws) = (&inputs.profiles, &inputs.names, inputs.aws_seconds);
    let operator = check_operator(&inputs.operator).map_err(rejected(Check::Operator))?;
    let manifest = check_manifest(manifest).map_err(rejected(Check::Manifest))?;
    check_episode(&inputs.episode, &manifest).map_err(rejected(Check::Episode))?;
    check_profiles(&manifest, names, &operator, aws).map_err(failed(Check::Profiles))?;
    check_attachments(&manifest, names, &operator).map_err(rejected(Check::Attachments))?;
    check_grace(&manifest, names, &operator, aws, inputs.grace, hardware)
        .map_err(failed(Check::Grace))
}

/// What stops a run for `error`.
pub(crate) fn stop(error: Error) -> Stop {
    match error {
        Error::Rejected(error) => Stop::Rejected(error.sentence().clone()),
        Error::Overflow => Stop::Overflow,
        Error::OutOfRange => Stop::OutOfRange,
    }
}
