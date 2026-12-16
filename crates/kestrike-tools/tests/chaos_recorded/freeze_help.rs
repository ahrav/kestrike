//! The replay compares the validator's help with the recorded help at the same width.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::OnceLock;

use kestrike_tools::python::hexdigest;

use super::support::{document, text_of};

const RECORDED: &str =
    "compare rows and frozen paths with this commit, which the owner names by its full id";
const CURRENT: &str = "compare rows and frozen paths with the merge into main that changes a frozen path; give its full commit id";
const OPTION: &str = "\nfreeze:\n  --freeze-commit FULL-ID\n";

fn paragraph(words: &str, indent: usize, width: usize) -> String {
    let pad = " ".repeat(indent);
    let mut text = pad.clone();
    let mut used = 0;
    for word in words.split_ascii_whitespace() {
        if used > 0 {
            if used + 1 + word.len() > width {
                text.push('\n');
                text.push_str(&pad);
                used = 0;
            } else {
                text.push(' ');
                used += 1;
            }
        }
        text.push_str(word);
        used += word.len();
    }
    text
}

/// The freeze names the merge that changes a frozen path. `current` replaces the recorded
/// instruction for that option at its recorded width and preserves the surrounding bytes.
#[track_caller]
pub(crate) fn current(bytes: &[u8]) -> Cow<'_, [u8]> {
    if !bytes.starts_with(b"usage: validate_contract.py")
        && !bytes.starts_with(b"usage: chaos-validate-contract")
    {
        return bytes.into();
    }
    let Some((before, rest)) = str::from_utf8(bytes)
        .ok()
        .and_then(|text| text.split_once(OPTION))
    else {
        return bytes.into();
    };
    let Some((instruction, after)) = rest.split_once("\n  --frozen FROZEN") else {
        return bytes.into();
    };
    for (indent, width) in [
        (4, 11),
        (18, 20),
        (24, 34),
        (24, 54),
        (24, 74),
        (24, usize::MAX),
    ] {
        if instruction == paragraph(RECORDED, indent, width) {
            let new = paragraph(CURRENT, indent, width);
            return format!("{before}{OPTION}{new}\n  --frozen FROZEN{after}")
                .into_bytes()
                .into();
        }
    }
    panic!("unknown recorded --freeze-commit instruction:\n{instruction}");
}

/// A length and SHA-256 that identify a recorded help text select the updated text for
/// byte comparison. Other recordings retain their length and digest comparison.
pub(super) fn matches_digest(digest: &str, length: usize, actual: &[u8]) -> bool {
    static HELP: OnceLock<BTreeMap<String, (usize, Vec<u8>)>> = OnceLock::new();
    let help = HELP.get_or_init(|| {
        let (commands, _) = document("contract_command_recorded.json");
        commands
            .rows()
            .filter_map(|row| {
                let old = text_of(row, "stdout").as_bytes();
                match current(old) {
                    Cow::Owned(new) => Some((hexdigest(old), (old.len(), new))),
                    Cow::Borrowed(_) => None,
                }
            })
            .collect()
    });
    match help.get(digest) {
        Some((old_length, new)) => length == *old_length && actual == new,
        None => actual.len() == length && hexdigest(actual) == digest,
    }
}
