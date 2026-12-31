use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::command::said;
use super::super::share::rows::members;
use super::super::share::{self, Doc, Metric, pattern, words};
use super::super::start::{Asked as Owners, Ended, Owner, Ran, WORDS};
use super::super::unit::{listed, run_record};
use super::admitted::{FILE_MAX_BYTES, document};
use super::plan::{Asked, Ceiling, Plan, RAW_SLACK_S};
use crate::environ::{self, Environ};
use crate::measure::input;
use crate::measure::reader::Value;
use crate::measure::sha256;
use crate::measure::tape::quoted;
use crate::measure::workload::Workload;

pub(super) const REST_US: u64 = 60_000_000;
const BACK_US: u64 = 60_000_000;
const LOOK: Duration = Duration::from_millis(100);
const WHOLE_LIMIT_S: u64 = 86_400;
const START_SLACK_S: u64 = 120;
const POINT_S: u64 = 30;

pub(super) trait Host {
    fn now_us(&self) -> Result<u64, String>;
    fn raw(&self, args: &[OsString]) -> u8;
    fn judge(&self, args: &[OsString]) -> u8;
    fn start(&self, owners: &Owners) -> Result<(Ran, Result<(), String>), String>;
    fn node(&self, serial: &str) -> Option<String>;
    fn signal(&self) -> Option<i32>;
    fn pause(&self, length: Duration);
}

pub(super) struct Run<'r> {
    pub(super) host: &'r dyn Host,
    pub(super) asked: Asked<'r>,
    pub(super) ceiling: Ceiling,
    pub(super) plan: Plan,
    pub(super) workload: Workload,
    pub(super) drives: Vec<Owner>,
    pub(super) drive_bytes: Vec<u64>,
    pub(super) condition: String,
    pub(super) shape: (u64, u64),
    pub(super) raw_cpus: String,
    pub(super) fio: String,
    pub(super) measure: OsString,
    pub(super) environ: Environ,
    pub(super) commit: String,
    pub(super) executable: String,
    pub(super) pages: u64,
    pub(super) dir: PathBuf,
    pub(super) sizes: String,
    pub(super) written: String,
    pub(super) sweeps: Vec<String>,
    pub(super) point: String,
    pub(super) pairs: Vec<[String; 3]>,
    pub(super) ended_us: u64,
    pub(super) stop: Option<String>,
}

struct Conditioned {
    named: String,
    at_us: u64,
    release_us: u64,
}

fn words_of(line: &[&str]) -> Vec<OsString> {
    line.iter().map(OsString::from).collect()
}

fn reference(file: &str, sha256: &str) -> String {
    members([("file", quoted(file)), ("sha256", quoted(sha256))])
}

pub(super) fn kept(dir: &Path, name: &str, bytes: &[u8]) -> Result<String, String> {
    let write = || {
        let mut file = File::create_new(dir.join(name))?;
        io::Write::write_all(&mut file, bytes)?;
        file.sync_all()
    };
    write().map_err(|error: io::Error| format!("{name} is not written: {error}"))?;
    Ok(reference(name, &sha256::hex(bytes)))
}

fn replaced(dir: &Path, name: &str, text: &str) -> io::Result<()> {
    let staged = dir.join(format!("{name}.new"));
    let mut file = File::create_new(&staged)?;
    io::Write::write_all(&mut file, text.as_bytes())?;
    file.sync_all()?;
    let dir = File::open(dir).and_then(|held| held.sync_all().map(|()| (held, dir.join(name))));
    let (held, series) = dir?;
    fs::rename(&staged, series)?;
    held.sync_all()
}

fn unproven(owner: &Ended, run: (&str, u64), build: [&str; 2]) -> Option<String> {
    owner.pid?;
    if owner.exit.is_none() {
        let how = |signal| format!("signal {signal} ended its owner");
        return Some(
            owner
                .signal
                .map_or("its owner may still run".to_owned(), how),
        );
    }
    let marked = owner.state.join("cell-unstopped").symlink_metadata();
    if !marked.is_err_and(|error| error.kind() == io::ErrorKind::NotFound) {
        return Some("its state directory may hold cell-unstopped".to_owned());
    }
    let record = match run_record(&owner.state, run, build) {
        Ok(record) => record,
        Err(refusal) => return Some(refusal.why),
    };
    let null = |member: &str| record.member(member) == Ok(&Value::Null);
    let unbound = Value::Text("no bind stood".to_owned());
    let freed = null("release") || record.member("release") == Ok(&unbound);
    let why = "its cell-record states no release of the drive";
    (!null("unstopped") || !freed).then(|| why.to_owned())
}

impl Run<'_> {
    fn unsignalled(&self) -> Result<(), String> {
        let signal = self.host.signal();
        signal.map_or(Ok(()), |signal| Err(format!("signal {signal} arrived")))
    }

    fn back(&mut self) -> Result<(), String> {
        let end = self.ended_us.saturating_add(BACK_US);
        for at in 0..self.drives.len() {
            self.drives[at].device = loop {
                let serial = &self.drives[at].serial;
                if let Some(node) = self.host.node(serial) {
                    break node;
                }
                self.unsignalled()?;
                if self.host.now_us()? >= end {
                    let why =
                        "is no one block device, and the 60 s that it has to come back are over";
                    return Err(format!("the drive {serial} {why}"));
                }
                self.host.pause(LOOK);
            };
        }
        Ok(())
    }

    fn raw(&self, word: &str, record: &str, rest: &[&str]) -> u8 {
        let mut args = words_of(&[word]);
        for drive in &self.drives {
            args.push("--drive".into());
            args.push(format!("{}={}", drive.device, drive.serial).into());
        }
        let (span, record) = (self.ceiling.span.to_string(), self.dir.join(record));
        let own = [
            "--span",
            &span,
            "--cpus",
            &self.raw_cpus,
            "--fio",
            &self.fio,
        ];
        args.extend(words_of(&own));
        args.extend(["--record".into(), record.into_os_string()]);
        args.extend(words_of(rest));
        self.host.raw(&args)
    }

    fn recorded(&self, name: &str, status: u8) -> Result<Option<(String, Doc)>, String> {
        let path = self.dir.join(name);
        let record = match document(&path) {
            Ok((_, record)) => record,
            Err(why) if status == 0 && path.exists() => {
                return Err(format!(
                    "{name} ended well and its record does not read: {why}"
                ));
            }
            Err(_) => return Ok(None),
        };
        let own = record.number("exit") == Ok(u64::from(status));
        Ok(own.then(|| (reference(name, record.digest()), record)))
    }

    fn conditioned(&mut self, record: String, again: bool) -> Result<Conditioned, String> {
        self.unsignalled()?;
        if again {
            self.back()?;
        }
        let limit = WHOLE_LIMIT_S.to_string();
        let mut rest = vec!["--condition", &self.condition, "--limit-s", &limit];
        rest.extend(again.then_some("--again"));
        let begun_us = self.host.now_us()?;
        let status = self.raw("condition", &record, &rest);
        self.unsignalled()?;
        let made = self.recorded(&record, status)?.filter(|_| status == 0);
        let made = made.ok_or_else(|| match status {
            0 => format!("the condition {record} ended well and its record does not read so"),
            _ => format!("the condition {record} ended with status {status}"),
        });
        let (named, made) = made?;
        for at in 0..self.drives.len() {
            let (bytes, swept) = (
                made.number(&format!("drives.{at}.bytes"))?,
                self.drive_bytes[at],
            );
            if bytes != swept {
                let serial = &self.drives[at].serial;
                return Err(format!(
                    "the drive {serial} holds {bytes} bytes and its ceiling is of another size, {swept}"
                ));
            }
            let cache = made.text(&format!("drives.{at}.write_cache"))?;
            if self.asked.metric != Metric::Hit && cache != "write through" {
                let serial = &self.drives[at].serial;
                return Err(format!(
                    "the drive {serial} reports {cache}, and no write counts there"
                ));
            }
        }
        let at_us = made.number("conditioned_us")?;
        if !(begun_us..=self.host.now_us()?).contains(&at_us) {
            return Err(format!(
                "the condition {record} states its end at {at_us}, outside its run"
            ));
        }
        Ok(Conditioned {
            named,
            at_us,
            release_us: at_us.saturating_add(REST_US),
        })
    }

    fn side(
        record: String,
        made: Conditioned,
        [released_us, first_us]: [u64; 2],
        more: Option<String>,
    ) -> String {
        let own = [
            ("record", record),
            ("condition", made.named),
            ("conditioned_us", made.at_us.to_string()),
            ("released_us", released_us.to_string()),
            ("first_us", first_us.to_string()),
        ];
        members(own.into_iter().chain(more.map(|busy| ("busy", busy))))
    }

    /// The inner error is the status of a point that left no usable record.
    fn raw_side(
        &mut self,
        name: &str,
        length: &[String],
        limit_s: u64,
    ) -> Result<Result<String, u8>, String> {
        let made = self.conditioned(format!("{name}-condition"), true)?;
        let release = made.release_us;
        let load = pattern(self.asked.metric);
        let (depth, queues) = (self.shape.0.to_string(), self.shape.1.to_string());
        let (at, limit) = (release.to_string(), (limit_s + RAW_SLACK_S).to_string());
        let sizes = self.dir.join("sizes").to_string_lossy().into_owned();
        let own = [
            ["--load", load],
            ["--workload", &sizes],
            ["--depth", &depth],
            ["--queues", &queues],
            ["--start-at-us", &at],
            ["--limit-s", &limit],
        ];
        let mut rest = own.concat();
        rest.extend(length.iter().map(String::as_str));
        let status = self.raw("point", name, &rest);
        let Some((named, record)) = self.recorded(name, status)? else {
            return Ok(Err(status));
        };
        let started = match record.number("fio_start_us") {
            Err(_) if status == 0 => return Ok(Err(status)),
            started => started.unwrap_or(release),
        };
        Ok(Ok(Run::side(named, made, [started; 2], None)))
    }

    fn owners(&self, name: &str, pair: u64, load_at_us: u64) -> Owners {
        let mut environ = self.environ.clone();
        let (metric, load) = words(self.asked.metric, self.asked.load);
        let own = [
            ("RUN", format!("share-{metric}-{load}")),
            ("CYCLE", pair.to_string()),
            ("SEED", pair.to_string()),
            ("BYTES", self.ceiling.span.to_string()),
            ("LIMIT_S", self.plan.limit_s.to_string()),
            ("COMMIT", self.commit.clone()),
            ("CLASS", "characterization".to_owned()),
            ("COMPARE", "edges".to_owned()),
            ("ENDS", "saturation".to_owned()),
        ];
        for (name, value) in own {
            environ::set(&mut environ, &format!("KESTRIKE_CELL_{name}"), value.into());
        }
        let workload = self.dir.join("workload").into_os_string();
        environ::set(&mut environ, "KESTRIKE_CELL_WORKLOAD", workload);
        let kind = self.asked.kind.kind();
        let word = if kind == "ebs" {
            "measure"
        } else {
            environ::set(&mut environ, "KESTRIKE_CELL_KIND", kind.into());
            "kinds-measure"
        };
        Owners {
            program: self.measure.clone(),
            args: vec![word.into()],
            environ,
            owners: self.drives.clone(),
            dir: self.dir.join(format!("{name}-owners")),
            pages: self.pages,
            words: &WORDS[..3],
            load_at_us,
            limit_us: (self.plan.limit_s + START_SLACK_S) * 1_000_000,
        }
    }

    fn busy(&self, owners: &Owners, ended: &[Ended]) -> Result<String, String> {
        let word = match self.asked.metric {
            Metric::Fill => "FILL-BUSY ",
            Metric::Hit | Metric::Mixed => "BUSY ",
        };
        let mut lines = Vec::new();
        for at in (0..ended.len()).filter(|at| ended[*at].pid.is_some()) {
            let out = owners.dir.join(format!("owner-{at}.out"));
            let out = input::file(&out, FILE_MAX_BYTES);
            let out = out.map_err(|why| format!("the output of owner {at}: {why}"))?;
            let out = String::from_utf8_lossy(&out);
            let mut own = out.lines().filter(|line| line.starts_with(word));
            let one = own.next().filter(|_| own.next().is_none());
            lines.extend(one.map(quoted));
        }
        Ok(listed(lines.into_iter()))
    }

    fn cache_side(&mut self, name: &str, pair: u64) -> Result<String, String> {
        let made = self.conditioned(format!("{name}-condition"), true)?;
        let release = made.release_us;
        let owners = self.owners(name, pair, release);
        let environ = |name: &str| {
            let value = environ::get(&owners.environ, &format!("KESTRIKE_CELL_{name}"));
            value.map(|value| value.to_owned()).unwrap_or_default()
        };
        let (ran, written) = self.host.start(&owners)?;
        let (run, build) = (environ("RUN"), [self.commit.as_str(), &self.executable]);
        let run = (&*run.to_string_lossy(), pair);
        let ended = ran.owners.iter().zip(&self.drives);
        let held = ended.filter_map(|(owner, drive)| {
            let why = unproven(owner, run, build)?;
            Some(format!("{}: {why}", drive.serial))
        });
        let held = held.collect::<Vec<_>>().join("; ");
        if !held.is_empty() {
            let bound = "no proof that these drives are free, so reboot the host first, by a platform \
                         reset and no kexec, which resets no drive";
            self.stop = Some(format!("{bound}: {held}"));
        }
        written?;
        self.ended_us = self.host.now_us()?;
        if let Some(why) = &ran.refusal {
            said(&format!("the owners of {name}: {why}"), 1);
        }
        let alive = |own: &Ended| own.pid.is_some() && own.exit.or(own.signal).is_none();
        if ran.owners.iter().any(alive) {
            return Ok("null".to_owned());
        }
        let (count, cycle) = (self.drives.len().to_string(), pair.to_string());
        let mut args = words_of(&["judge", "--owners", &count, "--cycle", &cycle]);
        for (owner, drive) in ran.owners.iter().zip(&self.drives) {
            let mut unit = owner.state.clone().into_os_string();
            unit.push(format!("={}", drive.serial));
            args.extend(["--unit".into(), unit]);
        }
        args.extend(["--run".into(), environ("RUN")]);
        args.extend(["--workload".into(), environ("WORKLOAD")]);
        args.extend(words_of(&[
            "--commit",
            &self.commit,
            "--executable",
            &self.executable,
        ]));
        args.extend(["--record".into(), self.dir.join(name).into_os_string()]);
        let burst = Plan::burst_words(&self.asked, &self.ceiling);
        args.extend(burst.iter().map(OsString::from));
        let status = self.host.judge(&args);
        let record = self.recorded(name, status)?;
        let record = record.filter(|_| status != 0 || ran.refusal.is_none());
        let Some((named, record)) = record else {
            return Ok("null".to_owned());
        };
        let released = ran.released_us.first().map_or(release, |(_, at)| *at);
        let first = record.number("phases.0.begin_us").unwrap_or(released);
        let busy = self.busy(&owners, &ran.owners)?;
        Ok(Run::side(named, made, [released, first], Some(busy)))
    }

    fn series(&self) -> String {
        let (metric, load) = words(self.asked.metric, self.asked.load);
        let pairs = self.pairs.iter().map(|[first, raw, cache]| {
            members([
                ("first", quoted(first)),
                ("raw", raw.clone()),
                ("cache", cache.clone()),
            ])
        });
        let build = [
            ("commit", quoted(&self.commit)),
            ("executable_sha256", quoted(&self.executable)),
        ];
        let ceiling = [
            ("sweeps", listed(self.sweeps.iter().cloned())),
            ("point", self.point.clone()),
        ];
        let series = members([
            ("form", "1".to_owned()),
            ("metric", quoted(metric)),
            ("load", quoted(load)),
            ("burst_s", self.asked.burst_s.to_string()),
            ("condition", quoted(&self.condition)),
            ("build", members(build)),
            ("workload", self.written.clone()),
            ("sizes", self.sizes.clone()),
            ("ceiling", members(ceiling)),
            ("pairs_set", self.asked.pairs.to_string()),
            ("pairs", listed(pairs)),
        ]);
        format!("{series}\n")
    }

    fn saved(&self) -> Result<(), String> {
        let written = replaced(&self.dir, "series", &self.series());
        written.map_err(|error| format!("the series is not written: {error}"))
    }

    pub(super) fn whole(&mut self, pointed: bool) -> Result<(), String> {
        self.conditioned("condition".to_owned(), false)?;
        if pointed {
            self.ceiling.per_s = self.pointed()?;
            self.plan = Plan::of(&self.asked, &self.ceiling)?;
        }
        let text = self.plan.workload(&self.asked, self.ceiling.span);
        let read = Workload::read(text.as_bytes());
        self.workload = read.map_err(|refusal| format!("the workload: {refusal}"))?;
        self.written = kept(&self.dir, "workload", text.as_bytes())?;
        self.saved()?;
        self.paired()?;
        let whole = "each pair has ended, and measure-host share has not judged the series yet";
        self.back().map_err(|why| format!("{why}; {whole}"))
    }

    fn pointed(&mut self) -> Result<f64, String> {
        let burst_s = self.asked.burst_s;
        let seconds = burst_s + POINT_S;
        let length = [
            "--seconds",
            &seconds.to_string(),
            "--burst-s",
            &burst_s.to_string(),
        ];
        let limit_s = REST_US / 1_000_000 + seconds + RAW_SLACK_S;
        let refused = match self.raw_side("ceiling-point", &length.map(str::to_owned), limit_s)? {
            Ok(side) => {
                self.point = side;
                Ok(())
            }
            Err(status) => Err(format!(
                "the ceiling's raw point ended with status {status} and no record that gives a ceiling"
            )),
        };
        self.written = self.sizes.clone();
        self.saved()?;
        self.unsignalled()?;
        refused?;
        share::ceiling_per_s(&self.dir.join("series"))
    }

    fn paired(&mut self) -> Result<(), String> {
        for pair in 1..=self.asked.pairs {
            let raw_first = pair % 2 == 1;
            let first = if raw_first { "raw" } else { "cache" };
            let null = || "null".to_owned();
            self.pairs.push([first.to_owned(), null(), null()]);
            for raw in [raw_first, !raw_first] {
                let side = if raw {
                    let seeded = (&self.workload, pair);
                    let length = self.plan.raw_length(&self.asked, &self.ceiling, seeded)?;
                    let side = self.raw_side(&format!("raw-{pair}"), &length, self.plan.limit_s);
                    side.map(|side| side.unwrap_or_else(|_| null()))
                } else {
                    self.cache_side(&format!("cache-{pair}"), pair)
                };
                let saved = side.and_then(|side| {
                    let last = self.pairs.last_mut().expect("the pair was pushed");
                    last[if raw { 1 } else { 2 }] = side;
                    self.saved()
                });
                match (self.stop.take(), saved) {
                    (None, saved) => saved?,
                    (Some(held), Ok(())) => return Err(held),
                    (Some(held), Err(why)) => return Err(format!("{held}. Behind that, {why}")),
                }
                self.unsignalled()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "sides_tests.rs"]
mod tests;
