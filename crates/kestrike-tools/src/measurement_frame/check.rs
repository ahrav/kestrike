use super::frame::check_frame;
use super::log::check_log;
use super::policy::check_policy;
use super::records::{RecordKind, Records};
use super::repository::Sources;
use super::statistics::check_statistics;
use crate::hit_gate::Refusal;
use crate::json::Value;
use crate::text::Text;

/// `check` runs [`check_log`], [`check_frame`], [`check_statistics`] and [`check_policy`] in that
/// order and returns the open items of the frame, the statistics and the policy, in that order.
///
/// `records` and `log` are what [`load`](super::load) returns and `prior` is the earlier log. The
/// caller must supply a `qualification` that passed the hit gate's check and a `sources` whose root
/// is an absolute, resolved path, as [`check_frame`] requires. `log`, `qualification` and `prior`
/// must satisfy the JSON reader's nesting limit of [`crate::json::MAX_DEPTH`] levels.
///
/// [`check_frame`] reads the population manifest the frame names. The check of a term's source can
/// start Git's listing of the tracked files, the lister's build, the lister and the Python command
/// of `sources`, each under the limit of `sources` and on the conditions
/// [`resolve`](super::resolve) states. [`tracked`](super::tracked) refuses a listing that passes
/// the limit.
///
/// # Errors
///
/// `check` returns the first refusal or fault of the four checks.
pub fn check(
    sources: &mut Sources,
    records: &Records,
    log: &Value,
    qualification: &Value,
    prior: Option<&Value>,
) -> Result<Vec<Text>, Refusal> {
    check_log(records, log, prior)?;
    let mut items = check_frame(
        sources,
        records.get(RecordKind::Frame).document(),
        qualification,
    )?;
    items.extend(check_statistics(
        records.get(RecordKind::Statistics).document(),
    )?);
    items.extend(check_policy(records)?);
    Ok(items)
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
