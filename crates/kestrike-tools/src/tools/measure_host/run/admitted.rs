use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::ops::RangeInclusive;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::super::share::{Climbed, Doc, Metric, climb, rung_queues, spread};
use super::super::start;
use super::super::unit::shown;
use super::call::Call;
use super::plan::{Asked, Ceiling, Plan};
use crate::environ::{self, Environ};
use crate::hardware_host::{self, BOOT_ID};
use crate::host_stop::{Disk, Files};
use crate::measure::input;
use crate::measure::reader::{self, Value};
use crate::measure::workload::{Shape, Workload};
use crate::tools::measure_raw::processors;

pub(super) const FILE_MAX_BYTES: u64 = 1 << 26;
const IMAGE_MAX_BYTES: u64 = 1 << 30;
const BEHIND_BYTES: u64 = 4096;
const DEPTH_MAX: u64 = 256;
const KINDS: [&str; 3] = ["ebs", "nvme", "hdd"];
const REBOOT_CLEARS: [&str; 2] = ["/run", "/var/run"];
const DURABLE: [u32; 6] = [
    libc::EXT4_SUPER_MAGIC as u32,
    libc::XFS_SUPER_MAGIC as u32,
    libc::BTRFS_SUPER_MAGIC as u32,
    libc::F2FS_SUPER_MAGIC as u32,
    libc::BCACHEFS_SUPER_MAGIC as u32,
    libc::OVERLAYFS_SUPER_MAGIC as u32,
];
const SHAPE_MAX_BYTES: u64 = 1 << 20;
const TABLE_DEPTHS: RangeInclusive<u16> = 8..=192;
const RESERVATION_COMMANDS: u64 = 2;
const READ_AHEAD_MAX: u8 = 7;
const BUFFER_BYTES: RangeInclusive<u32> = 8192..=1 << 21;
const JOINED_BYTES: u64 = 4096;
const COMMAND_BYTES: u32 = 256 << 10;

pub(super) fn document(path: &Path) -> Result<(Vec<u8>, Doc), String> {
    let name = path.display().to_string();
    let bytes = input::file(path, FILE_MAX_BYTES).map_err(|why| format!("{name}: {why}"))?;
    let doc = Doc::read(name, &bytes)?;
    Ok((bytes, doc))
}

fn shaped(path: &Path) -> Result<u64, String> {
    let read = || {
        if path.symlink_metadata().is_ok_and(|meta| meta.is_symlink()) {
            return Err("its last name is a symbolic link".to_owned());
        }
        let value = reader::parse(&input::file(path, SHAPE_MAX_BYTES)?);
        let Value::Object(mut held) = value.map_err(|fault| fault.to_string())? else {
            return Err("it holds no JSON object".to_owned());
        };
        let mut join = 0;
        held.retain(|(name, value)| match (name.as_str(), value) {
            ("write_join", Value::Integer(own)) if *own <= u64::from(u32::MAX) => {
                join = *own;
                false
            }
            ("best_fit" | "hold_full", Value::Bool(_)) => false,
            _ => true,
        });
        let shape = Shape::read(shown(&Value::Object(held)).as_bytes());
        let shape = shape.map_err(|refusal| refusal.to_string())?;
        let (depth, buffer) = (shape.table_depth(), shape.buffer_bytes());
        let (ops, reads, metadata) = (
            shape.read_ops(),
            shape.read_commands(),
            shape.metadata_commands(),
        );
        if [ops, reads, buffer, metadata].contains(&0) {
            return Err("a count of 0 stands beside read_ahead and write_join".to_owned());
        }
        if !TABLE_DEPTHS.contains(&depth) {
            return Err(format!("a table_depth of {depth} is outside 8 to 192"));
        }
        if u64::from(reads) + u64::from(metadata) + RESERVATION_COMMANDS >= u64::from(depth) {
            return Err(format!(
                "{reads} read commands, {metadata} of metadata and {RESERVATION_COMMANDS} of the \
                 reservation leave a write no slot of a table_depth of {depth}"
            ));
        }
        if shape.read_ahead() > READ_AHEAD_MAX {
            let ahead = shape.read_ahead();
            return Err(format!("a read_ahead of {ahead} is above {READ_AHEAD_MAX}"));
        }
        if !buffer.is_power_of_two() || !BUFFER_BYTES.contains(&buffer) {
            return Err(format!(
                "a buffer_bytes of {buffer} is no power of two from 8192 to 2097152"
            ));
        }
        let most = buffer.min(COMMAND_BYTES);
        if !join.is_multiple_of(JOINED_BYTES) || join > u64::from(most) {
            return Err(format!(
                "a write_join of {join} is no multiple of {JOINED_BYTES} up to {most}, the smaller of \
                 the buffer_bytes and the {COMMAND_BYTES} bytes of the largest command"
            ));
        }
        Ok(u64::from(ops))
    };
    read().map_err(|why| format!("--shape {path:?}: {why}"))
}

fn durable(above: &Path, cleared: &[&Path]) -> Result<(), String> {
    let unread = |error: io::Error| format!("--dir: {above:?} is not read: {error}");
    let place = |path: &Path| fs::metadata(path).map(|meta| (meta.dev(), meta.ino()));
    let mut roots = Vec::new();
    for root in cleared {
        match place(root) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            root => roots.push(root.map_err(unread)?),
        }
    }
    for path in above.ancestors() {
        if roots.contains(&place(path).map_err(unread)?) {
            return Err(format!(
                "--dir: {above:?} stands at or under {path:?}, whose files a reboot discards, and an \
                 owner keeps its state elsewhere"
            ));
        }
    }
    let kind = File::open(above).and_then(|dir| Disk.file_system(&dir));
    let kind = kind.map_err(unread)?;
    match DURABLE.contains(&kind) {
        true => Ok(()),
        false => Err(format!(
            "--dir: {above:?} is on a file system of type {kind:#x}, and an owner keeps its state on \
             ext2, ext3, ext4, XFS, Btrfs, F2FS, bcachefs or an overlay"
        )),
    }
}

pub(super) struct Swept {
    pub(super) bytes: Vec<u8>,
    pub(super) per_s: f64,
    pub(super) in_flight: u64,
    pub(super) shape: (u64, u64),
    pub(super) held: String,
    pub(super) queues: Vec<(u64, u64)>,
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
    let held = spread(&rung_queues(&sweep, Some(&climb), &rung)?);
    let queues = (0..sweep.count("drives.0.processor_queues")?).map(|at| {
        let part = |own: u8| sweep.number(&format!("drives.0.processor_queues.{at}.{own}"));
        Ok((part(0)?, part(1)?))
    });
    Ok(Swept {
        per_s,
        in_flight: sweep.number(&format!("{climb}.least_in_flight"))?,
        shape,
        held,
        queues: queues.collect::<Result<_, String>>()?,
        ahead_s: sweep.number(&format!("{rung}.load_ahead_s"))?,
        span,
        drive_bytes,
        boot: sweep.text("boot_id")?.to_owned(),
        condition,
        bytes,
    })
}

fn spread_on(own: &Swept, cpus: impl Iterator<Item = u64>) -> Option<String> {
    let queue = |cpu: u64| own.queues.iter().find(|(named, _)| *named == cpu);
    let queues = cpus.map(|cpu| queue(cpu).map(|(_, queue)| *queue));
    let queues = queues.collect::<Option<BTreeSet<_>>>();
    queues.map(|queues| spread(&queues))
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
    pub(super) fn of(
        call: &Call,
        top: &Path,
        judge: start::Namespaces,
    ) -> Result<Admitted, String> {
        let dir = start::destination(&call.dir, judge)?;
        durable(dir.parent().unwrap_or(&dir), &REBOOT_CLEARS.map(Path::new))?;
        let (kind, drives) = (&call.kind, call.drives.len());
        let sizes = format!("verification/measurement/targets/workload-{kind}.json");
        let read = input::file(&top.join(&sizes), FILE_MAX_BYTES);
        let sizes = read.map_err(|why| format!("{sizes}: {why}"))?;
        let kind = Workload::read(&sizes).map_err(|refusal| refusal.to_string())?;
        if !KINDS.contains(&kind.kind()) {
            let own = kind.kind();
            return Err(format!("no owner of this command attaches the kind {own}"));
        }
        let read_ops = shaped(&call.shape)?;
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
        let held = &least.held;
        for (at, own) in swept.iter().enumerate() {
            let slice = &cpus[at * each..][..queues as usize];
            let mapped = spread_on(own, slice.iter().map(|cpu| u64::from(*cpu)));
            if let Some(mapped) = mapped.filter(|mapped| mapped != held) {
                let serial = &call.drives[at].serial;
                return Err(format!(
                    "--raw-cpus gives the drive {serial} the processors {slice:?}, which its sweep \
                     maps to {mapped}, and the ceiling's rung stands on {held}"
                ));
            }
        }
        let boot = hardware_host::boot_id(Path::new(BOOT_ID));
        let boot = boot.and_then(|id| id.to_str().map(str::to_owned));
        let boot = boot.ok_or(format!("{BOOT_ID} holds no boot ID"))?;
        let mut admitted = Admitted {
            pointed: drives > 1 || least.boot != boot || least.ahead_s < call.burst_s,
            pages: 0,
            read_ops,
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
