//! The raw volume's figures under a caller's ids.
//!
//! - ONE-READING: the rows of a table that name one raw figure carry one reading of it, so no two of them differ.

use serde_json::{Value, json};

use super::super::cell::record::membered;
use super::sums::Sums;

/// A caller's measures, in the order they are printed, each with the raw figure that bounds it by the judge's name.
pub(in super::super) type Table = &'static [(&'static str, &'static str)];

/// The raw figures that are rates in bytes a second. Every other one is a time.
const RATES: [&str; 2] = ["raw-read-rate", "raw-write-rate"];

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

/// The line of each row of `table` from `raw`, the judge's lines of `kind`, with what `RECORD` states of the rates. A time stands as the judge printed it. A rate is brought from fio's whole-block bytes to body bytes a second by `sums`, each figure rounded down, and the second value holds both forms. A raw line that no row names is dropped.
///
/// # Errors
///
/// The first raw figure that the judge did not print, or a rate in another form than three whole numbers. Either refuses every line.
pub(super) fn under_targets(
    table: Table,
    raw: &[String],
    kind: &str,
    sums: Sums,
    install_run: usize,
) -> Result<(Vec<String>, Value), String> {
    let (bodies, blocks) = sums.both();
    let mut rates = json!({"bodies": bodies, "blocks": blocks});
    let mut read: Vec<(&str, String)> = Vec::new();
    let mut lines = Vec::new();
    for &(measure, counterpart) in table {
        let at = match read.iter().position(|(name, _)| *name == counterpart) {
            Some(at) => at,
            None => {
                let head = format!("MEASURE {{\"target\": \"{kind}.{counterpart}\", ");
                let rest = raw.iter().find_map(|line| line.strip_prefix(&head));
                let rest =
                    rest.ok_or_else(|| format!("measure-judge printed no line of {counterpart}"))?;
                let stated = match RATES.contains(&counterpart) {
                    false => rest.to_owned(),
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
                read.push((counterpart, stated));
                read.len() - 1
            }
        };
        let plain = format!("MEASURE {{\"target\": \"{kind}.{measure}\", {}", read[at].1);
        lines.push(membered(&plain, install_run));
    }
    Ok((lines, rates))
}
