use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::command::said;
use super::super::share::{Doc, Metric, members, pattern, words};
use super::super::start::{Asked as Owners, Ended, Owner, Ran, WORDS};
use super::super::unit::listed;
use super::plan::{Asked, Ceiling, Plan};
use crate::environ::{self, Environ};
use crate::measure::input;
use crate::measure::reader;
use crate::measure::sha256;
use crate::measure::tape::quoted;
use crate::measure::workload::Workload;

pub(super) const REST_US: u64 = 60_000_000;
const BACK_US: u64 = 60_000_000;
const LOOK: Duration = Duration::from_millis(100);
const WHOLE_LIMIT_S: u64 = 86_400;
const START_SLACK_S: u64 = 120;
const FILE_MAX_BYTES: u64 = 1 << 26;

pub(super) trait Host {
    fn now_us(&self) -> Result<u64, String>;
    fn raw(&self, args: &[OsString]) -> u8;
    fn judge(&self, args: &[OsString]) -> u8;
    fn start(&self, owners: &Owners) -> Result<Ran, String>;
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
    pub(super) sweeps: Vec<String>,
    pub(super) point: String,
    pub(super) pairs: Vec<[String; 3]>,
}

struct Conditioned {
    named: String,
    at_us: u64,
}

fn words_of(line: &[&str]) -> Vec<OsString> {
    line.iter().map(OsString::from).collect()
}

pub(super) fn named(dir: &Path, file: &str) -> Result<String, String> {
    let bytes = input::file(&dir.join(file), FILE_MAX_BYTES);
    let bytes = bytes.map_err(|why| format!("{file}: {why}"))?;
    let digest = quoted(&sha256::hex(&bytes));
    Ok(members([("file", quoted(file)), ("sha256", digest)]))
}

pub(super) fn document(path: &Path) -> Result<(Vec<u8>, Doc), String> {
    let name = path.display().to_string();
    let bytes = input::file(path, FILE_MAX_BYTES).map_err(|why| format!("{name}: {why}"))?;
    let value = reader::parse(&bytes).map_err(|fault| format!("{name}: {fault}"))?;
    let sha256 = sha256::hex(&bytes);
    let doc = Doc {
        name,
        sha256,
        value,
    };
    Ok((bytes, doc))
}

fn read(dir: &Path, file: &str) -> Result<Doc, String> {
    document(&dir.join(file)).map(|(_, document)| document)
}

fn replaced(dir: &Path, name: &str, text: &str) -> io::Result<()> {
    let staged = dir.join(format!("{name}.new"));
    let mut file = File::create_new(&staged)?;
    io::Write::write_all(&mut file, text.as_bytes())?;
    file.sync_all()?;
    fs::rename(&staged, dir.join(name))?;
    File::open(dir)?.sync_all()
}

impl Run<'_> {
    fn unsignalled(&self) -> Result<(), String> {
        let signal = self.host.signal();
        signal.map_or(Ok(()), |signal| Err(format!("signal {signal} arrived")))
    }

    fn back(&mut self) -> Result<(), String> {
        let end = self.host.now_us()?.saturating_add(BACK_US);
        for at in 0..self.drives.len() {
            self.drives[at].device = loop {
                let serial = &self.drives[at].serial;
                if let Some(node) = self.host.node(serial) {
                    break node;
                }
                self.unsignalled()?;
                if self.host.now_us()? >= end {
                    let why = "is no block device again within 60 s of its owner's exit";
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

    fn conditioned(&mut self, record: String, again: bool) -> Result<Conditioned, String> {
        self.back()?;
        let limit = WHOLE_LIMIT_S.to_string();
        let mut rest = vec!["--condition", &self.condition, "--limit-s", &limit];
        rest.extend(again.then_some("--again"));
        let status = self.raw("condition", &record, &rest);
        self.unsignalled()?;
        if status != 0 {
            return Err(format!("the condition {record} ended with status {status}"));
        }
        Ok(Conditioned {
            at_us: read(&self.dir, &record)?.number("conditioned_us")?,
            named: named(&self.dir, &record)?,
        })
    }

    fn side(
        &self,
        record: &str,
        made: &Conditioned,
        instants: [u64; 2],
        more: Option<String>,
    ) -> Result<String, String> {
        let [released_us, first_us] = instants;
        let own = [
            ("record", named(&self.dir, record)?),
            ("condition", made.named.clone()),
            ("conditioned_us", made.at_us.to_string()),
            ("released_us", released_us.to_string()),
            ("first_us", first_us.to_string()),
        ];
        Ok(members(
            own.into_iter().chain(more.map(|busy| ("busy", busy))),
        ))
    }

    fn raw_side(&mut self, name: &str, length: &[String]) -> Result<String, String> {
        let made = self.conditioned(format!("{name}-condition"), true)?;
        let release = made.at_us + REST_US;
        let load = pattern(self.asked.metric);
        let (depth, queues) = (self.shape.0.to_string(), self.shape.1.to_string());
        let (at, limit) = (release.to_string(), (self.plan.limit_s + 120).to_string());
        let sizes = self.dir.join("sizes").to_string_lossy().into_owned();
        let mut rest = vec![
            "--load",
            load,
            "--workload",
            &sizes,
            "--depth",
            &depth,
            "--queues",
            &queues,
            "--start-at-us",
            &at,
            "--limit-s",
            &limit,
        ];
        rest.extend(length.iter().map(String::as_str));
        self.raw("point", name, &rest);
        self.unsignalled()?;
        let Ok(record) = read(&self.dir, name) else {
            return Ok("null".to_owned());
        };
        let first = record.number("fio_start_us").unwrap_or(release);
        self.side(name, &made, [release, first], None)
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

    fn busy(&self, owners: &Owners) -> Result<String, String> {
        let word = match self.asked.metric {
            Metric::Fill => "FILL-BUSY ",
            Metric::Hit | Metric::Mixed => "BUSY ",
        };
        let mut lines = Vec::new();
        for at in 0..owners.owners.len() {
            let out = owners.dir.join(format!("owner-{at}.out"));
            let out = input::file(&out, FILE_MAX_BYTES);
            let out = out.map_err(|why| format!("the output of owner {at}: {why}"))?;
            let out = String::from_utf8_lossy(&out);
            let own = out.lines().filter(|line| line.starts_with(word));
            lines.extend(own.map(quoted));
        }
        Ok(listed(lines.into_iter()))
    }

    fn cache_side(&mut self, name: &str, pair: u64) -> Result<String, String> {
        let made = self.conditioned(format!("{name}-condition"), true)?;
        let release = made.at_us + REST_US;
        let owners = self.owners(name, pair, release);
        let ran = self.host.start(&owners)?;
        if let Some(why) = &ran.refusal {
            said(&format!("the owners of {name}: {why}"));
        }
        self.unsignalled()?;
        let ended = ran.owners.iter().zip(&self.drives);
        let running = |(owner, drive): (&Ended, &Owner)| {
            let left = owner.pid.is_some() && owner.exit.is_none() && owner.signal.is_none();
            left.then(|| drive.serial.clone())
        };
        if let Some(serial) = ended.filter_map(running).next() {
            return Err(format!(
                "the owner of {serial} still runs, and its drive stays bound"
            ));
        }
        let (count, cycle) = (self.drives.len().to_string(), pair.to_string());
        let environ = |name: &str| {
            let value = environ::get(&owners.environ, &format!("KESTRIKE_CELL_{name}"));
            value.map(|value| value.to_owned()).unwrap_or_default()
        };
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
        self.host.judge(&args);
        let Ok(record) = read(&self.dir, name) else {
            return Ok("null".to_owned());
        };
        let released = ran.released_us.first().map_or(release, |(_, at)| *at);
        let first = record.number("phases.0.begin_us").unwrap_or(released);
        let busy = self.busy(&owners)?;
        self.side(name, &made, [released, first], Some(busy))
    }

    fn series(&self) -> Result<String, String> {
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
            ("workload", named(&self.dir, "workload")?),
            ("sizes", named(&self.dir, "sizes")?),
            ("ceiling", members(ceiling)),
            ("pairs_set", self.asked.pairs.to_string()),
            ("pairs", listed(pairs)),
        ]);
        Ok(format!("{series}\n"))
    }

    fn written(&self) -> Result<(), String> {
        let written = replaced(&self.dir, "series", &self.series()?);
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
        let put = fs::write(self.dir.join("workload"), text);
        put.map_err(|error| format!("the workload is not written: {error}"))?;
        self.written()?;
        self.paired()
    }

    fn pointed(&mut self) -> Result<f64, String> {
        let burst_s = self.asked.burst_s;
        let seconds = (burst_s + 30).to_string();
        let length = ["--seconds", &seconds, "--burst-s", &burst_s.to_string()];
        self.point = self.raw_side("ceiling-point", &length.map(str::to_owned))?;
        read(&self.dir, "ceiling-point")?.figure("settled.payload_bytes_per_s")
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
                    self.raw_side(&format!("raw-{pair}"), &length)?
                } else {
                    self.cache_side(&format!("cache-{pair}"), pair)?
                };
                let last = self.pairs.last_mut().expect("the pair was pushed");
                last[if raw { 1 } else { 2 }] = side;
                self.written()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "sides_tests.rs"]
mod tests;
