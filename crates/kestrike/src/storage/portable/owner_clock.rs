use super::clock::{Reading, Trust};
use super::contract::ClockContract;
use super::reason::ClockReason;
use super::recovery::Recovery;

pub(crate) fn line(
    contract: &ClockContract,
    sample: Option<u64>,
    reading: &Reading,
    digest: Option<&[u8; 64]>,
) -> (u8, String) {
    let verdict = Recovery::new(&contract.encode(), contract, reading, sample).verdict();
    let reason = match verdict {
        Ok(()) => "reason=none".to_owned(),
        Err(withheld) => match ClockReason::of(withheld, reading) {
            Some(reason) => reason.to_string(),
            None => format!("reason={withheld:?}"),
        },
    };
    let trust = match reading.trust {
        Trust::Trusted => "trusted",
        Trust::Untrusted(_) => "untrusted",
    };
    let sample = match sample {
        Some(_) => "ahead",
        None => "absent",
    };
    let digest = match digest {
        Some(bytes) => bytes.iter().map(|byte| char::from(*byte)).collect(),
        None => "absent".to_owned(),
    };
    let text = format!(
        "trust={trust} {reason} earliest={} latest={} max_uncertainty_ns={} sample={sample} digest={digest}",
        reading.earliest, reading.latest, contract.max_uncertainty_ns,
    );
    (u8::from(verdict.is_err()), text)
}
