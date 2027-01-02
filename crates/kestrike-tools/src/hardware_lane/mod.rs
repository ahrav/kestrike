//! The rules a hardware run's controller applies to its inputs and the rules that judge a decoded record
//! of a run: the check of a hardware manifest and its platform rows, an episode name, a seconds value, the
//! constants of the hardware lane that the controller
//! starts, and the judgment of a decoded receipt, platform row or profile. [`judge_profile`] judges
//! whether a profile's receipts earn credit.
//!
//! A failed manifest, episode-name or seconds check returns an [`Error`]: the read's system error, text
//! that is no number, or a refusal with its sentence. A rule that reads a decoded receipt, platform row
//! or profile ([`judge_profile`], [`judge_order`], [`unmatched_acknowledgements`], [`recorded_defects`],
//! [`passing_summary`] and the rules of `record.rs`) returns its fault as
//! a [`Text`](crate::text::Text). [`judge_launch`] returns its reasons, empty for a credit, or a
//! [`LaunchError`] where it gives no judgment: the manifest's [`Error`], the caller's registry error
//! unchanged, or a fault text. [`judge()`] returns an error for a failed write alone.
//! Where several checks of a manifest fail, the refusal names the first in the check's
//! order, which visits the platform rows, then the profiles, in document order. Inside a profile the
//! profile's own checks run before each role and each of its cases; one of them reads the roles in order
//! up to the first that holds `kill`, so a later role's shape can refuse the profile first.
//! `check_profile` checks the client indices' uniqueness after `check_role` has passed every role.
//!
//! The check reads a decoded value by Python's rules: `==` compares integers, floats and booleans by their
//! numeric values, exactly where an integer meets a float, and a boolean counts as an integer in rules
//! that accept the boolean type. A key read acts on an object alone. An iteration, a set and a count take
//! an object's keys, an array's items and a string's code points, and `in` takes an object's keys, an
//! array's items and a string's substrings. Where a value's kind is one Python cannot read at a point of
//! the check, such as an array read by key, the check refuses at that point with a statement of the shape
//! after `malformed hardware manifest: `.
//!
//! The module's I/O acts on the paths and streams its caller supplies. [`read_manifest`],
//! [`judge_launch`] and [`judge()`] read the manifest. [`judge()`] also reads receipts and writes to the
//! streams its caller passes. [`judge_run_files`] reads the files of a run beside the receipts its
//! caller read, each from the place [`receipt_place`] gave, as [`judge()`] reads them. [`registry_rows`] reads the inventory, the registry and the catalog of
//! the checkout its caller names.
//!
//! [`registry_rows`] is the registry check that a caller hands [`judge_launch`] and the lane's
//! roles. Its rule stands in this module so that the module's build-time digest, which a readiness
//! receipt records for the hardware lane, changes with it.

mod arguments;
mod artifact;
mod constants;
mod defects;
mod error;
mod judge;
mod manifest;
mod order;
mod profile;
mod record;
#[cfg(test)]
#[path = "recorded_tests.rs"]
pub(crate) mod recorded;
mod registry;
mod shape;

pub use arguments::{PLATFORM_NAMED_BY, episode_name, finite_seconds, platform_refusal};
pub use artifact::artifact_name;
pub use constants::{
    CASE_KEYS, CHANNEL, CONTROLLER_SECONDS, CUSTODY_DIR, DISPOSITIONS, ENVELOPE_FIELDS,
    ENVIRONMENT_NAME, EPISODE_NAME, HELD, IDENTITY_LINES, INTERRUPTED, MANIFEST, OBSERVED,
    OBSERVER_SECONDS, OPTIONAL_PROFILE_KEYS, PROFILE_KEYS, ROLE_KEYS, STOP_SECONDS, UNREAD,
    identity_lines, is_environment_name, is_episode_name, manifest_path,
};
pub use defects::{passing_summary, recorded_defects};
pub use error::Error;
pub use judge::{LaunchError, judge, judge_launch, judge_run_files, receipt_place};
pub use manifest::{check_manifest, read_manifest};
#[cfg(target_os = "linux")]
pub(crate) use manifest::{predecessors, read_checked};
pub use order::{judge_order, unmatched_acknowledgements};
#[cfg(target_os = "linux")]
pub(crate) use profile::profile_lane;
pub use profile::{ENVELOPE, judge_profile};
pub use record::{
    MAPPINGS_FORMAT, PATH_INPUTS, acknowledged_exchange, case_arguments, declared_inputs_differ,
    envelope_gaps, function_gap, manifest_refusal, mappings_identity, mappings_path, ordinal,
    platform_defect, recorded_row, stray_untracked,
};
pub use registry::registry_rows;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use registry::rows_through;
