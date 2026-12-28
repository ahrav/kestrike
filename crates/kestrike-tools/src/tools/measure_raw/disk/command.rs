//! Attributing the child-sector increase to fio requires fio to be the only child the process reaps
//! during the `Command::ran` measurement.

use std::cell::Cell;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

use super::super::NAME;
use super::super::run::{RELEASE, helped, said};
use super::asked::{self, Asked, Condition, MIB, Point, Word, processors};
use super::drive::{Counts, Drive, Host};
use super::rung::{Group, Job, Load, Side, groups};
use crate::hardware_host;
use crate::measure::input;
use crate::measure::sha256;
use crate::measure::tape::quoted;
use crate::process::{self, INTERRUPT, Interrupted};
use crate::tools::measure_judge;

const SECTOR_BYTES: u64 = 512;
const SLACK: Duration = Duration::from_secs(30);
const RELEASE_WITHIN: Duration = Duration::from_secs(10);
const RUNG_S: (u64, u64) = (2, 10);
const PASS: (u64, u64) = (131_072, 32);
const FIO_MAX_CPUS: usize = 1024;

#[derive(Clone, Copy)]
enum Step {
    Discard,
    Fill,
    Pass,
}

struct Command<'c> {
    host: &'c Host,
    asked: &'c Asked,
    drives: Vec<Drive>,
    end: Instant,
    behind: Cell<Option<Vec<Counts>>>,
}

#[derive(Default)]
struct Log {
    steps: Vec<String>,
    rungs: Vec<String>,
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", items.into_iter().collect::<Vec<_>>().join(", "))
}

fn stated<T: ToString>(value: Option<T>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| value.to_string())
}

impl Command<'_> {
    fn span(&self, drive: &Drive) -> u64 {
        self.asked.span.unwrap_or(drive.bytes / MIB * MIB)
    }

    fn cpus(&self, at: usize) -> &[u32] {
        let each = self.asked.cpus.len() / self.drives.len();
        &self.asked.cpus[at * each..(at + 1) * each]
    }

    fn fits(&self) -> Result<(), String> {
        let most = self.cpus(0).len() as u64;
        let queues = self.asked.point.map_or(1, |point| point.queues);
        if queues > most {
            return Err(format!(
                "--cpus gives a drive {most} processors for its {queues} queues"
            ));
        }
        for drive in &self.drives {
            let (path, span) = (&drive.path, self.span(drive));
            if span > drive.bytes {
                return Err(format!(
                    "the span of {span} bytes passes the {} of {path:?}",
                    drive.bytes
                ));
            }
            if span / queues < MIB {
                return Err(format!(
                    "the span gives one of {queues} queues under 1 MiB of {path:?}"
                ));
            }
            if self.asked.condition == Condition::Fresh && !drive.discards() {
                return Err(format!(
                    "{path:?} takes no discard, and fresh starts with one"
                ));
            }
        }
        self.counts().map(drop)
    }

    fn counts(&self) -> Result<Vec<Counts>, String> {
        self.drives.iter().map(Drive::counts).collect()
    }

    fn left(&self) -> Duration {
        self.end.saturating_duration_since(Instant::now())
    }

    fn going(&self) -> Result<(), String> {
        if let Some(signal) = INTERRUPT.recorded() {
            return Err(format!("signal {signal} arrived"));
        }
        match self.left().is_zero() {
            true => Err(self.reached()),
            false => Ok(()),
        }
    }

    fn reached(&self) -> String {
        format!("the command reached its {} s", self.asked.limit.as_secs())
    }

    fn ended(&self, arguments: &[String], own: Option<Duration>) -> Result<Output, String> {
        self.going()?;
        let mut child = measure_judge::launch(&self.asked.fio, arguments)?
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("fio does not start: {error}"))?;
        let left = self.left();
        let limit = own.map_or(left, |own| own.min(left));
        match process::captured_from(&mut child, limit, &INTERRUPT) {
            Ok(Ok(Some(output))) => Ok(output),
            Ok(Ok(None)) if limit == left => Err(format!("{} and killed fio", self.reached())),
            Ok(Ok(None)) => Err(format!("fio ran past {} s and was killed", limit.as_secs())),
            Ok(Err(error)) => {
                let end = match child.kill().and_then(|()| child.wait()) {
                    Ok(_) => "it was killed".to_owned(),
                    Err(unended) => format!("it may still run: {unended}"),
                };
                Err(format!("fio's exit is not read ({error}), and {end}"))
            }
            Err(Interrupted(signal)) => Err(format!("signal {signal} arrived: fio was killed")),
        }
    }

    fn released(&self) -> Result<(), String> {
        let output = self.ended(&["--version".to_owned()], Some(RELEASE_WITHIN))?;
        let stated = String::from_utf8_lossy(&output.stdout);
        match output.status.success() && stated == format!("{RELEASE}\n") {
            true => Ok(()),
            false => Err(format!(
                "fio answers --version with {:?} and not {RELEASE:?}",
                stated.trim_end()
            )),
        }
    }

    fn ran(&self, jobs: &[Job]) -> Result<Vec<Group>, String> {
        let foreign = |what: String| Err(format!("another program used a drive {what}"));
        let uncounted = |error: io::Error| format!("fio's own sectors are not read: {error}");
        let own = || (self.host.moved)(&self.host.root).map_err(uncounted);
        let mut arguments = vec!["--output-format=json+".to_owned()];
        arguments.extend(jobs.iter().flat_map(Job::arguments));
        let own_s = jobs.iter().find_map(|job| job.timed);
        let own_s = own_s.map(|(warm, seconds)| Duration::from_secs(warm + seconds));
        let before = self.counts()?;
        if self.behind.take().is_some_and(|behind| behind != before) {
            return foreign("between two runs of fio".to_owned());
        }
        let (reaped, begun) = (own()?, Instant::now());
        let output = self.ended(&arguments, own_s.map(|own| own + SLACK))?;
        let elapsed = (self.host.clock)(begun, own_s.unwrap_or_default());
        let (spent, after) = (own()?, self.counts()?);
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            let first = said.lines().next().unwrap_or_default();
            return Err(format!("fio ended with {}: {first}", output.status));
        }
        self.drives
            .iter()
            .try_for_each(|drive| drive.unchanged(self.host))?;
        let mut moved = [0_u64; 2];
        let mut each = Vec::new();
        let parted = jobs.chunks(jobs.len() / self.drives.len());
        for ((before, after), jobs) in before.iter().zip(&after).zip(parted) {
            let [read, written, trimmed, flushes] = [
                after.read.wrapping_sub(before.read),
                after.written.wrapping_sub(before.written),
                after.trimmed.wrapping_sub(before.trimmed),
                after.flushes.wrapping_sub(before.flushes),
            ];
            let trims = jobs.iter().filter(|job| job.load == Load::Discard);
            let asked = trims.map(|job| job.whole() * job.queues).sum::<u64>() / SECTOR_BYTES;
            if trimmed < asked {
                return Err(format!(
                    "the kernel counts {trimmed} discarded sectors of the {asked} asked"
                ));
            }
            if trimmed > asked {
                return foreign(format!(
                    "while fio ran: {trimmed} sectors discarded of {asked}"
                ));
            }
            if flushes > 0 {
                return foreign(format!(
                    "while fio ran: it flushed the drive {flushes} times"
                ));
            }
            if written > 0 && jobs.iter().all(|job| job.load.percents()[1] == 0) {
                return foreign(format!(
                    "while fio ran: {written} sectors written, and no write was asked"
                ));
            }
            moved = [
                moved[0].saturating_add(read),
                moved[1].saturating_add(written),
            ];
            each.push([read, written]);
        }
        for (what, at) in [("read", 0), ("written", 1)] {
            let (moved, own) = (moved[at], spent[at].saturating_sub(reaped[at]));
            if moved > own {
                return foreign(format!(
                    "while fio ran: the kernel counts {moved} sectors {what}, and fio's own are {own}"
                ));
            }
        }
        let read = groups(&output.stdout, jobs, elapsed)?;
        let parted = read.chunks(read.len() / self.drives.len());
        for ((drive, moved), groups) in self.drives.iter().zip(each).zip(parted) {
            for (what, at) in [("read", 0), ("written", 1)] {
                let stated: u64 = groups.iter().map(|group| group.sides[at].bytes).sum();
                if moved[at] < stated / SECTOR_BYTES {
                    return Err(format!(
                        "the kernel counts {} sectors {what} on {:?}, and fio states {}",
                        moved[at],
                        drive.path,
                        stated / SECTOR_BYTES
                    ));
                }
            }
        }
        self.behind.set(Some(after));
        Ok(read)
    }

    fn rungs(&self, point: Point) -> Result<Vec<String>, String> {
        let job = |(at, drive): (usize, &Drive)| Job {
            name: format!("drive-{at}-{}", point.size),
            word: drive.word().to_owned(),
            load: point.load,
            block: point.size,
            depth: point.depth,
            queues: point.queues,
            region: self.span(drive) / point.queues / point.size * point.size,
            timed: Some(RUNG_S),
            cpus: self.cpus(at)[..point.queues as usize].to_vec(),
        };
        let jobs: Vec<Job> = self.drives.iter().enumerate().map(job).collect();
        let groups = self.ran(&jobs)?;
        let each = self.drives.iter().zip(&jobs).zip(&groups);
        Ok(each
            .map(|((drive, job), group)| rung(drive, point, job.region, group))
            .collect())
    }

    fn whole(&self, log: &mut Log, step: Step) -> Result<(), String> {
        let begun = Instant::now();
        let name = match step {
            Step::Discard => "discard",
            Step::Fill => "fill",
            Step::Pass => "pass",
        };
        let job = |(at, drive): (usize, &Drive)| {
            let (load, block, depth, region) = match step {
                Step::Discard => (Load::Discard, drive.bytes, 1, drive.bytes),
                Step::Fill => (Load::Write, PASS.0, PASS.1, self.span(drive)),
                Step::Pass => (Load::Write, PASS.0, PASS.1, drive.bytes),
            };
            Job {
                name: format!("drive-{at}-{name}"),
                word: drive.word().to_owned(),
                load,
                block,
                depth,
                queues: 1,
                region,
                timed: None,
                cpus: self.cpus(at)[..1].to_vec(),
            }
        };
        self.ran(&self.drives.iter().enumerate().map(job).collect::<Vec<_>>())?;
        log.steps.push(format!(
            "{{\"step\": {}, \"seconds\": {:.3}}}",
            quoted(name),
            begun.elapsed().as_secs_f64()
        ));
        Ok(())
    }

    fn worked(&self, log: &mut Log) -> Result<(), String> {
        self.released()?;
        let steps: &[Step] = match self.asked.condition {
            Condition::AsFound => &[],
            Condition::Fresh => &[Step::Discard, Step::Fill],
            Condition::Preconditioned => &[Step::Pass, Step::Pass],
        };
        steps.iter().try_for_each(|step| self.whole(log, *step))?;
        if let Some(point) = self.asked.point {
            log.rungs = self.rungs(point)?;
        }
        self.going()
    }

    fn text(&self, head: &str, log: &Log, refusal: Option<&String>) -> String {
        let drives = self.drives.iter().map(|drive| {
            let (facts, span) = (&drive.facts, self.span(drive));
            format!(
                "{{\"path\": {}, \"serial\": {}, \"nsid\": {}, \"bytes\": {}, \"write_cache\": {}, \
                 \"queue_entries\": {}, \"span_bytes\": {span}}}",
                quoted(&drive.path),
                quoted(&facts.serial),
                facts.nsid,
                drive.bytes,
                quoted(&facts.write_cache),
                facts.queue_entries
            )
        });
        format!(
            "{{\"form\": 1, {head}, \"drives\": {}, \"cpus\": {}, \
             \"condition\": {{\"name\": {}, \"steps\": {}}}, \"rungs\": {}, \
             \"refusal\": {}, \"exit\": {}}}\n",
            list(drives),
            list(self.asked.cpus.iter().map(u32::to_string)),
            quoted(self.asked.condition.name()),
            list(log.steps.iter().cloned()),
            list(log.rungs.iter().cloned()),
            stated(refusal.map(|refusal| quoted(refusal))),
            u8::from(refusal.is_some())
        )
    }
}

fn rung(drive: &Drive, point: Point, region: u64, group: &Group) -> String {
    let [read, write, _] = &group.sides;
    let side = |side: &Side| {
        let [half, most, last] = [50, 90, 99].map(|percent| stated(side.percentile_ns(percent)));
        format!(
            "{{\"requests\": {}, \"ran_ms\": {}, \"requests_per_s\": {}, \"bytes_per_s\": {}, \"p50_ns\": {half}, \"p90_ns\": {most}, \
             \"p99_ns\": {last}}}",
            side.requests,
            side.ran_ms,
            side.requests_per_s(),
            side.bytes_per_s()
        )
    };
    let levels = group.levels();
    let levels = levels.map(|(level, share)| format!("{}: {share:.6}", quoted(level)));
    let asked = point.load.percents();
    format!(
        "{{\"road\": \"kernel\", \"serial\": {}, \"nsid\": {}, \"load\": {}, \"size\": {}, \"depth\": {}, \
         \"queues\": {}, \"region_bytes\": {region}, \"requests_per_s\": {}, \"bytes_per_s\": {}, \"read\": {}, \"write\": {}, \
         \"processor_percent\": {:.2}, \"depth_levels\": {{{}}}}}",
        quoted(&drive.facts.serial),
        drive.facts.nsid,
        quoted(point.load.name()),
        point.size,
        point.depth,
        point.queues,
        read.requests_per_s().saturating_add(write.requests_per_s()),
        read.bytes_per_s().saturating_add(write.bytes_per_s()),
        stated((asked[0] > 0).then(|| side(read))),
        stated((asked[1] > 0).then(|| side(write))),
        group.processor_percent,
        levels.collect::<Vec<_>>().join(", ")
    )
}

fn admitted<'c>(host: &'c Host, asked: &'c Asked, end: Instant) -> Result<Command<'c>, String> {
    let status = host.line("proc/self/status")?;
    let allowed = status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"));
    let allowed = allowed.and_then(|list| processors(list.trim()));
    let allowed = allowed.ok_or("the command's own processors do not read")?;
    if let Some(cpu) = asked.cpus.iter().find(|cpu| !allowed.contains(cpu)) {
        return Err(format!(
            "--cpus names {cpu}, on which the command may not run"
        ));
    }
    let online = processors(&host.line("sys/devices/system/cpu/online")?);
    let online = online.ok_or("the processors online do not read")?.len();
    let most = online.min(FIO_MAX_CPUS);
    if let Some(cpu) = asked.cpus.iter().find(|cpu| **cpu as usize >= most) {
        return Err(format!(
            "--cpus names {cpu}, and fio takes numbers below {online}, the count online, and below {FIO_MAX_CPUS}"
        ));
    }
    let drives = asked
        .drives
        .iter()
        .map(|(path, serial)| Drive::marked(host, path, serial, end));
    let command = Command {
        host,
        asked,
        drives: drives.collect::<Result<_, _>>()?,
        end,
        behind: Cell::new(None),
    };
    command.fits()?;
    measure_judge::launch(&asked.fio, &[])?;
    (host.program)(Path::new(&asked.fio))?;
    host.line("proc/self/io")?;
    Ok(command)
}

fn holds(path: &Path, record: &File) -> io::Result<bool> {
    let (made, named) = (record.metadata()?, fs::symlink_metadata(path)?);
    Ok((made.dev(), made.ino()) == (named.dev(), named.ino()))
}

fn published(record: &File, directory: &File, path: &Path) -> io::Result<()> {
    record.sync_all()?;
    directory.sync_all()?;
    match holds(path, record)? {
        true => Ok(()),
        false => Err(io::Error::other(
            "the name holds another file than the one made",
        )),
    }
}

fn done(host: &Host, word: Word, asked: &Asked, begun: Instant) -> Result<(), String> {
    let end = begun.checked_add(asked.limit);
    let command = admitted(host, asked, end.ok_or("the clock cannot hold --limit-s")?)?;
    let image = fs::read(host.root.join("proc/self/exe")).map(|image| sha256::hex(&image));
    let image = image.map_err(|error| format!("the tools' program does not read: {error}"))?;
    let boot = hardware_host::boot_id(&host.root.join("proc/sys/kernel/random/boot_id"));
    let boot = boot.as_ref().and_then(|boot| boot.to_str());
    let head = format!(
        "\"word\": {}, \"tools_sha256\": {}, \"instance_type\": {}, \"boot_id\": {}",
        quoted(word.name()),
        quoted(&image),
        quoted(&host.line("sys/devices/virtual/dmi/id/product_name")?),
        quoted(boot.ok_or("the kernel's boot_id does not read")?)
    );
    let named = |error: io::Error| format!("--record {:?}: {error}", asked.record);
    let parent = asked.record.parent();
    let parent = parent.filter(|parent| !parent.as_os_str().is_empty());
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NONBLOCK)
        .open(parent.unwrap_or(Path::new(".")))
        .map_err(named)?;
    let name = asked.record.file_name();
    let name = name.ok_or_else(|| named(io::ErrorKind::InvalidFilename.into()))?;
    let within = format!("/proc/self/fd/{}", directory.as_raw_fd());
    let made = Path::new(&within).join(name);
    let mut record = measure_judge::fresh(&made, false).map_err(named)?;
    published(&record, &directory, &asked.record).map_err(|error| {
        let removed = || fs::remove_file(&made).and_then(|()| directory.sync_all());
        let left = match holds(&made, &record).is_ok_and(|own| own && removed().is_ok()) {
            true => "",
            false => ", and the empty file that the command made may stay",
        };
        format!("{}{left}", named(error))
    })?;
    let mut log = Log::default();
    let worked = command.worked(&mut log);
    let text = command.text(&head, &log, worked.as_ref().err());
    let whole = record.write_all(text.as_bytes());
    let stands = whole.is_ok() && worked.is_err();
    let written = whole.and_then(|()| published(&record, &directory, &asked.record));
    let written = written.map_err(|error| {
        let emptied = || record.set_len(0).and_then(|()| record.sync_all());
        let left = match stands || emptied().is_ok() {
            true => "",
            false => ", and what it holds is no record",
        };
        format!("{}{left}", named(error))
    });
    match (worked, written) {
        (Err(refusal), Err(unwritten)) => Err(format!("{refusal}; {unwritten}")),
        (worked, written) => worked.and(written),
    }
}

pub(in super::super) fn run(word: Word, args: &[OsString], begun: Instant) -> u8 {
    let (name, text) = (word.name(), asked::usage(word));
    if matches!(args, [help] if help == "--help") {
        return helped(text);
    }
    let asked = match asked::read(word, args) {
        Ok(asked) => asked,
        Err(reason) => {
            said(input::fault(NAME, text, &[name.into()], &reason), None);
            return 2;
        }
    };
    let ready = process::install_handlers()
        .map_err(|error| format!("the signal handlers are not installed: {error}"))
        .and_then(|()| process::refuse_ignored_sigchld());
    match ready.and_then(|()| done(&Host::own(), word, &asked, begun)) {
        Ok(()) => 0,
        Err(reason) => {
            said(format!("{NAME} {name}: {reason}\n"), None);
            1
        }
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
