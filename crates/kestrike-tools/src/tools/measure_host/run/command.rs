use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::command::said;
use super::super::share::{self, Doc, LOADS, Load, METRICS, Metric, climb};
use super::super::start::{self, Asked as Owners, Owner, Ran};
use super::plan::{Asked, Ceiling, Plan};
use super::sides::{Host, Run, named};
use crate::environ::{self, Environ};
use crate::hardware_host::{self, BOOT_ID, Clocks, System};
use crate::measure::input;
use crate::measure::reader;
use crate::measure::sha256;
use crate::measure::workload::Workload;
use crate::process::{self, INTERRUPT};
use crate::tools::measure_raw;

const FILE_MAX_BYTES: u64 = 1 << 26;
const IMAGE_MAX_BYTES: u64 = 1 << 30;
const BEHIND_BYTES: u64 = 4096;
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

const USAGE: &str = "\
usage: measure-host run --kind KIND --drive DEVICE=SERIAL@CPUS --ceiling FILE [--drive ... --ceiling ...]...
                        --metric hit|fill|mixed --load saturation|half|ninety --pairs N [--burst-s N]
                        --raw-cpus LIST --fio PATH --measure PATH --commit COMMIT --wc-manifest PATH
                        --shape PATH --dir DIR
run measures the raw drives and the cache on them in N pairs, writes the series and judges it with
measure-host share. THE DATA OF EACH NAMED DRIVE IS LOST. Run it as root on the host of the drives, with
nothing else at work on them.
Each --ceiling is the record of measure-raw sweep for the --drive of its serial, made with --workload
verification/measurement/targets/workload-KIND.json and a --span of whole GiB. That span is the owner's volume.
Several drives, and a sweep of an earlier boot, take their ceiling from a raw point over all drives first.
CPUS are an owner's own processors, two or more below 128, and --raw-cpus those of the raw queues. PATH of
--measure is kestrike-measure, built from COMMIT; --wc-manifest and --shape are its write-combining manifest
and shape record. On a host with no IOMMU set KESTRIKE_ALLOW_NO_IOMMU=1 for this command, as the measure asks.
N stands in the series ahead of the first run: ten or more, or two to nine for a trial, which share refuses
as count. The raw side runs first in odd pairs and the cache first in even ones. The condition is the
ceiling's: it is made whole once, and its last step again ahead of each side. A side is released 60 seconds
behind the end of that step. --burst-s, 5 or more and 20 where unset, is what both sides leave out of a
saturation's count.
The cache's side is the measure's short run, load to saturation, of the class characterization with the edges
compare. Its workload is KIND's with a rate of half or nine tenths of the ceiling, as many requests in flight
as the ceiling took or the shape's read operations where those are fewer, and a population that the volume and
the owner's keys hold, since the measure evicts nothing. It runs with checksums and fencing in force.
DIR is a new directory. It keeps the series, written again as each side ends, every record it names, the
owners' files and share-record. The judge refuses a series of fewer pairs than N.
Ahead of each condition each drive must be back as a block device of its serial within 60 seconds. SIGINT,
SIGTERM and SIGHUP end the command at the side that runs; the owners are closed and never signalled.
Exit 0: the series was judged, whatever its states. Exit 1: the command or the judge refused, with the cause on
standard error. Exit 2: a usage fault, an input that does not read, or an entry at DIR; no drive is written.
Exit 3: the judge's record is not written.
";

struct Real<'t> {
    top: &'t Path,
}

impl Host for Real<'_> {
    fn now_us(&self) -> Result<u64, String> {
        let now = System.monotonic_ns();
        let now = now.map_err(|error| format!("the monotonic clock is not read: {error}"))?;
        Ok(now / 1_000)
    }

    fn raw(&self, args: &[OsString]) -> u8 {
        measure_raw::run(self.top, args)
    }

    fn judge(&self, args: &[OsString]) -> u8 {
        super::super::command::run(self.top, args)
    }

    fn start(&self, owners: &Owners) -> Result<Ran, String> {
        start::kept(owners)
    }

    fn back(&self, path: &str, serial: &str) -> bool {
        let block = fs::metadata(path).is_ok_and(|meta| meta.file_type().is_block_device());
        let name = Path::new(path).file_name().unwrap_or_default();
        let stated = Path::new("/sys/class/block")
            .join(name)
            .join("device/serial");
        let stated = fs::read_to_string(stated);
        block && stated.is_ok_and(|stated| stated.trim() == serial)
    }

    fn signal(&self) -> Option<i32> {
        INTERRUPT.recorded()
    }

    fn pause(&self, length: Duration) {
        std::thread::sleep(length);
    }
}

struct Call {
    drives: Vec<Owner>,
    ceilings: Vec<PathBuf>,
    kind: String,
    metric: Metric,
    load: Load,
    pairs: u64,
    burst_s: u64,
    raw_cpus: String,
    fio: String,
    measure: PathBuf,
    commit: String,
    wc_manifest: PathBuf,
    shape: PathBuf,
    dir: PathBuf,
}

fn arguments(args: &[OsString]) -> Result<Call, String> {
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
        dir: absolute("--dir")?,
    })
}

struct Swept {
    bytes: Vec<u8>,
    per_s: f64,
    in_flight: u64,
    shape: (u64, u64),
    span: u64,
    boot: String,
    condition: String,
}

fn document(path: &Path) -> Result<(Vec<u8>, Doc), String> {
    let bytes = input::file(path, FILE_MAX_BYTES).map_err(|why| format!("{path:?}: {why}"))?;
    let value = reader::parse(&bytes).map_err(|fault| format!("{path:?}: {fault}"))?;
    let name = path.display().to_string();
    Ok((bytes, Doc { name, value }))
}

fn swept(path: &Path, serial: &str, metric: Metric, sizes: &str) -> Result<Swept, String> {
    let (bytes, sweep) = document(path)?;
    let (climb, per_s) = climb(metric, &sweep).map_err(|refusal| refusal.why)?;
    let rung = format!(
        "{climb}.rungs.{}",
        sweep.number(&format!("{climb}.held_rung"))?
    );
    let refused = |why: String| Err(format!("{path:?}: {why}"));
    if sweep.text("drives.0.serial")? != serial {
        return refused(format!("its drive is not {serial}"));
    }
    if sweep.text("split.workload_sha256")? != sizes {
        return refused("it swept the sizes of another workload than the kind's".to_owned());
    }
    let road = sweep.text(&format!("{rung}.road"))?;
    if road != "kernel" {
        return refused(format!(
            "its road is {road}, and this command drives the kernel's alone"
        ));
    }
    let cache = sweep.text("drives.0.write_cache")?;
    if metric != Metric::Hit && cache != "write through" {
        let why = format!("the drive reports {cache}, and a raw write counts at its end alone");
        return refused(why);
    }
    let condition = sweep.text("condition.name")?.to_owned();
    if !["fresh", "preconditioned"].contains(&condition.as_str()) {
        return refused(format!("no share is read under the condition {condition}"));
    }
    let span = sweep.number("drives.0.span_bytes")?;
    if span == 0 || span % (1 << 30) != 0 {
        return refused(format!("its span of {span} bytes is no whole count of GiB"));
    }
    if sweep.number("drives.0.bytes")? < span.saturating_add(BEHIND_BYTES) {
        let why =
            format!("its span leaves the owner under {BEHIND_BYTES} bytes of the drive behind it");
        return refused(why);
    }
    let shape = [format!("{rung}.depth"), format!("{rung}.queues")];
    Ok(Swept {
        per_s,
        in_flight: sweep.number(&format!("{climb}.least_in_flight"))?,
        shape: (sweep.number(&shape[0])?, sweep.number(&shape[1])?),
        span,
        boot: sweep.text("boot_id")?.to_owned(),
        condition,
        bytes,
    })
}

fn environment(call: &Call, top: &Path) -> Result<Environ, String> {
    let mut environ: Environ = std::env::vars_os().collect();
    let held = |(name, _): &(OsString, OsString)| {
        name.to_str()
            .is_none_or(|name| !name.starts_with("KESTRIKE_CELL_"))
    };
    environ.retain(held);
    let tools = std::env::current_exe();
    let tools = tools.map_err(|error| format!("the tools' own path is not read: {error}"))?;
    let top = fs::canonicalize(top).map_err(|error| format!("{top:?}: {error}"))?;
    for (name, path) in [
        ("KESTRIKE_CELL_TOOLS", &tools),
        ("KESTRIKE_CELL_TOP", &top),
        ("KESTRIKE_CELL_WC_MANIFEST", &call.wc_manifest),
        ("KESTRIKE_CELL_SHAPE", &call.shape),
    ] {
        environ::set(&mut environ, name, path.clone().into_os_string());
    }
    Ok(environ)
}

fn worked(call: &Call, top: &Path) -> Result<Result<u8, String>, String> {
    let sizes = format!(
        "verification/measurement/targets/workload-{}.json",
        call.kind
    );
    let sizes =
        input::file(&top.join(&sizes), FILE_MAX_BYTES).map_err(|why| format!("{sizes}: {why}"))?;
    let kind = Workload::read(&sizes).map_err(|refusal| refusal.to_string())?;
    let (_, shape) = document(&call.shape)?;
    let image = input::file(&call.measure, IMAGE_MAX_BYTES);
    let image = image.map_err(|why| format!("--measure: {why}"))?;
    let files = call.ceilings.iter().zip(&call.drives);
    let swept = files.map(|(path, drive)| swept(path, &drive.serial, call.metric, kind.sha256()));
    let swept = swept.collect::<Result<Vec<_>, _>>()?;
    let least = swept
        .iter()
        .min_by(|one, other| one.per_s.total_cmp(&other.per_s));
    let least = least.ok_or("no ceiling is named")?;
    if swept
        .iter()
        .any(|own| (own.span, &own.condition) != (least.span, &least.condition))
    {
        return Err("the ceilings are of different spans or conditions".to_owned());
    }
    let boot = hardware_host::boot_id(Path::new(BOOT_ID));
    let boot = boot.and_then(|id| id.to_str().map(str::to_owned));
    let boot = boot.ok_or(format!("{BOOT_ID} holds no boot ID"))?;
    let pointed = swept.len() > 1 || swept[0].boot != boot;
    let pages = start::free_share(call.drives.len())?;
    let environ = environment(call, top)?;
    let asked = Asked {
        kind: &kind,
        metric: call.metric,
        load: call.load,
        burst_s: call.burst_s,
        pairs: call.pairs,
        read_ops: shape.number("read_ops")?,
    };
    let ceiling = Ceiling {
        per_s: least.per_s * swept.len() as f64,
        drives: swept.len() as u64,
        in_flight: least.in_flight,
        span: least.span,
    };
    let plan = Plan::of(&asked, &ceiling)?;
    process::install_handlers()
        .map_err(|error| format!("the signal handlers are not installed: {error}"))?;
    process::refuse_ignored_sigchld()?;
    let made = DirBuilder::new().mode(0o700).create(&call.dir);
    made.map_err(|error| format!("--dir {:?}: {error}", call.dir))?;
    let put = |name: &str, bytes: &[u8]| {
        let put = fs::write(call.dir.join(name), bytes);
        put.map_err(|error| format!("{name}: {error}"))
    };
    put("sizes", &sizes)?;
    let mut sweeps = Vec::new();
    for (at, own) in swept.iter().enumerate() {
        let name = format!("ceiling-{at}");
        put(&name, &own.bytes)?;
        sweeps.push(named(&call.dir, &name)?);
    }
    let host = Real { top };
    let mut run = Run {
        host: &host,
        workload: kind.clone(),
        drives: call.drives.clone(),
        condition: least.condition.clone(),
        shape: least.shape,
        raw_cpus: call.raw_cpus.clone(),
        fio: call.fio.clone(),
        measure: call.measure.clone().into_os_string(),
        environ,
        commit: call.commit.clone(),
        executable: sha256::hex(&image),
        pages,
        dir: call.dir.clone(),
        sweeps,
        point: "null".to_owned(),
        pairs: Vec::new(),
        asked,
        ceiling,
        plan,
    };
    Ok(run.whole(pointed).map(|()| {
        let [series, record] = ["series", "share-record"].map(|name| call.dir.join(name).into());
        share::run(&["--series".into(), series, "--record".into(), record])
    }))
}

pub(in super::super) fn run(top: &Path, args: &[OsString]) -> u8 {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let call = input::admit(os, arch, args, arguments);
    let ended = call
        .map_err(|why| format!("{why}\n{USAGE}"))
        .and_then(|call| worked(&call, top));
    match ended {
        Ok(Ok(status)) => status,
        Ok(Err(why)) => {
            said(&format!("the run ended: {why}"));
            1
        }
        Err(why) => {
            said(&why);
            2
        }
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
