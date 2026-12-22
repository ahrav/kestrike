//! The verifier identifies evidence bytes by directory, file name, and the digest the receipt's
//! `inputs` hold for that name, and judges a job's structure against the gate's `needs` of the
//! same call.

use std::ffi::OsStr;
use std::path::Path;

use super::evidence::read_or_none;
use super::fault::Fault;
use super::shared::{READ_LIMIT, dict_of};
use super::values::{listed, members, said};
use crate::json::{Integer, MAX_INTEGER_DIGITS, Object, Text, Value};
use crate::text::text;
use crate::{paths, python};

/// The workflow job whose `needs` list every credited job.
pub const GATE: &str = "rust-gate";

/// The minutes a credited job's timeout stands above the sum of its step budgets.
const MARGIN_MINUTES: u64 = 10;

/// `bound_bytes` reads the evidence file `name` once and returns its bytes where their SHA-256, in
/// lowercase hexadecimal, is the text `inputs` holds under `name`. It returns `None` for a `name`
/// that [`paths::single`] refuses, for a file that `read_or_none` cannot read within
/// [`READ_LIMIT`], for a name `inputs` lacks and for bytes of another digest. A caller judges the
/// returned bytes, so the bytes judged are the bytes the receipt binds.
///
/// # Errors
///
/// `bound_bytes` returns an `AttributeError` fault where the file was read and `inputs` is no
/// object, and the fault of `read_or_none` for a read buffer that finds no room: such a read is
/// no file the receipt fails to bind.
pub fn bound_bytes(evidence: &Path, inputs: &Value, name: &str) -> Result<Option<Vec<u8>>, Fault> {
    bound_within(evidence, inputs, name, READ_LIMIT)
}

pub(super) fn bound_within(
    evidence: &Path,
    inputs: &Value,
    name: &str,
    limit: u64,
) -> Result<Option<Vec<u8>>, Fault> {
    if !paths::single(OsStr::new(name)) {
        return Ok(None);
    }
    let Some(data) = read_or_none(evidence, name, limit)? else {
        return Ok(None);
    };
    let digest = python::hexdigest(&data);
    let bound = matches!(members(inputs)?.get(name), Some(Value::String(bound)) if *bound == digest.as_str());
    Ok(bound.then_some(data))
}

/// `contract_passed` returns `true` when the receipt binds `contract.txt` and a complete line
/// equals `test <case> ... ok`. A line ends at a line feed or at the end of the bytes.
///
/// # Errors
///
/// `contract_passed` returns the fault of [`bound_bytes`].
pub fn contract_passed(evidence: &Path, inputs: &Value, case: &str) -> Result<bool, Fault> {
    let passing = format!("test {case} ... ok");
    Ok(
        bound_bytes(evidence, inputs, "contract.txt")?.is_some_and(|output| {
            output
                .split(|byte| *byte == b'\n')
                .any(|line| line == passing.as_bytes())
        }),
    )
}

/// `raw_gaps` returns the refusals, each a code and its reason, that `receipt` earns from the
/// selection judged again from its raw evidence. The first rule that holds decides:
/// `unbound-input` for a `selection.unbound` that is true by Python's truth, one refusal for each
/// item of a list or one for any other value, each reason the value's text; `selection-refused`
/// where the saved `selection.report` is not credited, with its own reason where that is true by
/// Python's truth; `raw-selection-mismatch` where the saved report names the verdict fields in
/// which it differs from the judgment. A `selection` or a `report` that is no object reads as an
/// empty one.
///
/// # Errors
///
/// `raw_gaps` returns an `AttributeError` fault where `receipt` is no object.
pub fn raw_gaps(receipt: &Value) -> Result<Vec<(&'static str, Value)>, Fault> {
    let held = |members: &Object, name: &str| -> Option<Value> {
        members
            .get(name)
            .filter(|value| python::truthy(value))
            .cloned()
    };
    let receipt = members(receipt)?;
    let selection = dict_of(receipt.get("selection").unwrap_or(&Value::Null));
    let saved = dict_of(selection.get("report").unwrap_or(&Value::Null));
    if let Some(unbound) = held(&selection, "unbound") {
        let reasons = match unbound {
            Value::Array(reasons) => reasons,
            reason => vec![reason],
        };
        return Ok(reasons
            .iter()
            .map(|reason| ("unbound-input", Value::String(said(reason))))
            .collect());
    }
    if held(&saved, "credited").is_none() {
        let reason = held(&saved, "reason")
            .unwrap_or_else(|| Value::String("the saved report.json is not credited".into()));
        return Ok(vec![("selection-refused", reason)]);
    }
    let Some(differs) = held(&saved, "differs") else {
        return Ok(Vec::new());
    };
    let judged = held(&selection, "reason").map_or_else(
        || Text::from("the judgment credits the run"),
        |reason| said(&reason),
    );
    let reason = text!(
        "report.json differs from the selection judged again from the raw evidence in ",
        said(&differs),
        ": ",
        judged
    );
    Ok(vec![("raw-selection-mismatch", Value::String(reason))])
}

/// A workflow job as the gate's structure rule reads it.
#[derive(Clone, Copy, Debug)]
pub struct Job<'a> {
    /// The job's `timeout-minutes`, where the job states one.
    pub timeout: Option<&'a Integer>,
    /// The sum of the minutes its steps bound their commands by.
    pub budget: &'a Integer,
    /// Whether a step uploads the evidence under `if: always()` and `if-no-files-found: error`.
    pub upload: bool,
    /// Whether a step credits the lane under `if: always()`.
    pub credit: bool,
}

/// `structure_gaps` returns why the workflow structure of the credited job `name` falls short,
/// against the gate's `needs`. A name outside `needs` is the one gap. Else the gaps are, in order:
/// a timeout that is absent or below the job's budget plus `MARGIN_MINUTES`, `upload` unset, and
/// `credit` unset.
///
/// # Errors
///
/// `structure_gaps` returns a `ValueError` fault where the timeout gap must name a floor of more
/// than [`MAX_INTEGER_DIGITS`] digits.
pub fn structure_gaps(name: &Text, job: Job<'_>, needs: &[Text]) -> Result<Vec<Text>, Fault> {
    if !needs.contains(name) {
        let needs = listed(needs);
        return Ok(vec![text!(
            "job ",
            *name,
            " is outside ",
            *GATE,
            "'s needs ",
            needs
        )]);
    }
    let floor = Integer::sum([job.budget, &Integer::from(MARGIN_MINUTES)]);
    let mut gaps = Vec::new();
    let short = |timeout: &Integer| floor.as_ref().is_none_or(|floor| timeout < floor);
    if job.timeout.is_none_or(short) {
        let floor = floor.ok_or_else(|| {
            Fault::new(
                "ValueError",
                text!(
                    "the timeout floor of job ",
                    *name,
                    " holds more than ",
                    MAX_INTEGER_DIGITS,
                    " digits"
                ),
            )
        })?;
        gaps.push(text!(
            "job ",
            *name,
            " needs timeout-minutes at least ",
            floor
        ));
    }
    if !job.upload {
        gaps.push(text!(
            "job ",
            *name,
            " lacks an evidence upload with if: always() and if-no-files-found: error"
        ));
    }
    if !job.credit {
        gaps.push(text!(
            "job ",
            *name,
            " lacks a verify-receipts credit step under if: always()"
        ));
    }
    Ok(gaps)
}
