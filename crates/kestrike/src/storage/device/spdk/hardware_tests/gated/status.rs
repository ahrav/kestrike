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

/// `unserved` is whether the status record of start `ordinal` shows no serve, as the proof of a start that was
/// held ahead of its open asks it, by one read of the record. It is true where no entry stands at the record's
/// name. It is true as well where the record reads, states no entry of the volume, in its own member and in
/// the status it holds, and counts no answered request. It is false for a record that does not read, which
/// shows nothing, and for one that states an entry or counts an answered request. It rules nothing on the phase
/// and compares no identity: the decoder holds the phase, the shard and the volume to a form, and the reader
/// asks no value of them. A first start that loaded a checkpoint and was held at the root of its first Publish
/// states `Serving` with no open record.
pub(crate) fn unserved(dir: &Path, base: &Base, ordinal: u64) -> bool {
    let kept: Result<Option<Kept>, String> = recorded(dir, STATUS, ordinal, base);
    match kept {
        Ok(None) => true,
        Ok(Some(kept)) => {
            let decoded = unhex(&kept.status).and_then(|bytes| decode(&bytes).ok());
            let idle = |status: &Status| status.entry.is_none() && status.completions == 0;
            !kept.entry && matches!(decoded, Some(Message::Status(status)) if idle(&status))
        }
        Err(_) => false,
    }
}
