//! A judge can credit a receipt before the lane writes `exit.txt`. With `join` set, [`end_gap`]
//! accepts a missing `exit.txt` if `failure.txt` is also absent.

use std::path::Path;

use super::evidence::{opened, recorded};
use super::fault::Fault;

const EXIT: &str = "exit.txt";
const FAILURE: &str = "failure.txt";
const ENDED: [&str; 6] = ["rc11", "genmc", "verus", "kani", "tlc", "quint"];

pub(super) fn end_gap(job: &str, join: bool, evidence: &Path) -> Result<Option<String>, Fault> {
    if !ENDED.contains(&job) {
        return Ok(None);
    }
    let why = if opened(evidence, FAILURE)?.is_some() {
        format!("the evidence holds {FAILURE}, which the lane writes where it fails")
    } else {
        match recorded(evidence, EXIT)? {
            Some(exit) if exit == b"0\n" => return Ok(None),
            Some(exit) => format!(
                "{EXIT} holds \"{}\", where a lane that ends behind its judge's credit records 0",
                exit[..exit.len().min(80)].escape_ascii()
            ),
            None if join => return Ok(None),
            None => {
                format!("the evidence holds no {EXIT}, which the lane writes behind its judge")
            }
        }
    };
    Ok(Some(format!(
        "the lane's judge saved a credited receipt and the lane's own end gives it no verdict: {why}"
    )))
}
