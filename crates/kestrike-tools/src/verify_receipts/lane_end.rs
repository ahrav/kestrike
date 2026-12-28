//! A checker's judge saves its receipt before the lane ends.

use std::fs;
use std::path::Path;

use super::checker::{Checker, TAG_COMPARE};
use super::evidence::{opened, recorded};
use super::fault::Fault;
use super::ingest::BARRIERS;
use crate::text::Text;

const EXIT: &str = "exit.txt";
const FAILURE: &str = "failure.txt";
const SHARDS: &str = "shards";
const BARRIER_END: &str = "end.txt";

pub(super) fn end_gap(job: &str, join: bool, evidence: &Path) -> Result<Option<String>, Fault> {
    if Checker::of(job).is_none() && job != BARRIERS {
        return Ok(None);
    }
    let end = if job == BARRIERS { BARRIER_END } else { EXIT };
    let own = if opened(evidence, FAILURE)?.is_some() {
        Some(format!(
            "the evidence holds {FAILURE}, which the lane writes where it fails"
        ))
    } else if TAG_COMPARE.contains(&job) {
        None
    } else {
        match recorded(evidence, end)? {
            Some(exit) if exit == b"0\n" => None,
            Some(exit) => Some(format!(
                "{end} holds \"{}\", where a lane that ends behind its judge's credit records 0",
                exit[..exit.len().min(80)].escape_ascii()
            )),
            None if join => None,
            None => Some(format!(
                "the evidence holds no {end}, which the lane writes behind its judge"
            )),
        }
    };
    let why = match own {
        None if join => shard_gap(evidence)?,
        own => own,
    };
    Ok(why.map(|why| {
        format!(
            "the lane's judge saved a credited receipt and the lane's own end gives it no verdict: {why}"
        )
    }))
}

fn shard_gap(evidence: &Path) -> Result<Option<String>, Fault> {
    let shards = evidence.join(SHARDS);
    let mut names = fs::read_dir(&shards)
        .and_then(|listed| {
            listed
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|error| Fault::system(&shards, &error))?;
    names.sort();
    for name in names {
        for record in [FAILURE, EXIT] {
            let below = Path::new(SHARDS).join(&name).join(record);
            if opened(evidence, &below)?.is_some() {
                return Ok(Some(format!(
                    "the join holds {}, which a shard's lane writes only where it fails or is stopped",
                    Text::from_os(below.as_os_str())
                )));
            }
        }
    }
    Ok(None)
}
