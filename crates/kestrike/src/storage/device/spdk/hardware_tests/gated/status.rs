use std::path::Path;

use serde::{Deserialize, Serialize};

use super::super::cell::exercise::record_name;
use super::super::cell::inputs::Base;
use super::super::cell::owner::FORM;
use super::super::cell::tools::hex;
use super::instants::{line, recorded};
use super::returned::unhex;
use crate::host::link::{LinkError, Message, STATUS_LEN, Status, decode, encode_status};

pub(crate) const STATUS: &str = "status";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    ended: bool,
    entry: bool,
    status: String,
}

pub(crate) fn kept(
    (status, ended): (&Status, bool),
    (run, cycle, ordinal): (&str, u64, u64),
) -> Result<String, LinkError> {
    let mut bytes = [0; STATUS_LEN];
    encode_status(status, &mut bytes)?;
    Ok(line(&Kept {
        form: FORM,
        run: run.to_owned(),
        cycle,
        ordinal,
        ended,
        entry: status.entry.is_some(),
        status: hex(&bytes),
    }))
}

pub(crate) fn last(dir: &Path, base: &Base, ordinal: u64) -> Result<(Status, bool), String> {
    let name = record_name(STATUS, ordinal);
    let kept: Option<Kept> = recorded(dir, STATUS, ordinal, base)?;
    let kept =
        kept.ok_or_else(|| format!("{name} is missing: no status of start {ordinal} was written"))?;
    let decoded = unhex(&kept.status).and_then(|bytes| decode(&bytes).ok());
    match decoded {
        Some(Message::Status(status)) => Ok((*status, kept.ended)),
        _ => Err(format!("{name} holds no status")),
    }
}
