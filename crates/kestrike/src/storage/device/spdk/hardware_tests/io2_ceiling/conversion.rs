//! The raw volume's figures under a caller's ids.
//!
//! - ONE-READING: every row of a table is made from the lines of one run of the judge, so two rows that name one raw figure carry the same.

use serde_json::{Value, json};

use super::super::cell::record::membered;
use super::sums::Sums;

/// A caller's measures, in the order they are printed, each with the raw figure that bounds it by the judge's name.
pub(in super::super) type Table = &'static [(&'static str, &'static str)];

/// The raw figures that `measure-judge fio` prints.
const JUDGED: [&str; 7] = [
    "raw-read-p50",
    "raw-read-p90",
    "raw-read-p99",
    "raw-read-large-p99",
    "raw-write-p99",
    "raw-read-rate",
    "raw-write-rate",
];

/// Those of them that are rates in bytes a second. Every other one is a time.
const RATES: [&str; 2] = ["raw-read-rate", "raw-write-rate"];

/// Refuses a table that no run can print as it stands, so that no volume is written for one: a table of no row, an id that is not made of small letters, digits and hyphens or that stands twice, and a raw figure that the judge does not print. Two ids of one figure pass.
pub(super) fn table_admitted(table: Table) -> Result<(), String> {
    let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    let mut ids = std::collections::HashSet::new();
    for &(measure, counterpart) in table {
        if measure.is_empty() || !measure.bytes().all(plain) {
            return Err(format!("the table of ids: {measure:?} is no measure's id"));
        }
        if !ids.insert(measure) {
            return Err(format!("the table of ids: {measure} stands twice"));
        }
        if !JUDGED.contains(&counterpart) {
            return Err(format!(
                "the table of ids: measure-judge fio prints no {counterpart}"
            ));
        }
    }
    match table.is_empty() {
        true => Err("the table of ids holds no row".to_owned()),
        false => Ok(()),
    }
}

/// The value, low and high of a rate line's members `rest`, as the judge writes a count: three whole numbers and nothing else.
fn rate_figures(rest: &str) -> Option<[u64; 3]> {
    let rest = rest.strip_prefix("\"value\": ")?.strip_suffix('}')?;
    let (value, rest) = rest.split_once(", \"low\": ")?;
    let (low, high) = rest.split_once(", \"high\": ")?;
    let whole = |text: &str| match text.bytes().all(|byte| byte.is_ascii_digit()) {
        true => text.parse::<u64>().ok(),
        false => None,
    };
    Some([whole(value)?, whole(low)?, whole(high)?])
}

/// Whether a time line's members `rest` hold one figure of three decimals as the value, the low and the high, as the raw judge prints a time, and nothing else.
fn one_time(rest: &str) -> bool {
    let value = rest
        .strip_prefix("\"value\": ")
        .and_then(|rest| rest.split_once(','));
    value.is_some_and(|(value, _)| {
        let digits =
            |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        let parts = value.split_once('.');
        let formed =
            parts.is_some_and(|(whole, part)| digits(whole) && digits(part) && part.len() == 3);
        formed && rest == format!("\"value\": {value}, \"low\": {value}, \"high\": {value}}}")
    })
}

/// The line of each row of `table` from `raw`, the judge's lines of `kind`, with what `RECORD` states of the rates that the table names. A time stands as the judge printed it. A rate is brought from fio's whole-block bytes to body bytes a second by `sums`, each figure rounded down, and the second value holds both forms. A raw line that no row names is dropped.
///
/// # Errors
///
/// The first raw figure that the judge did not print, a rate in another form than three whole numbers, or a time in another form than one figure of three decimals. Each refuses every line.
pub(super) fn under_targets(
    table: Table,
    raw: &[String],
    kind: &str,
    sums: Sums,
    install_run: usize,
) -> Result<(Vec<String>, Value), String> {
    let members = |counterpart: &str| {
        let head = format!("MEASURE {{\"target\": \"{kind}.{counterpart}\", ");
        let rest = raw.iter().find_map(|line| line.strip_prefix(&head));
        rest.ok_or_else(|| format!("measure-judge printed no line of {counterpart}"))
    };
    let (bodies, blocks) = sums.both();
    let mut rates = json!({"bodies": bodies, "blocks": blocks});
    let mut lines = Vec::new();
    for &(measure, counterpart) in table {
        let rest = members(counterpart)?;
        let stated = match RATES.contains(&counterpart) {
            false if one_time(rest) => rest.to_owned(),
            false => {
                return Err(format!(
                    "measure-judge printed {counterpart} in another form"
                ));
            }
            true => {
                let fio = rate_figures(rest).ok_or_else(|| {
                    format!("measure-judge printed {counterpart} in another form")
                })?;
                let [value, low, high] = fio.map(|rate| sums.in_body_bytes(rate));
                rates[counterpart] = json!({
                    "fio": {"value": fio[0], "low": fio[1], "high": fio[2]},
                    "printed": {"value": value, "low": low, "high": high},
                });
                format!("\"value\": {value}, \"low\": {low}, \"high\": {high}}}")
            }
        };
        let plain = format!("MEASURE {{\"target\": \"{kind}.{measure}\", {stated}");
        lines.push(membered(&plain, install_run));
    }
    Ok((lines, rates))
}
