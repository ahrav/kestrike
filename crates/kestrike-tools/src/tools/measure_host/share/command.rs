use std::ffi::OsString;
use std::path::PathBuf;

use super::super::command::said;
use super::super::record::or_null;
use super::super::unit::{Refusal, listed, refusal};
use super::rows::{self, members};
use super::series::{Load, Metric, Series};
use crate::measure::input;
use crate::measure::tape::quoted;
use crate::tools::measure_pair::published;

const BUILDS_MOST: usize = 2;

const USAGE: &str = "\
usage: measure-host share --series FILE [--series FILE]... --record FILE
share reads series of raw and cache runs in pairs on the same drives and refuses sides that do not
compare. FILE is one JSON object of form 1 for one metric (hit, fill or mixed), one load (saturation, half
or ninety) and one build. A call takes the three loads of one build, and those of a second build beside
them. A series names each record by a file under its own directory and that file's SHA-256: for each pair
the record of measure-raw point, the record of measure-host judge and the record of measure-raw condition
ahead of each. This command judges no ceiling and prints no share.
A refusal prints one word and the reason, for unlike with both sides' settings:
  unread     a file or member that is absent, not read, of another digest or of no known form
  unlike     two sides of a pair, a side and its condition or series, or two cache sides of different settings
  condition  a condition other than fresh and preconditioned
  count      under ten pairs, or another count than was set ahead of the first run
  order      instants against the order that the series states
  doubled    two series of one load and build, more than two builds, or one record named by two sides
A side that its own record says was cut is compared with none. --record writes one JSON object to FILE, a
new file, also at exit 1. Exit 0: no refusal holds. Exit 1: a refusal. Exit 2: a usage fault or an entry at
--record. Exit 3: a write failed, and the record may stand.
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

pub(in super::super) fn run(args: &[OsString]) -> u8 {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let (paths, record) = match input::admit(os, arch, args, arguments) {
        Ok(asked) => asked,
        Err(why) => {
            said(&format!("{why}\n{USAGE}"));
            return 2;
        }
    };
    let judged = read(&paths).and_then(|held| {
        let judged = held.into_iter().map(Series::judged);
        judged.collect::<Result<Vec<_>, _>>()
    });
    if let Err(refusal) = &judged {
        said(&format!("{}: {}", refusal.word, refusal.why));
    }
    let refused = judged.as_ref().err().map(|refusal| {
        members([
            ("word", quoted(refusal.word)),
            ("reason", quoted(&refusal.why)),
        ])
    });
    let series = judged.as_ref().map_or(&[][..], Vec::as_slice);
    let text = members([
        ("form", "1".to_owned()),
        ("word", quoted("share")),
        ("series", listed(series.iter().map(rows::series))),
        ("exit", u8::from(judged.is_err()).to_string()),
        ("refusal", or_null(refused)),
    ]);
    let written = published(&record, &format!("{text}\n"));
    match written {
        Ok(()) => u8::from(judged.is_err()),
        Err(why) => {
            said(&why);
            3
        }
    }
}
