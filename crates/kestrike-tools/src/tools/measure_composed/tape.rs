//! `write` uses [`tape::write`] for the plain workload from [`split`]. The header identifies the whole file by SHA-256. In the open section, [`mutation`] can replace the operation and version of a `get` on a loaded key.

use std::io::{self, Write};

use super::member::{Member, Share, Split, split};
use crate::measure::sha256;
use crate::measure::tape::{self, FORM, TapeError, draw, quoted};
use crate::measure::workload::Workload;

#[derive(Debug)]
pub enum Refusal {
    File(String),
    Seed,
    /// `Form(1)` reports invalid UTF-8 anywhere in the inner tape or a header mismatch. `Form(n)` for `n >= 2` identifies an unparseable open-section row by its one-based line number.
    Form(usize),
    Write(io::Error),
}

impl From<io::Error> for Refusal {
    fn from(error: io::Error) -> Self {
        Self::Write(error)
    }
}

fn mutation(member: &Member, seed: u64, i: u64) -> Option<(&'static str, u64)> {
    let (invalidate, replace) = (member.invalidate_share, member.replace_share);
    let scale = invalidate.1.max(replace.1);
    let part = |share: Share| share.0 * (scale / share.1);
    let point = draw(seed, 5, i) % scale;
    if point < part(invalidate) {
        Some(("invalidate", 1))
    } else if point < part(invalidate) + part(replace) {
        Some(("replace", i + 2))
    } else {
        None
    }
}

fn worded(line: &str, (member, seed, i): (&Member, u64, u64), population: u64) -> Option<String> {
    let fields: Vec<&str> = (line.strip_prefix('[')?.strip_suffix("]\n")?)
        .split(',')
        .collect();
    let [offset, word, key, class, _] = fields.as_slice() else {
        return None;
    };
    let loaded = key.parse::<u64>().ok()? < population;
    let drawn = match *word == "\"get\"" && loaded {
        true => mutation(member, seed, i),
        false => None,
    };
    Some(match drawn {
        Some((word, version)) => format!("[{offset},\"{word}\",{key},{class},{version}]\n"),
        None => line.to_owned(),
    })
}

pub fn write(bytes: &[u8], seed: u64, out: &mut impl Write) -> Result<(), Refusal> {
    let Split { plain, member } = split(bytes).map_err(Refusal::File)?;
    let workload =
        Workload::read(plain.as_bytes()).map_err(|refusal| Refusal::File(refusal.to_string()))?;
    let mut inner = Vec::new();
    tape::write(&workload, seed, &mut inner).map_err(|error| match error {
        TapeError::Seed => Refusal::Seed,
        TapeError::Write(error) => Refusal::Write(error),
    })?;
    let text = String::from_utf8(inner).map_err(|_| Refusal::Form(1))?;
    let header = |digest: &str| {
        let kind = quoted(workload.kind());
        format!(
            "{{\"form\":{FORM},\"kind\":{kind},\"seed\":{seed},\"workload_sha256\":\"{digest}\"}}\n"
        )
    };
    let mut lines = text.split_inclusive('\n');
    if lines.next() != Some(header(workload.sha256()).as_str()) {
        return Err(Refusal::Form(1));
    }
    let mut composed = Vec::new();
    let population = workload.population_objects();
    let (mut open, mut at) = (false, 0u64);
    for (number, line) in lines.enumerate() {
        if line.starts_with("{\"section\":") {
            (open, at) = (line.starts_with("{\"section\":\"open\""), 0);
            composed.extend_from_slice(line.as_bytes());
            continue;
        }
        let row = match open {
            true => {
                worded(line, (&member, seed, at), population).ok_or(Refusal::Form(number + 2))?
            }
            false => line.to_owned(),
        };
        composed.extend_from_slice(row.as_bytes());
        at += 1;
    }
    out.write_all(header(&sha256::hex(bytes)).as_bytes())?;
    out.write_all(&composed)?;
    Ok(out.flush()?)
}

#[cfg(test)]
#[path = "tape_tests.rs"]
mod tests;
