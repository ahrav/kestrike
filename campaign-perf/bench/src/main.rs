//! `driver <run file>` expects the checkout root as its working directory.

mod inputs;
mod json;
mod record;
mod samples;
mod sha256;
mod slow;
mod verify;
mod work;

#[cfg(test)]
mod inputs_tests;
#[cfg(test)]
mod json_tests;
#[cfg(test)]
mod main_tests;
#[cfg(test)]
mod record_tests;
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

use inputs::{Kind, SHAPE, WORKLOAD};
use record::{Launched, RECORD, Record};

const USAGE: &str = "\
usage: driver <run file>
Run from the root of the checkout as root on the cell, with CAMPAIGN_SEED set and the environment of
`check verify`. The run file is a JSON object of `inputs`, `bytes` and `limit_s`, the --inputs, --bytes
and --limit-s of the one `target/campaign-perf/check verify` the driver starts, with the seed
seeds[CAMPAIGN_SEED mod n] of the n seeds of the workload.json in the directory `inputs` names from the
root of the checkout. Behind exit 0 of that check the driver reads the measure's BUSY line, its
FILL-BUSY line and the two throughput lines of the workload's kind, and the run's samples file under
CAMPAIGN_PERF_STATE_ROOT, and prints the METRIC lines and the WORK line. busy_ns_per_hit is busy_ns over
hits of BUSY, and busy_ns_per_fill is busy_ns less made_ns over fills of FILL-BUSY. With
CAMPAIGN_SLOW=<f>, a decimal above 0 and at most 1, it spends f times each of those two times of
processor time behind the run and adds each spend to its time. It exits with the check's status where
that is not 0, and 128 where it read no whole run, where the run's cell-record is of another form, exit,
run, kind, seed, workload, shape, compare, clock, measure executable or samples file, where the saturation
of that file holds a get row that is no hit, and where that record states a generator.share_ppm of 250000 or more,
or none, a generator.pattern_us of 0, fewer generator.compared_bytes than the saturation's hits hold
under the compare whole or than 128 for each hit under edges, another generator.pattern_bytes than
67108864, or another generator.hit_bytes than the saturation's hits hold.";

pub(crate) const UNKNOWN: u8 = 128;

pub(crate) const STATE_ROOT: &str = "CAMPAIGN_PERF_STATE_ROOT";

pub(crate) const SAMPLES: &str = "cell-samples";

pub(crate) const MEASURE: &str = "target/campaign-perf/measure";

/// The generator's share of a saturation at which a run gives no figure. It equals `BOUND_PPM` of the measurement cell's `merge.rs`.
pub(crate) const GENERATOR_PPM: u64 = 250_000;

/// Each saturation hit contributes [`HIT_BYTES`] to the minimum `generator.compared_bytes`.
pub(crate) const HIT_BYTES: u64 = 128;

pub(crate) const PATTERN_BYTES: u64 = 1 << 26;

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
    if !fs::symlink_metadata(path).map_err(failed)?.is_file() {
        return Err(Ended::Unknown(format!("{shown} is no regular file")));
    }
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
    let [inputs, bytes, limit_s] = value.members(["inputs", "bytes", "limit_s"])?;
    let inputs = inputs.text().ok_or("inputs is no string")?;
    inputs::directory(inputs)?;
    match (bytes.whole(), limit_s.whole()) {
        (Some(bytes), Some(limit_s)) if bytes > 0 && limit_s > 0 => Ok(verify::Options {
            inputs: inputs.to_owned(),
            bytes,
            limit_s,
        }),
        _ => Err("bytes and limit_s are whole numbers above 0".to_owned()),
    }
}

pub(crate) fn workload(text: &str) -> Result<(Kind, Vec<u64>), String> {
    let value = json::parse(text)?;
    let kind = Kind::of(&value)?;
    let items = value.member("seeds").and_then(json::Value::items);
    let seeds: Option<Vec<u64>> =
        items.and_then(|items| items.iter().map(json::Value::whole).collect());
    seeds
        .filter(|seeds| !seeds.is_empty())
        .map(|seeds| (kind, seeds))
        .ok_or_else(|| "seeds is no array of one whole number or more".to_owned())
}

pub(crate) fn taken(seeds: &[u64], judge_seed: u64) -> Option<u64> {
    let count = u64::try_from(seeds.len()).ok().filter(|count| *count > 0)?;
    seeds
        .get(usize::try_from(judge_seed % count).ok()?)
        .copied()
}

/// `read` refuses a samples file of other bytes than those of the SHA-256 `judged`.
fn read(path: &Path, judged: &str) -> Result<samples::Samples, Ended> {
    let failed = |fault: String| Ended::Unknown(format!("{}: {fault}", path.display()));
    let mut reader = io::BufReader::new(sha256::Digested::new(opened(path)?));
    let samples = samples::read(&mut reader).map_err(failed)?;
    match reader.into_inner().hex() == judged {
        true => Ok(samples),
        false => Err(failed("other bytes than the record states".to_owned())),
    }
}

fn agree(
    said: &verify::Said,
    samples: &samples::Samples,
    launched: &Launched,
) -> Result<(), String> {
    let (header, kind, seed) = (&samples.header, launched.kind, launched.seed);
    let workload_sha256 = &launched.workload_sha256;
    let hits = u64::try_from(samples.hit_us.len()).ok();
    if header.run != said.run || header.seed != seed || header.kind != kind.word() {
        return Err(format!(
            "the samples file is of run {}, kind {} and seed {}, and the check ran {} of kind {} with seed {seed}",
            header.run,
            header.kind,
            header.seed,
            said.run,
            kind.word()
        ));
    }
    if header.workload_sha256 != *workload_sha256 {
        return Err(format!(
            "the samples file is of a workload of SHA-256 {}, and the driver read one of {workload_sha256}",
            header.workload_sha256
        ));
    }
    for (word, at, stated) in [
        ("BUSY", samples::SATURATION, said.span_us),
        ("FILL-BUSY", samples::LOAD, said.fill_span_us),
    ] {
        let held = samples.span_us[at];
        if held != stated {
            let phase = samples::PHASES[at];
            return Err(format!(
                "the {phase} holds {held} microseconds, and {word} states {stated}"
            ));
        }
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
    if said.gets != said.hits {
        return Err(format!(
            "the saturation holds {} get rows and {} hits, and a figure needs hits alone",
            said.gets, said.hits
        ));
    }
    if said.hits == 0 || said.busy_ns == 0 {
        return Err(format!(
            "the saturation holds {} hits in {} ns of busy turns",
            said.hits, said.busy_ns
        ));
    }
    if samples.fills != said.fills {
        return Err(format!(
            "the load holds {} acknowledged fills, and FILL-BUSY states {}",
            samples.fills, said.fills
        ));
    }
    if said.fills == 0 || said.fill_ns == 0 {
        return Err(format!(
            "the load holds {} acknowledged fills in {} ns of busy turns less their making",
            said.fills, said.fill_ns
        ));
    }
    Ok(())
}

/// `unbounded` requires the generator's reported `share_ppm` to be below [`GENERATOR_PPM`], its span to equal the saturation's `span_us`, and its `pattern_us` to be positive. When `compare` is `edges`, `generator.compared_bytes` must be at least `hits * HIT_BYTES`, a product that must fit in `u64`; otherwise, it must be at least `hit_bytes`.
fn unbounded(
    generator: Option<&json::Value>,
    compare: &str,
    (span_us, hits, hit_bytes): (u64, u64, u64),
) -> Result<(), String> {
    let absent = || "the harness's share is unknown: generator".to_owned();
    let names = [
        "compared_bytes",
        "pattern_us",
        "pattern_bytes",
        "span_us",
        "share_ppm",
        "hit_bytes",
    ];
    let members = generator.ok_or_else(absent)?.members(names);
    let members = members.map_err(|fault| format!("{} is {fault}", absent()))?;
    let mut counts = [0u64; 6];
    for (count, (member, name)) in counts.iter_mut().zip(members.into_iter().zip(names)) {
        let whole = member.whole();
        *count = whole.ok_or_else(|| format!("{}.{name} is no whole number", absent()))?;
    }
    let [compared, pattern_us, pattern_bytes, span, stated, hit] = counts;
    if span != span_us {
        return Err(format!(
            "the generator's span is {span} microseconds, and the saturation holds {span_us}"
        ));
    }
    if pattern_us == 0 {
        return Err(format!("{}.pattern_us is 0", absent()));
    }
    let (floor, reads) = match compare {
        "edges" => (
            hits.checked_mul(HIT_BYTES),
            format!("{hits} hits take {HIT_BYTES} each or more"),
        ),
        _ => (
            Some(hit_bytes),
            format!("a whole compare reads the {hit_bytes} bytes of the saturation's hits or more"),
        ),
    };
    if floor.is_none_or(|floor| compared < floor) {
        return Err(format!(
            "{}.compared_bytes is {compared}, and {reads}",
            absent()
        ));
    }
    let wide = |one: u64, other: u64| u128::from(one) * u128::from(other);
    let cost = wide(compared, pattern_us).checked_mul(1_000_000);
    let share = cost.and_then(|cost| cost.checked_div(wide(pattern_bytes, span)));
    if share != Some(u128::from(stated)) {
        return Err(format!(
            "generator.share_ppm is {stated}, which its own members do not give"
        ));
    }
    if pattern_bytes != PATTERN_BYTES {
        return Err(format!(
            "{}.pattern_bytes is {pattern_bytes}, and the probe's pattern holds {PATTERN_BYTES}",
            absent()
        ));
    }
    if hit != hit_bytes {
        return Err(format!(
            "{}.hit_bytes is {hit}, and the saturation's hits hold {hit_bytes}",
            absent()
        ));
    }
    match stated < GENERATOR_PPM {
        true => Ok(()),
        false => Err(format!(
            "the harness bounds the run: generator.share_ppm is {stated}, and a figure needs less than {GENERATOR_PPM}"
        )),
    }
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
    let shown = format!("{}/{WORKLOAD}", options.inputs);
    let directory = inputs::placed(&call.top, &options.inputs).map_err(unknown)?;
    let read_workload = text(&directory.join(WORKLOAD))?;
    let workload_sha256 = sha256::hex(read_workload.as_bytes());
    let shape_sha256 = sha256::hex(text(&directory.join(SHAPE))?.as_bytes());
    let (kind, seeds) =
        workload(&read_workload).map_err(|fault| unknown(format!("{shown}: {fault}")))?;
    let seed = taken(&seeds, judge_seed);
    let seed = seed.ok_or_else(|| unknown(format!("{shown} gives no seed")))?;
    let taking = format!("driver: CAMPAIGN_SEED {judge_seed} takes seed {seed} of {shown}\n");
    written(out, &taking)?;
    let ran = verify::ran(
        &call.top,
        &options,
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
    let said = verify::said(&lines, kind).map_err(unknown)?;
    let (state, published) = (root.join(&said.run), call.top.join(MEASURE));
    let launched = Launched {
        run: said.run.clone(),
        kind,
        seed,
        workload_sha256,
        shape_sha256,
        compare: kind.compare(false),
        executable_sha256: sha256::Digested::new(opened(&published)?)
            .drained()
            .map_err(|error| unknown(format!("{} cannot be read: {error}", published.display())))?,
    };
    let path = state.join(RECORD);
    let stated = |fault: String| unknown(format!("{}: {fault}", path.display()));
    let record = Record::of(&text(&path)?, &launched).map_err(stated)?;
    let judged = record.samples_sha256().map_err(stated)?;
    let samples = read(&state.join(SAMPLES), judged)?;
    let hits = u64::try_from(samples.hit_us.len()).unwrap_or(u64::MAX);
    unbounded(
        record.generator(),
        launched.compare,
        (
            samples.span_us[samples::SATURATION],
            hits,
            samples.hit_bytes,
        ),
    )
    .map_err(stated)?;
    agree(&said, &samples, &launched).map_err(unknown)?;
    let work = work::digest(judge_seed, &samples);
    let mut hit_us = samples.hit_us;
    let p99 = samples::nearest_rank(&mut hit_us, 99);
    let p99 = p99.ok_or_else(|| unknown("the saturation holds no hit".to_owned()))?;
    let mut stretched = |name: &str, time_ns: u64| {
        let Some(factor) = factor else {
            return Ok(time_ns);
        };
        let stretch = slow::stretch_ns(time_ns, factor);
        let stretch = stretch.ok_or_else(|| "the stretch passes 64 bits".to_owned())?;
        let spent = slow::spent(stretch, slow::patience(stretch), clock)?;
        let sum = time_ns.checked_add(spent);
        sum.ok_or_else(|| format!("{name} with the stretch passes 64 bits"))
    };
    let busy_ns = stretched("busy_ns", said.busy_ns).map_err(unknown)?;
    let fill_ns = stretched("fill_ns", said.fill_ns).map_err(unknown)?;
    let mut said_lines = String::new();
    let per_hit = busy_ns as f64 / said.hits as f64;
    let _ = writeln!(said_lines, "METRIC busy_ns_per_hit={per_hit:.6}");
    let per_fill = fill_ns as f64 / said.fills as f64;
    let _ = writeln!(said_lines, "METRIC busy_ns_per_fill={per_fill:.6}");
    let _ = writeln!(said_lines, "METRIC hit_throughput={}", said.hit_throughput);
    let _ = writeln!(
        said_lines,
        "METRIC fill_throughput={}",
        said.fill_throughput
    );
    let _ = writeln!(said_lines, "METRIC verified_hits={}", said.hits);
    let _ = writeln!(said_lines, "METRIC hit_p99_us={p99}");
    let _ = writeln!(said_lines, "METRIC busy_ns={busy_ns}");
    let _ = writeln!(said_lines, "METRIC acked_fills={}", said.fills);
    let _ = writeln!(said_lines, "METRIC fill_ns={fill_ns}");
    let _ = writeln!(said_lines, "METRIC made_ns={}", said.made_ns);
    if let Some(cpu_ns) = said.cpu_ns {
        let _ = writeln!(said_lines, "METRIC cpu_ns={cpu_ns}");
    }
    let _ = writeln!(said_lines, "WORK {work}");
    written(out, &said_lines)
}
