//! Attributing the child-sector increase to fio requires fio to be the only child the process reaps
//! during the `Command::ran` measurement.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

use super::super::NAME;
use super::super::run::{helped, said};
use super::asked::{self, Asked, Condition, MIB, Point, Word, processors};
use super::drive::{Drive, Host};
use super::rung::{Group, Job, Load, Side, groups};
use crate::measure::input;
use crate::measure::sha256;
use crate::measure::tape::quoted;
use crate::process::{self, INTERRUPT, Interrupted};
use crate::tools::measure_judge;

const SECTOR_BYTES: u64 = 512;
const SLACK: Duration = Duration::from_secs(30);
const RUNG_S: (u64, u64) = (2, 10);
const PASS: (u64, u64) = (131_072, 32);

struct Command<'c> {
    host: &'c Host,
    asked: &'c Asked,
    drives: Vec<Drive>,
    end: Instant,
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
        let queues = self.asked.point.map_or(most, |point| point.queues);
        if most == 0 || queues > most {
            return Err(format!(
                "--cpus gives a drive {most} processors for its {queues} queues"
            ));
        }
        for drive in &self.drives {
            let (path, span) = (&drive.path, self.span(drive));
            if span > drive.bytes || span / most < MIB {
                return Err(format!(
                    "the span of {span} bytes passes the {} of {path:?} or gives one of {most} \
                     queues under {MIB}",
                    drive.bytes
                ));
            }
            if self.asked.condition == Condition::Fresh && !drive.discards() {
                return Err(format!(
                    "{path:?} takes no discard, and fresh starts with one"
                ));
            }
        }
        self.sectors().map(drop)
    }

    fn sectors(&self) -> Result<[u64; 2], String> {
        self.drives
            .iter()
            .try_fold([0_u64; 2], |[moved, trimmed], drive| {
                let [more, further] = drive.sectors()?;
                Ok([moved.wrapping_add(more), trimmed.wrapping_add(further)])
            })
    }

    fn ended(&self, jobs: &[Job]) -> Result<Output, String> {
        if let Some(signal) = INTERRUPT.recorded() {
            return Err(format!("signal {signal} arrived ahead of a run of fio"));
        }
        let left = self.end.saturating_duration_since(Instant::now());
        let reached = format!("the command reached its {} s", self.asked.limit.as_secs());
        if left.is_zero() {
            return Err(reached);
        }
        let own = jobs.iter().find_map(|job| job.timed);
        let own = own.map(|(warm, seconds)| Duration::from_secs(warm + seconds) + SLACK);
        let limit = own.map_or(left, |own| own.min(left));
        let mut arguments = vec!["--output-format=json+".to_owned()];
        arguments.extend(jobs.iter().flat_map(Job::arguments));
        let child = measure_judge::launch(&self.asked.fio, &arguments)?
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("fio does not start: {error}"))?;
        match process::captured_within(child, limit, &INTERRUPT) {
            Ok(Ok(Some(output))) => Ok(output),
            Ok(Ok(None)) if limit == left => Err(format!("{reached} and killed fio")),
            Ok(Ok(None)) => Err(format!("fio ran past {} s and was killed", limit.as_secs())),
            Ok(Err(error)) => Err(format!("fio's exit is not read, and it may run: {error}")),
            Err(Interrupted(signal)) => Err(format!("signal {signal} arrived: fio was killed")),
        }
    }

    fn ran(&self, jobs: &[Job]) -> Result<Vec<Group>, String> {
        let uncounted = |error: io::Error| format!("fio's own sectors are not read: {error}");
        let own = || (self.host.moved)(&self.host.root).map_err(uncounted);
        let (before, reaped) = (self.sectors()?, own()?);
        let output = self.ended(jobs)?;
        let own = own()?.saturating_sub(reaped);
        let after = self.sectors()?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            let first = said.lines().next().unwrap_or_default();
            return Err(format!("fio ended with {}: {first}", output.status));
        }
        self.drives
            .iter()
            .try_for_each(|drive| drive.unchanged(self.host))?;
        let trims = jobs.iter().filter(|job| job.load == Load::Discard);
        let trimmed = trims.map(|job| job.region).sum::<u64>() / SECTOR_BYTES;
        let [moved, discarded] = [0, 1].map(|at: usize| after[at].wrapping_sub(before[at]));
        if moved > own || discarded > trimmed {
            return Err(format!(
                "another program used the drive while fio ran: the kernel counts {moved} sectors \
                 moved and {discarded} discarded, and fio's own are {own} and {trimmed}"
            ));
        }
        groups(&output.stdout, jobs)
    }

    fn rungs(&self, point: Point) -> Result<Vec<String>, String> {
        let job = |(at, drive): (usize, &Drive)| Job {
            name: format!("drive-{at}-{}", point.size),
            word: drive.word.clone(),
            load: point.load,
            block: point.size,
            depth: point.depth,
            queues: point.queues,
            region: self.span(drive) / point.queues / MIB * MIB,
            timed: Some(RUNG_S),
            cpus: self.cpus(at)[..point.queues as usize].to_vec(),
        };
        let groups = self.ran(&self.drives.iter().enumerate().map(job).collect::<Vec<_>>())?;
        let each = self.drives.iter().zip(&groups);
        Ok(each
            .map(|(drive, group)| rung(drive, point, group))
            .collect())
    }

    fn whole(&self, log: &mut Log, step: &str) -> Result<(), String> {
        let begun = Instant::now();
        let job = |(at, drive): (usize, &Drive)| {
            let (load, block, depth, region) = match step {
                "discard" => (Load::Discard, drive.bytes, 1, drive.bytes),
                "fill" => (Load::Write, PASS.0, PASS.1, self.span(drive)),
                _ => (Load::Write, PASS.0, PASS.1, drive.bytes),
            };
            Job {
                name: format!("drive-{at}-{step}"),
                word: drive.word.clone(),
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
            quoted(step),
            begun.elapsed().as_secs_f64()
        ));
        Ok(())
    }

    fn worked(&self, log: &mut Log) -> Result<(), String> {
        let steps: &[&str] = match self.asked.condition {
            Condition::AsFound => &[],
            Condition::Fresh => &["discard", "fill"],
            Condition::Preconditioned => &["pass", "pass"],
        };
        steps.iter().try_for_each(|step| self.whole(log, step))?;
        if let Some(point) = self.asked.point {
            log.rungs = self.rungs(point)?;
        }
        Ok(())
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

fn rung(drive: &Drive, point: Point, group: &Group) -> String {
    let [read, write, _] = &group.sides;
    let side = |side: &Side| {
        let [half, most, last] = [50, 90, 99].map(|percent| stated(side.percentile_ns(percent)));
        format!(
            "{{\"requests_per_s\": {}, \"bytes_per_s\": {}, \"p50_ns\": {half}, \"p90_ns\": {most}, \
             \"p99_ns\": {last}}}",
            side.requests_per_s, side.bytes_per_s
        )
    };
    let levels = group.depth_levels.iter();
    let levels = levels.map(|(level, share)| format!("{}: {share}", quoted(level)));
    let asked = point.load.percents();
    format!(
        "{{\"road\": \"kernel\", \"serial\": {}, \"nsid\": {}, \"load\": {}, \"size\": {}, \"depth\": {}, \
         \"queues\": {}, \"requests_per_s\": {}, \"bytes_per_s\": {}, \"read\": {}, \"write\": {}, \
         \"processor_percent\": {:.2}, \"depth_levels\": {{{}}}}}",
        quoted(&drive.facts.serial),
        drive.facts.nsid,
        quoted(point.load.name()),
        point.size,
        point.depth,
        point.queues,
        read.requests_per_s.saturating_add(write.requests_per_s),
        read.bytes_per_s.saturating_add(write.bytes_per_s),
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
    measure_judge::launch(&asked.fio, &[])?;
    measure_judge::kernel_form(Path::new(&asked.fio))?;
    let drives = asked
        .drives
        .iter()
        .map(|(path, serial)| Drive::marked(host, path, serial));
    let command = Command {
        host,
        asked,
        drives: drives.collect::<Result<_, _>>()?,
        end,
    };
    command.fits().map(|()| command)
}

fn kept(mut record: File, path: &Path, text: &str) -> io::Result<()> {
    record.write_all(text.as_bytes())?;
    record.sync_all()?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    File::open(parent.unwrap_or(Path::new(".")))?.sync_all()
}

fn done(host: &Host, word: Word, asked: &Asked, begun: Instant) -> Result<(), String> {
    let end = begun.checked_add(asked.limit);
    let command = admitted(host, asked, end.ok_or("the clock cannot hold --limit-s")?)?;
    let image = fs::read(host.root.join("proc/self/exe"));
    let image = image.map_err(|error| format!("the tools' program does not read: {error}"))?;
    let head = format!(
        "\"word\": {}, \"tools_sha256\": {}, \"instance_type\": {}, \"boot_id\": {}",
        quoted(word.name()),
        quoted(&sha256::hex(&image)),
        quoted(&host.line("sys/devices/virtual/dmi/id/product_name")?),
        quoted(&host.line("proc/sys/kernel/random/boot_id")?)
    );
    let named = |error: io::Error| format!("--record {:?}: {error}", asked.record);
    let record = measure_judge::fresh(&asked.record, false).map_err(named)?;
    let mut log = Log::default();
    let worked = command.worked(&mut log);
    let text = command.text(&head, &log, worked.as_ref().err());
    let written = kept(record, &asked.record, &text).map_err(named);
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
