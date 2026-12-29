use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use super::super::share::{Climbed, Doc, Load, Metric, climb};
use super::super::start;
use super::call::Call;
use super::plan::{Asked, Ceiling, Plan};
use crate::environ::{self, Environ};
use crate::hardware_host::{self, BOOT_ID};
use crate::measure::input;
use crate::measure::workload::Workload;
use crate::tools::measure_raw::processors;

pub(super) const FILE_MAX_BYTES: u64 = 1 << 26;
const IMAGE_MAX_BYTES: u64 = 1 << 30;
const BEHIND_BYTES: u64 = 4096;
const DEPTH_MAX: u64 = 256;
const KINDS: [&str; 3] = ["ebs", "nvme", "hdd"];

pub(super) fn document(path: &Path) -> Result<(Vec<u8>, Doc), String> {
    let name = path.display().to_string();
    let bytes = input::file(path, FILE_MAX_BYTES).map_err(|why| format!("{name}: {why}"))?;
    let doc = Doc::read(name, &bytes)?;
    Ok((bytes, doc))
}

pub(super) struct Swept {
    pub(super) bytes: Vec<u8>,
    pub(super) per_s: f64,
    pub(super) in_flight: u64,
    pub(super) shape: (u64, u64),
    pub(super) ahead_s: u64,
    pub(super) span: u64,
    pub(super) drive_bytes: u64,
    pub(super) boot: String,
    pub(super) condition: String,
}

fn swept(path: &Path, serial: &str, metric: Metric, sizes: &str) -> Result<Swept, String> {
    let (bytes, sweep) = document(path)?;
    let climbed = climb(metric, &sweep).map_err(|refusal| refusal.why)?;
    let Climbed {
        path: climb,
        rung,
        payload_per_s: per_s,
    } = climbed;
    let refused = |why: String| Err(format!("{path:?}: {why}"));
    if (sweep.number("form")?, sweep.text("word")?) != (1, "sweep") {
        return refused("it is no record of measure-raw sweep".to_owned());
    }
    if sweep.count("drives")? != 1 {
        return refused("it is of more drives than one".to_owned());
    }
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
    let drive_bytes = sweep.number("drives.0.bytes")?;
    if drive_bytes < span.saturating_add(BEHIND_BYTES) {
        let why =
            format!("its span leaves the owner under {BEHIND_BYTES} bytes of the drive behind it");
        return refused(why);
    }
    let shape = [format!("{rung}.depth"), format!("{rung}.queues")];
    let shape = (sweep.number(&shape[0])?, sweep.number(&shape[1])?);
    if !(1..=DEPTH_MAX).contains(&shape.0) || shape.1 == 0 {
        return refused(format!("its held rung is of depth and queues {shape:?}"));
    }
    Ok(Swept {
        per_s,
        in_flight: sweep.number(&format!("{climb}.least_in_flight"))?,
        shape,
        ahead_s: sweep.number(&format!("{rung}.load_ahead_s"))?,
        span,
        drive_bytes,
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

pub(super) struct Admitted {
    pub(super) dir: PathBuf,
    pub(super) kind: Workload,
    pub(super) sizes: Vec<u8>,
    pub(super) image: Vec<u8>,
    pub(super) swept: Vec<Swept>,
    pub(super) least: usize,
    pub(super) pointed: bool,
    pub(super) pages: u64,
    pub(super) read_ops: u64,
    pub(super) environ: Environ,
}

impl Admitted {
    pub(super) fn of(call: &Call, top: &Path) -> Result<Admitted, String> {
        let dir = start::destination(&call.dir)?;
        let (kind, drives) = (&call.kind, call.drives.len());
        let sizes = format!("verification/measurement/targets/workload-{kind}.json");
        let read = input::file(&top.join(&sizes), FILE_MAX_BYTES);
        let sizes = read.map_err(|why| format!("{sizes}: {why}"))?;
        let kind = Workload::read(&sizes).map_err(|refusal| refusal.to_string())?;
        if !KINDS.contains(&kind.kind()) {
            let own = kind.kind();
            return Err(format!("no owner of this command attaches the kind {own}"));
        }
        if drives > 1 && (call.metric, call.load) == (Metric::Fill, Load::Saturation) {
            let why = "fill at saturation takes one drive: over several, the raw side leaves out each \
                       drive's own part of the burst's bytes and the cache the host's first ones";
            return Err(why.to_owned());
        }
        let (_, shape) = document(&call.shape)?;
        let image = input::file(&call.measure, IMAGE_MAX_BYTES);
        let image = image.map_err(|why| format!("--measure: {why}"))?;
        let files = call.ceilings.iter().zip(&call.drives);
        let swept = files.map(|(path, own)| swept(path, &own.serial, call.metric, kind.sha256()));
        let swept = swept.collect::<Result<Vec<_>, _>>()?;
        let by_rate =
            |one: &usize, other: &usize| swept[*one].per_s.total_cmp(&swept[*other].per_s);
        let at = (0..drives).min_by(by_rate).unwrap_or(0);
        let least = &swept[at];
        let unlike = |own: &Swept| (own.span, &own.condition) != (least.span, &least.condition);
        if swept.iter().any(unlike) {
            return Err("the ceilings are of different spans or conditions".to_owned());
        }
        let cpus = processors(&call.raw_cpus);
        let cpus = cpus.ok_or("--raw-cpus is no list of processors, each once")?;
        let (each, queues) = (cpus.len() / drives, least.shape.1);
        if (each as u64) < queues {
            let why =
                format!("--raw-cpus gives a drive {each} processors and its ceiling {queues}");
            return Err(format!("{why} queues"));
        }
        let boot = hardware_host::boot_id(Path::new(BOOT_ID));
        let boot = boot.and_then(|id| id.to_str().map(str::to_owned));
        let boot = boot.ok_or(format!("{BOOT_ID} holds no boot ID"))?;
        let mut admitted = Admitted {
            pointed: drives > 1 || least.boot != boot || least.ahead_s < call.burst_s,
            pages: 0,
            read_ops: shape.number("read_ops")?,
            environ: environment(call, top)?,
            least: at,
            dir,
            kind,
            sizes,
            image,
            swept,
        };
        Plan::of(&admitted.asked(call), &admitted.ceiling())?;
        admitted.pages = start::free_share(drives)?;
        Ok(admitted)
    }

    pub(super) fn asked(&self, call: &Call) -> Asked<'_> {
        Asked {
            kind: &self.kind,
            sizes: &self.sizes,
            metric: call.metric,
            load: call.load,
            burst_s: call.burst_s,
            pairs: call.pairs,
            read_ops: self.read_ops,
        }
    }

    pub(super) fn ceiling(&self) -> Ceiling {
        let (least, drives) = (&self.swept[self.least], self.swept.len() as u64);
        let in_flight = self.swept.iter().map(|own| own.in_flight).max();
        Ceiling {
            per_s: least.per_s * drives as f64,
            drives,
            in_flight: in_flight.unwrap_or(0),
            queues: least.shape.1,
            span: least.span,
        }
    }
}

#[cfg(test)]
#[path = "admitted_tests.rs"]
mod tests;
