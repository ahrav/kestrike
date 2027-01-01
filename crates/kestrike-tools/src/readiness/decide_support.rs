//! The made wave of the cases of `decide`, set to the two committed example files.
//!
//! The judgment is the recorded record with every gate lifted under the recorded evidence, every
//! item of which passes. The evidence is of 3 and 4 January 2027 in the place of its recorded days,
//! and the launch role is `launch`, the name that the examples hold. The texts of the releases and
//! of the build record are written by hand.

use super::receipt::tests::{lifted, replaced};
use crate::hit_gate::Refusal;
use crate::json::{self, Object, Value};
use crate::measurement_frame::edits_support::apply;
use crate::measurement_frame::test_support::members;
use crate::python::hexdigest;
use crate::text::Text;

/// 2027-01-04T09:00:00Z, the time of issue that the examples hold.
pub(crate) const NOW: u64 = 1_799_053_200;

/// The record of the build of release 41, at the revision that the made receipt judges.
pub(crate) const BUILD: &str = "\
build-record=1
source-revision=cccccccccccccccccccccccccccccccccccccccc
output=kestrike-inspect executable-sha256=1111111111111111111111111111111111111111111111111111111111111111 set-printed-by=1111111111111111111111111111111111111111111111111111111111111111
output=kestrike-owner executable-sha256=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef set-printed-by=1111111111111111111111111111111111111111111111111111111111111111 because=it-prints-none
format-set=1
executable-sha256=1111111111111111111111111111111111111111111111111111111111111111
family=ShardRecord reads=1-4 writes=2-3
";

/// The text of the release that the start example names.
pub(crate) const FORTH: &str = "\
wave-release=1
release=41
target=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
configuration=c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1
policy=3
colors=2,5
";

/// The text of the release that the rollback example names.
pub(crate) const BACK: &str = "\
wave-release=1
release=40
target=fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210
configuration=c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0
policy=3
colors=5,2
";

/// The made judgment behind `steps`, edits in the form of [`apply`] over an object whose members are
/// the record, the inputs, the judges' results and the parts of the context: the record, and the
/// receipt or the judge's refusal.
pub(crate) fn judged(steps: &str) -> (Object, Result<Object, Refusal>) {
    let (record, outcome) = lifted(&|full| {
        let mut full = full;
        for (from, to) in [("2026-11-20", "2027-01-03"), ("2026-11-21", "2027-01-04")] {
            full = replaced(full, &Text::from(from), &Text::from(to));
        }
        let files = members(members(&full).get("context.files").expect("the files"));
        let Some(Value::String(index)) = files.get("runbooks_sha256") else {
            panic!("the made context holds the runbook index");
        };
        let pin = hexdigest(index.to_str().expect("the index is UTF-8").as_bytes());
        let own = format!(
            r#"[["set", ["record", "pins", "runbooks_sha256"], "{pin}"],
                ["set", ["record", "authority", "launch"], "launch"]]"#
        );
        for steps in [own.as_str(), steps] {
            apply(&mut full, &json::parse(steps).expect("the steps are JSON"));
        }
        full
    });
    let outcome = outcome.map(|receipt| members(&receipt).clone());
    (record, outcome)
}
