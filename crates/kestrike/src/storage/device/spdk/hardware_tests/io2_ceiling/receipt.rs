//! The receipt of `fio-run` held to the run that asked for it.

use std::path::Path;

use super::super::cell::json;
use super::admission::member;

/// Holds `receipt` to a run: the digests of its workload, its saved job text and its output, a block device of the number `rdev`, and the names `handed` to `fio-run`, of fio's program, the device, the job text and the output, in that order. Equal names authenticate no receipt; they refuse one of another run or cycle. The receipt states no serial and no open that fio made. It is read by the cell's reader, which refuses a key that repeats in an object.
///
/// # Errors
///
/// The first of these that the receipt does not state.
pub(super) fn receipt_bound(
    receipt: &[u8],
    (workload, job, output): (&str, &str, &str),
    rdev: u64,
    handed: [&Path; 4],
) -> Result<(), String> {
    use json::Value as Read;
    let members = match json::parse(receipt) {
        Ok(Read::Object(members)) => members,
        Ok(_) => return Err("the receipt is no JSON object behind fio-run".to_owned()),
        Err(fault) => return Err(format!("the receipt behind fio-run: {fault}")),
    };
    let digest = |key: &str, held: &str| matches!(member(&members, key), Some(Read::Text(stated)) if stated == held);
    if !digest("workload_sha256", workload) || !digest("output_sha256", output) {
        return Err(
            "the receipt names another workload file or another output than the run's".to_owned(),
        );
    }
    if !digest("job_sha256", job) {
        return Err("the receipt names another job text than the saved one".to_owned());
    }
    let [fio_at, device_at, job_at, output_at] = handed.map(Path::to_str);
    let named = |value: Option<&Read>, prefix: &str, held: Option<&str>| {
        let stated = match value {
            Some(Read::Text(stated)) => stated.strip_prefix(prefix),
            _ => None,
        };
        held.is_some() && stated == held
    };
    let words: &[Read] = match member(&members, "arguments") {
        Some(Read::Array(words)) => words,
        _ => &[],
    };
    let invoked = words.len() == 6
        && named(words.first(), "", fio_at)
        && named(words.get(4), "--output=", output_at)
        && named(words.get(5), "", job_at);
    if !invoked {
        return Err(
            "the receipt names another fio, output or job text than this run handed fio-run"
                .to_owned(),
        );
    }
    let node: &[(String, Read)] = match member(&members, "device") {
        Some(Read::Object(node)) => node,
        _ => &[],
    };
    let block = matches!(member(node, "type"), Some(Read::Text(kind)) if kind == "block");
    let numbered = matches!(member(node, "rdev"), Some(Read::Integer(number)) if *number == rdev);
    match block && numbered && named(member(node, "path"), "", device_at) {
        true => Ok(()),
        false => Err(
            "the receipt names another device than the block node of the probed volume".to_owned(),
        ),
    }
}
