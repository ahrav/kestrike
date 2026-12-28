use std::ffi::OsString;
use std::io;
use std::os::fd::AsFd;
use std::path::PathBuf;

use super::super::command::said;
use super::super::record::or_null;
use super::super::unit::{Refusal, listed, refusal};
use super::pairs::Judged;
use super::rows::{self, members};
use super::series::{Load, Metric, Series};
use super::settings::BURST;
use crate::measure::input;
use crate::measure::tape::quoted;
use crate::stream::emit;
use crate::tools::measure_pair::published;

const BUILDS_MOST: usize = 2;

const USAGE: &str = "\
usage: measure-host share --series FILE [--series FILE]... --record FILE
share reads series of raw and cache runs in pairs on the same drives and prints the cache's share of
the drives' ceiling with its 95 percent bound. FILE is one JSON object of form 1 for one metric (hit,
fill or mixed), one load (saturation, half or ninety) and one build. A call takes the three loads of
one build, and those of a second build beside them: each row then holds both, the first named ahead.
A series names each record by a file under its own directory and that file's SHA-256: the sweeps of
measure-raw that give the ceiling, a raw point over all drives where there are several or the boot is
later than the sweep's, and for each pair the record of measure-raw point, the record of measure-host
judge, the record of measure-raw condition ahead of each, three instants of CLOCK_MONOTONIC and the
owners' BUSY lines, FILL-BUSY for fills.
The figure of a pair is the cache's over the raw side's. ratio is the geometric mean over the whole
pairs. bound is one-sided at 95 percent by Student's t on the logarithms: the lower one of a rate and
of delivered, the upper one of a latency. A state stands for each bar, 0.90 and 0.95 or 1.10 for a
latency: met where bound holds the bar, missed where the other side's bound is past it, undecided
between, and no verdict where unjudged says why. A bar is met, of a trial where the clock is scripted or an
owner ran a shape that the product did not select. counted_s is the least count of seconds behind a figure.
  <metric>.saturation.rate       payload bytes a second behind the drive's burst: hits of the saturation,
                                 fills of the load, both of steady for mixed. Each side leaves out the
                                 series' burst_s seconds, or for fills the bytes that the ceiling
                                 moves in them. share is the cache's rate over the ceiling's
  <metric>.<load>.delivered      hits and acknowledged fills a second of steady, over the raw requests
  <metric>.<load>.p90, .p99, .large-p99, .hit-p99, .fill-p99
                                 from the submit; a fill's begins at the offer of its whole object.
                                 intended_ratio counts the cache from the intended send. Over several
                                 drives the raw figure is that of the quickest, so a row can read the
                                 cache slower than it is
limit names what bounds the saturation: drive where bound is 0.95 or more; in-flight where the
workload holds fewer requests than the ceiling needed; owner-thread where the busy turns fill nine
tenths of the phase; unstated where an owner printed no such line; else unknown. Paced rows repeat it from the same call. one_queue_bytes_per_s is
the best rate of the ceiling's climb on one queue. On nvme the cache
writes a large object's second piece ahead of its first and the raw side writes in order, so a p99 of
hits can differ by that alone.
A pair is void, by one word: absent, cut, late (a release other than 60 to 61 seconds behind the condition
or a first request over 10 behind it), failed (more than 1 in 1,000 requests of the phase refused or failed), short (a side with under five seconds behind the burst), idle (a drive under half of
an even share), band (the raw side outside 0.85 to 1.15 of the ceiling or of the offered load),
segment-untrusted (a clock that lost a segment in this pair and not in each), or the word by which
measure-host judge refused the cache's side. No verdict stands under ten whole pairs, behind two pairs void
as failed, judge or missing, and where the raw sides' mean is outside 0.97 to 1.05 of the ceiling at
saturation.
A refusal prints one word and the reason, for unlike with both sides' settings:
  unread     a file or member that is absent, not read, of another digest or of no known form
  unlike     sides, ceiling, series or builds of different settings
  ceiling    a ceiling that is unsettled, absent or not of the series' drives
  condition  a condition other than fresh and preconditioned
  count      under ten pairs, or another count than was set ahead of the first run
  order      instants against the stated order, or whole pairs of one order alone
  volatile   fills or mixed on a drive that does not report write through
  doubled    two series of one load and build, or more than two builds
A figure is one line SHARE. Exit 0: the record and every line are written whole, whatever the states.
Exit 1: a refusal, with its record and no line. Exit 2: a usage fault or an entry at --record. Exit 3:
a write failed, and the record may stand.
";

impl Series {
    pub(super) fn build(&self) -> (&str, &str) {
        (&self.commit, &self.executable)
    }

    pub(super) fn words(&self) -> (&'static str, &'static str) {
        let metric = match self.metric {
            Metric::Hit => "hit",
            Metric::Fill => "fill",
            Metric::Mixed => "mixed",
        };
        let load = match self.load {
            Load::Saturation => "saturation",
            Load::Half => "half",
            Load::Ninety => "ninety",
        };
        (metric, load)
    }
}

fn arguments(args: &[OsString]) -> Result<(Vec<PathBuf>, PathBuf), String> {
    let (mut series, mut others) = (Vec::new(), Vec::new());
    let mut words = args.iter();
    while let Some(flag) = words.next() {
        if flag == "--series" {
            let named = words.next().ok_or("--series takes a file")?;
            series.push(PathBuf::from(named));
        } else {
            others.push(flag.clone());
            others.extend(words.next().cloned());
        }
    }
    let [record] = input::flags(&others, ["--record"])?;
    let record = PathBuf::from(record.ok_or("--record is missing")?);
    if series.is_empty() {
        return Err("--series is missing".to_owned());
    }
    match record.symlink_metadata() {
        Ok(_) => Err(format!("{record:?}: an entry stands at --record")),
        Err(_) => Ok((series, record)),
    }
}

fn read(paths: &[PathBuf]) -> Result<Vec<Series>, Refusal> {
    let mut held: Vec<Series> = Vec::new();
    for path in paths {
        let series = Series::read(path).map_err(|why| refusal("unread", why))?;
        let builds = held.iter().map(Series::build);
        let builds = builds.chain([series.build()]);
        let builds = builds.collect::<std::collections::BTreeSet<_>>().len();
        let twice =
            |other: &&Series| (other.build(), other.words()) == (series.build(), series.words());
        if let Some(other) = held.iter().find(twice) {
            let why = format!("{} is of the load and build of {}", series.name, other.name);
            return Err(refusal("doubled", why));
        }
        if builds > BUILDS_MOST {
            let why = format!("{} is of a third build", series.name);
            return Err(refusal("doubled", why));
        }
        held.push(series);
    }
    Ok(held)
}

pub(super) fn judged(paths: &[PathBuf]) -> Result<(Vec<Judged>, Vec<String>), Refusal> {
    let mut held: Vec<Judged> = Vec::new();
    for series in read(paths)? {
        let judged = series.judged()?;
        if let Some(first) = held.first() {
            let own = ["boot", "rung", BURST];
            let one = first.ceiling.settings.without(&own);
            one.alike(&judged.ceiling.settings)?;
        }
        held.push(judged);
    }
    let rows = rows::of(&held)?;
    Ok((held, rows))
}

pub(in super::super) fn run(args: &[OsString]) -> u8 {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let (paths, record) = match input::admit(os, arch, args, arguments) {
        Ok(asked) => asked,
        Err(why) => {
            said(&format!("{why}\n{USAGE}"));
            return 2;
        }
    };
    let judged = judged(&paths);
    if let Err(refusal) = &judged {
        said(&format!("{}: {}", refusal.word, refusal.why));
    }
    let held = judged.as_ref().ok();
    let refused = judged.as_ref().err().map(|refusal| {
        members([
            ("word", quoted(refusal.word)),
            ("reason", quoted(&refusal.why)),
        ])
    });
    let series = held.into_iter().flat_map(|(series, _)| series);
    let rows = held.into_iter().flat_map(|(_, rows)| rows.iter().cloned());
    let text = members([
        ("form", "1".to_owned()),
        ("word", quoted("share")),
        ("series", listed(series.map(rows::series))),
        ("rows", listed(rows.clone())),
        ("exit", u8::from(judged.is_err()).to_string()),
        ("refusal", or_null(refused)),
    ]);
    let lines: String = rows.map(|row| format!("SHARE {row}\n")).collect();
    let written = published(&record, &format!("{text}\n")).and_then(|()| {
        let written = emit(io::stdout().as_fd(), &lines);
        written.map_err(|error| format!("the lines are not written whole: {error}"))
    });
    match written {
        Ok(()) => u8::from(judged.is_err()),
        Err(why) => {
            said(&why);
            3
        }
    }
}
