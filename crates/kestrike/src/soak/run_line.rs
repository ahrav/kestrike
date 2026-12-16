//! The first receipt line identifies the bound soak run and its device.

use std::fmt::Write as _;
use std::time::Duration;

use super::SoakConfig;
use crate::bind::NvmeBinding;
use crate::failover::records::Reach;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RecordedHost {
    pub(super) instance: String,
    pub(super) boot: String,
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
    run: Duration,
    host: &RecordedHost,
    nvme: &NvmeBinding,
    reach: Reach,
    session: u64,
) -> String {
    format!(
        "{{\"envelope\": {{\"version\": 1, \"section\": \"soak\"}}, \"soak\": {{\"run\": {{\"seed\": {}, \"seconds\": {}, \"keys\": {}, \"body_cap\": {}, \"capacity\": {}, \"pressure\": {}, \"cut_every\": {}, \"patience_ms\": {}}}, \"device\": {{\"kind\": {}, \"volume\": {}, \"serial\": {}, \"pci_address\": {}, \"reach\": \"{reach:?}\"}}, \"host\": {{\"instance\": {}, \"boot\": {}}}, \"tenure_session\": {session}}}}}",
        config.seed,
        run.as_secs(),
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
        json_string(&host.instance),
        json_string(&host.boot),
    )
}
