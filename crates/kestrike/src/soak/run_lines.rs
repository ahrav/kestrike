use std::fmt::Write as _;

use super::{BoundConfig, SoakConfig, SoakFailure};
use crate::bind::{InstanceMark, NvmeBinding};
use crate::failover::evidence::Pair;
use crate::failover::records::Reach;
use crate::storage::AttachShape;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RecordedHost {
    pub(super) instance: String,
    pub(super) boot: String,
    pub(super) mark: Option<InstanceMark>,
}

pub(super) fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' | '\\' => {
                out.push('\\');
                out.push(character);
            }
            control if u32::from(control) < 0x20 || control == '\u{7f}' => {
                let _ = write!(out, "\\u{:04x}", u32::from(control));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

pub(super) fn run_line(
    config: &SoakConfig,
    bound: &BoundConfig,
    (host, started): (&RecordedHost, Option<u64>),
    nvme: &NvmeBinding,
    reach: Reach,
    session: u64,
    shape: &AttachShape,
) -> String {
    let started = started.map_or_else(|| "null".to_owned(), |seconds| seconds.to_string());
    format!(
        "{{\"envelope\": {{\"version\": 1, \"section\": \"soak\"}}, \"soak\": {{\"run\": {{\"seed\": {}, \"seconds\": {}, \"keys\": {}, \"body_cap\": {}, \"capacity\": {}, \"pressure\": {}, \"cut_every\": {}, \"patience_ms\": {}}}, \"device\": {{\"kind\": {}, \"volume\": {}, \"serial\": {}, \"pci_address\": {}, \"reach\": \"{reach:?}\", \"occupied_bytes\": {}, \"volume_bytes\": {}}}, \"host\": {{\"instance\": {}, \"boot\": {}, \"own_wall_clock_unix_seconds\": {started}}}, \"tenure_session\": {session}, \"attach\": {{\"buffer_bytes\": {}, \"table_depth\": {}, \"read_ahead\": {}}}}}}}",
        config.seed,
        bound.run.as_secs(),
        config.keys,
        config.body_cap,
        config.capacity,
        config.pressure,
        config.cut_every,
        config.patience.as_millis(),
        json_string(nvme.kind.name()),
        json_string(&nvme.volume),
        json_string(&nvme.serial),
        json_string(&nvme.bdf),
        bound.raw_bytes,
        nvme.capacity,
        json_string(&host.instance),
        json_string(&host.boot),
        shape.buffer_bytes,
        shape.table_depth,
        shape.read_ahead,
    )
}

/// The `concluded` line holds at most this many characters of an error's text. Each character writes at most
/// six bytes, so 512 error characters contribute at most 3072 bytes of JSON string content.
const ERROR_CHARACTERS: usize = 512;

/// `left` is the pair that the run left ([`released`](super::release::released)). The line then states it and that no
/// unregister was sent, whatever the run concluded with.
pub(super) fn concluded_line(
    outcome: &Result<Option<SoakFailure>, String>,
    left: Option<Pair>,
) -> String {
    let left = left.map(super::release::digits).map_or_else(String::new, |(host, key)| {
        format!(", \"unregister_sent\": false, \"registration_may_remain\": {{\"host_id\": \"{host}\", \"key\": \"{key}\"}}")
    });
    let conclusion = match outcome {
        Ok(None) => "\"concluded\": \"passed\"".to_owned(),
        Ok(Some(failure)) => format!(
            "\"concluded\": \"failed\", \"failure\": {}",
            json_string(&format!("{failure:?}"))
        ),
        Err(error) => {
            let text: String = error.chars().take(ERROR_CHARACTERS).collect();
            format!(
                "\"concluded\": \"error\", \"error\": {}",
                json_string(&text)
            )
        }
    };
    format!(
        "{{\"envelope\": {{\"version\": 1, \"section\": \"soak\"}}, \"soak\": {{{conclusion}{left}}}}}"
    )
}

#[cfg(test)]
#[path = "run_lines_tests.rs"]
mod tests;
