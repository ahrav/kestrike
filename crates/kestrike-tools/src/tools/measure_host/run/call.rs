use std::ffi::OsString;
use std::path::PathBuf;

use super::super::share::{LOADS, Load, METRICS, Metric};
use super::super::start::{self, Owner};
use crate::measure::input;

const PAIRS_LEAST: u64 = 2;
const PAIRS_MOST: u64 = 1_000;
const BURST_S: u64 = 20;
const FLAGS: [&str; 12] = [
    "--kind",
    "--metric",
    "--load",
    "--pairs",
    "--burst-s",
    "--raw-cpus",
    "--fio",
    "--measure",
    "--commit",
    "--wc-manifest",
    "--shape",
    "--dir",
];

pub(super) struct Call {
    pub(super) drives: Vec<Owner>,
    pub(super) ceilings: Vec<PathBuf>,
    pub(super) kind: String,
    pub(super) metric: Metric,
    pub(super) load: Load,
    pub(super) pairs: u64,
    pub(super) burst_s: u64,
    pub(super) raw_cpus: String,
    pub(super) fio: String,
    pub(super) measure: PathBuf,
    pub(super) commit: String,
    pub(super) wc_manifest: PathBuf,
    pub(super) shape: PathBuf,
    pub(super) dir: PathBuf,
}

pub(super) fn arguments(args: &[OsString]) -> Result<Call, String> {
    let (mut drives, mut ceilings, mut others) = (Vec::new(), Vec::new(), Vec::new());
    let mut words = args.iter();
    while let Some(flag) = words.next() {
        match flag.to_str() {
            Some("--drive") => drives.push(start::owner(words.next()).ok_or(
                "--drive takes DEVICE=SERIAL@CPUS, a node under /dev and two processors or more \
                 below 128",
            )?),
            Some("--ceiling") => {
                let file = words.next().ok_or("--ceiling takes a file")?;
                ceilings.push(PathBuf::from(file));
            }
            _ => others.extend([Some(flag), words.next()].into_iter().flatten().cloned()),
        }
    }
    let values = input::flags(&others, FLAGS)?;
    let text = |flag: &str| {
        let at = FLAGS.iter().position(|name| *name == flag);
        let value = at
            .and_then(|at| values[at])
            .ok_or(format!("{flag} is missing"))?;
        let value = value.to_str().ok_or(format!("{flag} is not UTF-8"))?;
        Ok::<_, String>(value.to_owned())
    };
    let number = |flag: &str, least: u64, most: u64| {
        let value = text(flag)?.parse().ok();
        let value = value.filter(|value| (least..=most).contains(value));
        value.ok_or(format!("{flag} takes {least} to {most}"))
    };
    let absolute = |flag: &str| {
        let path = Some(PathBuf::from(text(flag)?)).filter(|path| path.is_absolute());
        path.ok_or(format!("{flag} takes an absolute path"))
    };
    if drives.is_empty() || drives.len() != ceilings.len() {
        return Err("each --drive takes one --ceiling, and one drive is the least".to_owned());
    }
    if let Some(why) = start::doubled(&drives) {
        return Err(why);
    }
    let kind = text("--kind")?;
    let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    if !kind.bytes().all(plain) {
        return Err("--kind takes lower-case letters, digits and hyphens".to_owned());
    }
    let (metric, load) = (text("--metric")?, text("--load")?);
    let metric = METRICS.iter().find(|(name, _)| *name == metric);
    let load = LOADS.iter().find(|(name, _)| *name == load);
    let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    let commit = text("--commit")?;
    if commit.len() != 40 || !commit.bytes().all(hex) {
        return Err("--commit takes 40 lowercase hexadecimal digits".to_owned());
    }
    let burst_s = text("--burst-s").map(|_| number("--burst-s", 5, 86_400));
    Ok(Call {
        drives,
        ceilings,
        kind,
        metric: metric.ok_or("--metric takes hit, fill or mixed")?.1,
        load: load.ok_or("--load takes saturation, half or ninety")?.1,
        pairs: number("--pairs", PAIRS_LEAST, PAIRS_MOST)?,
        burst_s: burst_s.unwrap_or(Ok(BURST_S))?,
        raw_cpus: text("--raw-cpus")?,
        fio: text("--fio")?,
        measure: absolute("--measure")?,
        commit,
        wc_manifest: absolute("--wc-manifest")?,
        shape: absolute("--shape")?,
        dir: start::absolute(PathBuf::from(text("--dir")?))?,
    })
}

#[cfg(test)]
#[path = "call_tests.rs"]
mod tests;
