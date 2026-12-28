use std::ffi::OsString;
use std::path::PathBuf;

use super::super::command::said;
use super::super::record::or_null;
use super::super::unit::{Refusal, listed, refusal};
use super::pairs::Judged;
use super::rows::{self, members};
use super::series::Series;
use super::settings::{BURST, SPREAD};
use crate::measure::input;
use crate::measure::tape::quoted;
use crate::text::escaped;
use crate::tools::measure_pair::published;

const BUILDS_MOST: usize = 2;

const USAGE: &str = "\
usage: measure-host share --series FILE [--series FILE]... --record FILE
share reads series of raw and cache runs in pairs on the same drives and refuses sides that do not
compare. FILE is one JSON object of form 1 for one metric (hit, fill or mixed), one load (saturation, half
or ninety) and one build. A call takes the three loads of one build, and those of a second build beside
them. A series names each record by a file under its own directory and that file's SHA-256: the sweeps of
measure-raw that give the ceiling, a raw point over all drives where there are several or the boot is later
than the sweep's, and for each pair the record of measure-raw point, the record of measure-host judge and the
record of measure-raw condition ahead of each. This command judges the ceiling and prints no share.
A refusal prints one word and the reason, for unlike with both sides' settings:
  unread     a file or member that is absent, not read, of another digest or of no known form
  unlike     sides, ceiling, series or builds of different settings, or two metrics in one call
  ceiling    a ceiling that is unsettled, absent or not of the series' drives, a sweep alone whose held rung
             began inside the series' burst_s, or a point that was paced, too short or left a drive idle
  condition  a condition other than fresh and preconditioned
  count      under ten pairs, or another count than was set ahead of the first run
  order      instants against the order that the series states
  volatile   fills or mixed on a drive that does not report write through
  doubled    two series of one load and build, more than two builds, or one record named by two sides
A side that its own record says was cut is compared with none. --record writes one JSON object to FILE, a
new file, also at exit 1. Exit 0: no refusal holds. Exit 1: a refusal. Exit 2: a usage fault or an entry at
--record. Exit 3: a write failed, and the record may stand.
";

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
        if let Some(first) = held.iter().find(|first| first.metric != series.metric) {
            let names = [first.name.as_str(), series.name.as_str()];
            let [(one, _), (other, _)] = [first.words(), series.words()];
            let why = format!("a call holds one metric, and they are of {one} and {other}");
            return Err(refusal("unlike", why).within(&names.join(" and ")));
        }
        held.push(series);
    }
    Ok(held)
}

fn judged(paths: &[PathBuf]) -> Result<Vec<Judged>, Refusal> {
    let mut held: Vec<Judged> = Vec::new();
    for series in read(paths)? {
        let name = series.name.clone();
        let judged = series.judged().map_err(|refusal| refusal.within(&name))?;
        if let Some(first) = held.first() {
            let own = ["boot", "rung", SPREAD, BURST];
            let one = first.ceiling.settings.without(&own);
            let alike = one.alike(&judged.ceiling.settings);
            alike
                .map_err(|refusal| refusal.within(&format!("{} and {name}", first.series.name)))?;
        }
        held.push(judged);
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
    let judged = judged(&paths);
    if let Err(refusal) = &judged {
        said(&escaped(&format!("{}: {}", refusal.word, refusal.why)));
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
