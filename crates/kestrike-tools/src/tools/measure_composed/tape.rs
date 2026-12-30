//! `write` uses [`tape::write`] for the plain workload from [`split`]. The header identifies the whole file by SHA-256. In the open section, [`mutation`] can replace the operation and version of a `get` on a loaded key.

use std::io::{self, Write};

use super::member::{MEMBER, Member, Share, Split, YOUNG_KEYS, split};
use crate::measure::sha256;
use crate::measure::tape::{self, FORM, TapeError, draw, quoted};
use crate::measure::workload::Workload;

#[derive(Debug)]
pub enum Refusal {
    File(String),
    Seed,
    Form(usize),
    Write(io::Error),
}

impl From<io::Error> for Refusal {
    fn from(error: io::Error) -> Self {
        Self::Write(error)
    }
}

pub(super) fn mutation(member: &Member, seed: u64, i: u64) -> Option<(&'static str, u64)> {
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

const OPEN_KEYS: u64 = 2;
const SATURATION_KEYS: u64 = 3;
const CLASSES: u64 = 4;

/// `Young::key` requires `1 <= keys <= population`.
#[derive(Clone, Copy)]
struct Young<'w> {
    keys: u64,
    population: u64,
    weights: &'w [u64],
}

impl Young<'_> {
    fn key(&self, seed: u64, stream: u64, i: u64) -> u64 {
        self.population - self.keys + draw(seed, stream, i) % self.keys
    }

    fn class(&self, seed: u64, key: u64) -> usize {
        let total: u128 = self.weights.iter().map(|&weight| u128::from(weight)).sum();
        let point = u128::from(draw(seed, CLASSES, key)) % total.max(1);
        let mut sum = 0u128;
        let above = |&weight: &u64| {
            sum += u128::from(weight);
            point < sum
        };
        self.weights.iter().position(above).unwrap_or(0)
    }

    fn asked(&self, seed: u64, stream: u64, i: u64) -> (String, String) {
        let key = self.key(seed, stream, i);
        (key.to_string(), self.class(seed, key).to_string())
    }
}

fn worded(
    line: &str,
    (member, seed, i): (&Member, u64, u64),
    (population, young): (u64, Option<Young<'_>>),
) -> Option<String> {
    let fields: Vec<&str> = (line.strip_prefix('[')?.strip_suffix("]\n")?)
        .split(',')
        .collect();
    let [offset, word, key, class, version] = fields.as_slice() else {
        return None;
    };
    let loaded = key.parse::<u64>().ok()? < population;
    let drawn = match *word == "\"get\"" && loaded {
        true => mutation(member, seed, i),
        false => None,
    };
    let asked = young
        .filter(|_| loaded)
        .map(|young| young.asked(seed, OPEN_KEYS, i));
    if drawn.is_none() && asked.is_none() {
        return Some(line.to_owned());
    }
    let (key, class) = asked.unwrap_or_else(|| ((*key).to_owned(), (*class).to_owned()));
    Some(match drawn {
        Some((word, version)) => format!("[{offset},\"{word}\",{key},{class},{version}]\n"),
        None => format!("[{offset},{word},{key},{class},{version}]\n"),
    })
}

fn saturated(line: &str, seed: u64, i: u64, young: Young<'_>) -> Option<String> {
    let fields: Vec<&str> = (line.strip_prefix('[')?.strip_suffix("]\n")?)
        .split(',')
        .collect();
    let [offset, word, _, _, version] = fields.as_slice() else {
        return None;
    };
    let (key, class) = young.asked(seed, SATURATION_KEYS, i);
    Some(format!("[{offset},{word},{key},{class},{version}]\n"))
}

const LINE: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Load,
    Open,
    Saturation,
}

struct Composing<'m, W> {
    out: W,
    line: Vec<u8>,
    number: usize,
    section: Section,
    at: u64,
    of: (&'m Member, u64, u64),
    young: Option<Young<'m>>,
    headers: [String; 2],
    fault: Option<usize>,
}

impl<W: Write> Composing<'_, W> {
    fn ended(&mut self) -> io::Result<()> {
        self.number += 1;
        let taken = std::mem::take(&mut self.line);
        let (member, seed, population) = self.of;
        let written = match (self.number, std::str::from_utf8(&taken)) {
            (_, Err(_)) => None,
            (1, Ok(line)) => (line == self.headers[0]).then(|| self.headers[1].clone()),
            (_, Ok(line)) if line.starts_with("{\"section\":") => {
                let named = |name: &str| line.starts_with(&format!("{{\"section\":\"{name}\""));
                self.section = match (named("open"), named("saturation")) {
                    (true, _) => Section::Open,
                    (_, true) => Section::Saturation,
                    _ => Section::Load,
                };
                self.at = 0;
                Some(line.to_owned())
            }
            (_, Ok(line)) => {
                let row = match (self.section, self.young) {
                    (Section::Open, young) => {
                        worded(line, (member, seed, self.at), (population, young))
                    }
                    (Section::Saturation, Some(young)) => saturated(line, seed, self.at, young),
                    _ => Some(line.to_owned()),
                };
                self.at += 1;
                row
            }
        };
        self.line = taken;
        self.line.clear();
        match written {
            Some(line) => self.out.write_all(line.as_bytes()),
            None => Err(self.unknown(self.number)),
        }
    }

    fn unknown(&mut self, line: usize) -> io::Error {
        self.fault = Some(line);
        io::Error::other("the inner tape's form")
    }
}

impl<W: Write> Write for Composing<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for part in bytes.split_inclusive(|&byte| byte == b'\n') {
            if self.line.len() + part.len() > LINE + 1 {
                return Err(self.unknown(self.number + 1));
            }
            self.line.extend_from_slice(part);
            if part.ends_with(b"\n") {
                self.ended()?;
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

pub fn write(bytes: &[u8], seed: u64, out: &mut impl Write) -> Result<(), Refusal> {
    let Split {
        plain,
        member,
        young_keys,
    } = split(bytes).map_err(Refusal::File)?;
    let workload =
        Workload::read(plain.as_bytes()).map_err(|refusal| Refusal::File(refusal.to_string()))?;
    let population = workload.population_objects();
    if let Some(young) = young_keys.filter(|&young| young > population) {
        return Err(Refusal::File(format!(
            "{MEMBER}.{YOUNG_KEYS}: {young} keys are more than the {population} of sizes.population_objects"
        )));
    }
    let young = young_keys.map(|keys| Young {
        keys,
        population,
        weights: workload.weights(),
    });
    let header = |digest: &str| {
        let kind = quoted(workload.kind());
        format!(
            "{{\"form\":{FORM},\"kind\":{kind},\"seed\":{seed},\"workload_sha256\":\"{digest}\"}}\n"
        )
    };
    let mut composing = Composing {
        out,
        line: Vec::new(),
        number: 0,
        section: Section::Load,
        at: 0,
        of: (&member, seed, population),
        young,
        headers: [header(workload.sha256()), header(&sha256::hex(bytes))],
        fault: None,
    };
    let written = tape::write(&workload, seed, &mut composing);
    match (written, composing.fault) {
        (_, Some(line)) => Err(Refusal::Form(line)),
        (Err(TapeError::Seed), None) => Err(Refusal::Seed),
        (Err(TapeError::Write(error)), None) => Err(Refusal::Write(error)),
        (Ok(()), None) if !composing.line.is_empty() => Err(Refusal::Form(composing.number + 1)),
        (Ok(()), None) => Ok(composing.out.flush()?),
    }
}

#[cfg(test)]
#[path = "tape_tests.rs"]
mod tests;
