use crate::measure::reader::{self, Value};
use crate::measure::sha256;
use crate::measure::tape::quoted;

use super::inputs::Inputs;

pub(super) const FORM: u64 = 1;
pub(super) const RECORD_MAX_BYTES: usize = 65_536;
const RECEIPT_MEMBERS: [&str; 5] = [
    "job_sha256",
    "arguments",
    "device",
    "output_sha256",
    "status",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Judged {
    samples_sha256: String,
    receipt: [String; 5],
    fio_version: String,
    measures: usize,
}

fn member<'v>(members: &'v [(String, Value)], key: &str) -> Option<&'v Value> {
    let found = members.iter().find(|(name, _)| name == key);
    found.map(|(_, value)| value)
}

fn written(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Integer(number) => number.to_string(),
        Value::Decimal(number) => number.clone(),
        Value::Text(text) => quoted(text),
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(written).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(members) => {
            let members: Vec<String> = members
                .iter()
                .map(|(name, value)| format!("{}: {}", quoted(name), written(value)))
                .collect();
            format!("{{{}}}", members.join(", "))
        }
    }
}

impl Judged {
    pub(super) fn read(
        samples: &[u8],
        receipt: &[u8],
        workload_sha256: &str,
        measures: usize,
    ) -> Result<Judged, String> {
        let samples_sha256 = sha256::hex(samples);
        let line = std::str::from_utf8(receipt)
            .ok()
            .and_then(|text| text.strip_suffix('\n'))
            .filter(|line| !line.contains('\n'))
            .ok_or("the receipt is not one line of UTF-8 ended by a line feed")?;
        let parsed = reader::parse(line.as_bytes())
            .map_err(|fault| format!("the receipt is unreadable: {fault}"))?;
        let Value::Object(members) = &parsed else {
            return Err("the receipt is no JSON object".to_owned());
        };
        let digest = |key: &str| match member(members, key) {
            Some(Value::Text(text)) => Ok(text.as_str()),
            _ => Err(format!("the receipt holds no string {key}")),
        };
        if digest("output_sha256")? != samples_sha256 {
            return Err("the receipt is of another output than the samples read".to_owned());
        }
        if digest("workload_sha256")? != workload_sha256 {
            return Err("the receipt is of another workload file than the one read".to_owned());
        }
        let mut kept = RECEIPT_MEMBERS.map(|_| String::new());
        for (slot, key) in kept.iter_mut().zip(RECEIPT_MEMBERS) {
            let value = member(members, key).ok_or(format!("the receipt holds no {key}"))?;
            *slot = written(value);
        }
        let from = samples
            .iter()
            .position(|byte| *byte == b'{')
            .ok_or("the samples hold no JSON object")?;
        let output = reader::parse(&samples[from..])
            .map_err(|fault| format!("the samples are unreadable: {fault}"))?;
        let Value::Object(root) = &output else {
            return Err("the samples are no JSON object".to_owned());
        };
        let Some(Value::Text(version)) = member(root, "fio version") else {
            return Err("the samples hold no string fio version".to_owned());
        };
        Ok(Judged {
            samples_sha256,
            receipt: kept,
            fio_version: version.clone(),
            measures,
        })
    }
}

pub(super) fn text(
    inputs: &Inputs,
    kind: &str,
    tools_sha256: &str,
    workload_sha256: &str,
    judged: Option<&Judged>,
) -> String {
    let null = || "null".to_owned();
    let (samples, receipt, version, measures) = match judged {
        Some(judged) => (
            quoted(&judged.samples_sha256),
            judged.receipt.clone(),
            quoted(&judged.fio_version),
            judged.measures,
        ),
        None => (null(), RECEIPT_MEMBERS.map(|_| null()), null(), 0),
    };
    let receipt: Vec<String> = RECEIPT_MEMBERS
        .iter()
        .zip(&receipt)
        .map(|(name, value)| format!("{}: {value}", quoted(name)))
        .collect();
    format!(
        "{{\"form\": {FORM}, \"run\": {}, \"kind\": {}, \"class\": {}, \"commit\": {}, \
         \"tools_sha256\": {}, \"workload_sha256\": {}, \"samples_sha256\": {samples}, {}, \
         \"fio_version\": {version}, \"measures\": {measures}, \"exit\": {}}}\n",
        quoted(inputs.run()),
        quoted(kind),
        quoted(inputs.class()),
        quoted(inputs.commit()),
        quoted(tools_sha256),
        quoted(workload_sha256),
        receipt.join(", "),
        u8::from(judged.is_none()),
    )
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
