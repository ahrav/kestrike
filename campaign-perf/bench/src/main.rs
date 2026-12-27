//! `driver <run file>` expects the checkout root as its working directory.

mod json;
mod samples;
mod sha256;
mod slow;
mod verify;
mod work;

#[cfg(test)]
mod json_tests;
#[cfg(test)]
mod main_tests;
#[cfg(test)]
mod samples_tests;
#[cfg(test)]
mod sha256_tests;
#[cfg(test)]
mod slow_tests;
#[cfg(test)]
mod verify_tests;
#[cfg(test)]
mod work_tests;

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read as _, Write};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "\
usage: driver <run file>
Run from the root of the checkout as root on the cell, with CAMPAIGN_SEED set and the environment of
`check verify`. The run file is a JSON object of `bytes` and `limit_s`, the --bytes and --limit-s of the
one `target/campaign-perf/check verify` the driver starts, with the seed seeds[CAMPAIGN_SEED mod n] of
the n seeds of campaign-perf/bench/workload.json. Behind exit 0 of that check the driver reads the
measure's BUSY line and its two throughput lines, and the run's samples file under
CAMPAIGN_PERF_STATE_ROOT, and prints the METRIC lines and the WORK line. With CAMPAIGN_SLOW=<f>, a
decimal above 0 and at most 1, it spends f times the run's busy_ns of processor time behind the run
and adds the spend to busy_ns. It exits with the check's status where that is not 0, and 128 where it
read no whole run.";

pub(crate) const UNKNOWN: u8 = 128;

pub(crate) const WORKLOAD: &str = "campaign-perf/bench/workload.json";

pub(crate) const STATE_ROOT: &str = "CAMPAIGN_PERF_STATE_ROOT";

pub(crate) const SAMPLES: &str = "cell-samples";

const FILE_LIMIT: u64 = 1 << 20;

const NONBLOCK: i32 = 0o4000;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    Check(u8, Option<String>),
    Unknown(String),
}

pub(crate) struct Call {
    pub(crate) top: PathBuf,
    pub(crate) arguments: Vec<OsString>,
    pub(crate) vars: Vec<(OsString, OsString)>,
    pub(crate) grace: Duration,
}

impl Call {
    fn var(&self, name: &str) -> Result<Option<&str>, Ended> {
        let found = self.vars.iter().find(|(known, _)| known == name);
        let Some((_, value)) = found else {
            return Ok(None);
        };
        let text = value.to_str();
        text.map(Some)
            .ok_or_else(|| Ended::Unknown(format!("{name} is not UTF-8")))
    }

    fn required(&self, name: &str) -> Result<&str, Ended> {
        self.var(name)?
            .ok_or_else(|| Ended::Unknown(format!("{name} is unset")))
    }
}

fn main() -> ExitCode {
    let unknown = |reason: &str| {
        let _ = writeln!(io::stderr().lock(), "driver: {reason}\n{USAGE}");
        ExitCode::from(UNKNOWN)
    };
    let top = match std::env::current_dir() {
        Ok(top) => top,
        Err(error) => return unknown(&format!("the working directory cannot be read: {error}")),
    };
    let call = Call {
        top,
        arguments: std::env::args_os().skip(1).collect(),
        vars: std::env::vars_os().collect(),
        grace: verify::GRACE,
    };
    let mut out = io::stdout().lock();
    match driven(&call, &mut out, &mut slow::processor_ns) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Ended::Check(status, fault)) => {
            if let Some(fault) = fault {
                let _ = writeln!(io::stderr().lock(), "driver: {fault}");
            }
            ExitCode::from(status)
        }
        Err(Ended::Unknown(reason)) => unknown(&reason),
    }
}

fn opened(path: &Path) -> Result<fs::File, Ended> {
    let shown = path.display();
    let failed = |error: io::Error| Ended::Unknown(format!("{shown} cannot be read: {error}"));
    let mut options = fs::OpenOptions::new();
    let file = options.read(true).custom_flags(NONBLOCK).open(path);
    let file = file.map_err(failed)?;
    if !file.metadata().map_err(failed)?.is_file() {
        return Err(Ended::Unknown(format!("{shown} is no regular file")));
    }
    Ok(file)
}

fn text(path: &Path) -> Result<String, Ended> {
    let shown = path.display();
    let failed = |error: io::Error| Ended::Unknown(format!("{shown} cannot be read: {error}"));
    let file = opened(path)?;
    let mut text = String::new();
    let read = file.take(FILE_LIMIT + 1).read_to_string(&mut text);
    match read.map_err(failed)? as u64 > FILE_LIMIT {
        true => Err(Ended::Unknown(format!("{shown} passes {FILE_LIMIT} bytes"))),
        false => Ok(text),
    }
}

pub(crate) fn options(text: &str) -> Result<verify::Options, String> {
    let value = json::parse(text)?;
    let [bytes, limit_s] = value.members(["bytes", "limit_s"])?;
    match (bytes.whole(), limit_s.whole()) {
        (Some(bytes), Some(limit_s)) if bytes > 0 && limit_s > 0 => {
            Ok(verify::Options { bytes, limit_s })
        }
        _ => Err("bytes and limit_s are whole numbers above 0".to_owned()),
    }
}

pub(crate) fn seeds(text: &str) -> Result<Vec<u64>, String> {
    let value = json::parse(text)?;
    let items = value.member("seeds").and_then(json::Value::items);
    let seeds: Option<Vec<u64>> =
        items.and_then(|items| items.iter().map(json::Value::whole).collect());
    seeds
        .filter(|seeds| !seeds.is_empty())
        .ok_or_else(|| "seeds is no array of one whole number or more".to_owned())
}

pub(crate) fn taken(seeds: &[u64], judge_seed: u64) -> Option<u64> {
    let count = u64::try_from(seeds.len()).ok().filter(|count| *count > 0)?;
    seeds
        .get(usize::try_from(judge_seed % count).ok()?)
        .copied()
}

fn read(path: &Path) -> Result<samples::Samples, Ended> {
    let shown = path.display();
    let file = opened(path)?;
    samples::read(io::BufReader::new(file))
        .map_err(|fault| Ended::Unknown(format!("{shown}: {fault}")))
}

fn agree(said: &verify::Said, samples: &samples::Samples, seed: u64) -> Result<(), String> {
    let header = &samples.header;
    let hits = u64::try_from(samples.hit_us.len()).ok();
    if header.run != said.run || header.seed != seed {
        return Err(format!(
            "the samples file is of run {} and seed {}, and the check ran {} with seed {seed}",
            header.run, header.seed, said.run
        ));
    }
    if samples.gets != said.gets || hits != Some(said.hits) || said.busy_hits != said.hits {
        return Err(format!(
            "the saturation holds {} get rows and {} hits, the check counted {} and {}, and BUSY states {} hits",
            samples.gets,
            samples.hit_us.len(),
            said.gets,
            said.hits,
            said.busy_hits
        ));
    }
    if said.hits == 0 || said.busy_ns == 0 {
        return Err(format!(
            "the saturation holds {} hits in {} ns of busy turns",
            said.hits, said.busy_ns
        ));
    }
    Ok(())
}

fn written(out: &mut impl Write, text: &str) -> Result<(), Ended> {
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|error| Ended::Unknown(format!("standard output cannot be written: {error}")))
}

pub(crate) fn driven(
    call: &Call,
    out: &mut impl Write,
    clock: &mut impl FnMut() -> io::Result<u64>,
) -> Result<(), Ended> {
    let unknown = Ended::Unknown;
    let [run_file] = call.arguments.as_slice() else {
        return Err(unknown("the driver takes one run file".to_owned()));
    };
    let run_file = call.top.join(run_file);
    let named = |fault: String| unknown(format!("{}: {fault}", run_file.display()));
    let options = options(&text(&run_file)?).map_err(named)?;
    let judge_seed = call.required("CAMPAIGN_SEED")?;
    let judge_seed = json::whole(judge_seed).ok_or_else(|| {
        unknown(format!(
            "CAMPAIGN_SEED holds {judge_seed:?}, which is no whole number of 64 bits"
        ))
    })?;
    let factor = call.var("CAMPAIGN_SLOW")?.map(slow::factor).transpose();
    let factor = factor.map_err(unknown)?;
    let root = PathBuf::from(call.required(STATE_ROOT)?);
    if !root.is_absolute() {
        return Err(unknown(format!("{STATE_ROOT} is no absolute path")));
    }
    let seeds = seeds(&text(&call.top.join(WORKLOAD))?);
    let seeds = seeds.map_err(|fault| unknown(format!("{WORKLOAD}: {fault}")))?;
    let seed = taken(&seeds, judge_seed);
    let seed = seed.ok_or_else(|| unknown(format!("{WORKLOAD} gives no seed")))?;
    let taking = format!("driver: CAMPAIGN_SEED {judge_seed} takes seed {seed} of {WORKLOAD}\n");
    written(out, &taking)?;
    let ran = verify::ran(
        &call.top,
        options,
        seed,
        &call.vars,
        call.grace,
        verify::reading,
    );
    let (status, lines) = ran.map_err(unknown)?;
    if !status.success() {
        let fault = lines.err();
        return Err(match (status.code().map(u8::try_from), fault) {
            (Some(Ok(code)), fault) => Ended::Check(code, fault),
            (_, Some(fault)) => unknown(format!("the check ended with {status}; {fault}")),
            (_, None) => unknown(format!("the check ended with {status}")),
        });
    }
    let lines = lines.map_err(unknown)?;
    let said = verify::said(&lines).map_err(unknown)?;
    let samples = read(&root.join(&said.run).join(SAMPLES))?;
    agree(&said, &samples, seed).map_err(unknown)?;
    let work = work::digest(judge_seed, &samples);
    let mut hit_us = samples.hit_us;
    let p99 = samples::nearest_rank(&mut hit_us, 99);
    let p99 = p99.ok_or_else(|| unknown("the saturation holds no hit".to_owned()))?;
    let busy_ns = match factor {
        None => said.busy_ns,
        Some(factor) => {
            let stretch = slow::stretch_ns(said.busy_ns, factor);
            let stretch =
                stretch.ok_or_else(|| unknown("the stretch passes 64 bits".to_owned()))?;
            let spent = slow::spent(stretch, slow::patience(stretch), clock).map_err(unknown)?;
            let sum = said.busy_ns.checked_add(spent);
            sum.ok_or_else(|| unknown("busy_ns with the stretch passes 64 bits".to_owned()))?
        }
    };
    let mut said_lines = String::new();
    let per_hit = busy_ns as f64 / said.hits as f64;
    let _ = writeln!(said_lines, "METRIC busy_ns_per_hit={per_hit:.6}");
    let _ = writeln!(said_lines, "METRIC hit_throughput={}", said.hit_throughput);
    let _ = writeln!(
        said_lines,
        "METRIC fill_throughput={}",
        said.fill_throughput
    );
    let _ = writeln!(said_lines, "METRIC verified_hits={}", said.hits);
    let _ = writeln!(said_lines, "METRIC hit_p99_us={p99}");
    let _ = writeln!(said_lines, "METRIC busy_ns={busy_ns}");
    if let Some(cpu_ns) = said.cpu_ns {
        let _ = writeln!(said_lines, "METRIC cpu_ns={cpu_ns}");
    }
    let _ = writeln!(said_lines, "WORK {work}");
    written(out, &said_lines)
}
