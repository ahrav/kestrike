use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, Permissions};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use super::super::command::{judged, said};
use super::super::share;
use super::super::start::{self, Asked as Owners, Ran};
use super::admitted::Admitted;
use super::call::{Call, arguments};
use super::plan::Plan;
use super::sides::{Host, Run, kept};
use crate::hardware_host::{Clocks, System, read_within};
use crate::measure::{input, sha256};
use crate::process::{self, INTERRUPT};
use crate::tools::measure_raw;

const SERIAL_MAX_BYTES: usize = 4096;
const LIST: &str = "kestrike-measure: give one subcommand of ";
const LISTED: i32 = 2;
const LIST_MAX_BYTES: usize = 4096;
const LISTED_WITHIN: Duration = Duration::from_secs(10);
const USAGE: &str = "\
usage: measure-host run --kind KIND --drive DEVICE=SERIAL@CPUS --ceiling FILE [--drive ... --ceiling ...]...
                        --metric hit|fill|mixed --load saturation|half|ninety --pairs N [--burst-s N]
                        --raw-cpus LIST --fio PATH --measure PATH --commit COMMIT --wc-manifest PATH
                        --shape PATH --dir DIR
run measures the raw drives and the cache on them in N pairs, writes the series and judges it with
measure-host share. THE DATA OF EACH NAMED DRIVE IS LOST. Run it as root, with nothing else at work on them.
KIND names a workload file of the kind ebs, nvme or hdd.
Each --ceiling is the record of measure-raw sweep for the --drive of its serial, made with --workload
verification/measurement/targets/workload-KIND.json and a --span of whole GiB. That span is the owner's volume.
A sweep whose climb of the metric's load holds a rung of more than one queue with no shortest_queue_ms is
refused: make it again.
Several drives, a sweep of an earlier boot and one whose held rung stands fewer seconds into its load than
--burst-s take their ceiling from a raw point over all drives first.
CPUS are an owner's own processors, two or more below 128, and --raw-cpus those of the raw queues. Each drive
takes an equal slice of --raw-cpus, and a rung of N queues runs on the first N of its slice. Where the drive's
sweep names a device queue for each of those, they have to stand on as many device queues, and as many odd
ones, as the ceiling's rung: share refuses another spread as unlike. The command reads no map of the host, so
it holds no processor that the sweep did not run on: give the raw queues the sweep's own. PATH of
--measure is kestrike-measure, built from COMMIT; --wc-manifest and --shape are its write-combining manifest
and shape record. The command starts its owners from a copy in DIR. On a host with no IOMMU set KESTRIKE_ALLOW_NO_IOMMU=1 for this command, as the measure asks.
N stands in the series ahead of the first run: ten or more, or two to nine for a trial, which share refuses
as count. The raw side runs first in odd pairs and the cache first in even ones. The condition is the
ceiling's: it is made whole once, and measure-raw condition --again ahead of each side. A side is released 60
seconds behind the end of that step. --burst-s, 5 or more and 20 where unset, is what both sides leave out of a
saturation's count.
The cache's side is the measure's short run, load to saturation, of the class characterization with the edges
compare. Its workload is KIND's with a rate of half or nine tenths of the ceiling, 1.10 for mixed at
saturation, as many requests in flight as the ceiling took or the shape's read operations where those are
fewer, and a population that the volume and the owner's keys hold, since the measure evicts nothing. The bound
on the keys is an estimate from the largest count that ran: an owner that refuses the plan voids its pair
where its own record shows the drive free. One refused ahead of that record ends the command, which asks for
a reboot by a platform reset and no kexec. The cache runs with checksums and fencing in force.
DIR is a new directory: an absolute path with no .. in it, below directories that no other user can write,
outside /run and /var/run and on a file system on which an owner keeps its state, so not on tmpfs. It keeps the
series, written as each side ends, its records and the owners' files. --shape is held to the owner's rules on its
members ahead of the first write; the owner alone holds it to the bounds of its memory.
The first condition writes the drives at the paths that the call names. Each later one finds a drive by its
serial, waits for it up to 60 seconds from the owners' end or, ahead of the first owner, from the command's
own start, and starts only behind an owner whose own record shows that it gave the drive back. An owner that ran
and has no such record ends the command, which names the drive and asks for that reboot. A drive that is not
found ends the command too, by its serial, and asks for none. SIGINT, SIGTERM and SIGHUP end the command behind
the side at work; the owners are closed and never signalled. A drive that answers nothing can hold the command
behind its limits.
Exit 0: the series was judged, whatever its states. Exit 1: the command or the judge refused, with the cause on
standard error. Exit 2: a usage fault, an input that does not read or that no side could follow, or an entry at
DIR; no drive is written.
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
        judged(args, false)
    }

    fn start(&self, owners: &Owners) -> Result<(Ran, Result<(), String>), String> {
        let (ran, written) = start::kept(owners).map_err(|(_, why)| why)?;
        Ok((ran, written.map_err(|(_, why)| why)))
    }

    fn node(&self, serial: &str) -> Option<String> {
        let whole = |entry: fs::DirEntry| {
            let (block, node) = (entry.path(), Path::new("/dev").join(entry.file_name()));
            let stated = read_within(&block.join("device/serial"), SERIAL_MAX_BYTES).ok()??;
            let live = fs::metadata(&node).is_ok_and(|meta| meta.file_type().is_block_device());
            let own = stated.to_str() == Some(serial)
                && live
                && block.join("queue/iostats").exists()
                && !block.join("partition").exists();
            own.then(|| node.to_str().map(str::to_owned))?
        };
        let mut nodes = fs::read_dir("/sys/class/block")
            .ok()?
            .flatten()
            .filter_map(whole);
        nodes.next().filter(|_| nodes.next().is_none())
    }

    fn signal(&self) -> Option<i32> {
        INTERRUPT.recorded()
    }

    fn pause(&self, length: Duration) {
        std::thread::sleep(length);
    }
}

fn listed(measure: &Path) -> Result<(), String> {
    let child = Command::new(measure)
        .arg("--help")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("{measure:?} does not start: {error}"))?;
    let ended = process::kept_within(child, LISTED_WITHIN, LIST_MAX_BYTES, &INTERRUPT)
        .map_err(|signal| format!("signal {} arrived", signal.0))?
        .map_err(|error| format!("the end of {measure:?} --help is not read: {error}"))?;
    let (output, _) = ended.ok_or_else(|| {
        let limit = LISTED_WITHIN.as_secs();
        format!("{measure:?} --help ran past {limit} s and was killed")
    })?;
    let said = String::from_utf8_lossy(&output.stderr);
    let words = said.trim_end().strip_prefix(LIST).unwrap_or_default();
    let named = |own: &str| words.split(", ").any(|word| word == own);
    if output.status.code() == Some(LISTED) && named("measure") && named("kinds-measure") {
        return Ok(());
    }
    Err(format!(
        "{measure:?} --help ended with {} and {said:?}, and not with the subcommands of \
         kestrike-measure at exit {LISTED}",
        output.status
    ))
}

fn worked(call: &Call, mut admitted: Admitted, top: &Path) -> Result<Result<u8, String>, String> {
    process::install_handlers()
        .map_err(|error| format!("the signal handlers are not installed: {error}"))?;
    process::refuse_ignored_sigchld()?;
    let dir = admitted.dir.clone();
    let made = DirBuilder::new().mode(0o700).create(&dir);
    let above = dir.parent().unwrap_or(&dir);
    let made = made.and_then(|()| File::open(above)?.sync_all());
    made.map_err(|error| format!("--dir {dir:?}: {error}"))?;
    let sizes = kept(&dir, "sizes", &admitted.sizes)?;
    let image = std::mem::take(&mut admitted.image);
    kept(&dir, "measure", &image)?;
    let (measure, executable) = (dir.join("measure"), sha256::hex(&image));
    drop(image);
    fs::set_permissions(&measure, Permissions::from_mode(0o700))
        .map_err(|error| format!("{measure:?} is made no program: {error}"))?;
    listed(&measure)?;
    let copied = admitted.swept.iter_mut().enumerate();
    let copied = copied.map(|(at, own)| {
        let bytes = std::mem::take(&mut own.bytes);
        kept(&dir, &format!("ceiling-{at}"), &bytes)
    });
    let sweeps = copied.collect::<Result<Vec<_>, _>>()?;
    let (host, least) = (Real { top }, &admitted.swept[admitted.least]);
    let (asked, ceiling) = (admitted.asked(call), admitted.ceiling());
    let mut run = Run {
        host: &host,
        workload: admitted.kind.clone(),
        drives: call.drives.clone(),
        drive_bytes: admitted.swept.iter().map(|own| own.drive_bytes).collect(),
        condition: least.condition.clone(),
        shape: least.shape,
        raw_cpus: call.raw_cpus.clone(),
        fio: call.fio.clone(),
        measure: measure.into_os_string(),
        environ: admitted.environ.clone(),
        commit: call.commit.clone(),
        executable,
        pages: admitted.pages,
        dir: dir.clone(),
        written: sizes.clone(),
        sizes,
        sweeps,
        point: "null".to_owned(),
        pairs: Vec::new(),
        ended_us: host.now_us()?,
        stop: None,
        plan: Plan::of(&asked, &ceiling)?,
        asked,
        ceiling,
    };
    Ok(run.whole(admitted.pointed).map(|()| {
        let [series, record] = ["series", "share-record"].map(|name| dir.join(name).into());
        share::run(&["--series".into(), series, "--record".into(), record])
    }))
}

pub(in super::super) fn run(top: &Path, args: &[OsString]) -> u8 {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let call = input::admit(os, arch, args, arguments);
    let ended = call
        .map_err(|why| format!("{why}\n{USAGE}"))
        .and_then(|call| worked(&call, Admitted::of(&call, top, start::of_the_host)?, top));
    match ended {
        Ok(Ok(status)) => status,
        Ok(Err(why)) => said(&format!("the run ended: {why}"), 1),
        Err(why) => said(&why, 2),
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
