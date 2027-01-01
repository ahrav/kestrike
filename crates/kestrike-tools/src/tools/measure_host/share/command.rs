use std::ffi::OsString;
use std::io;
use std::os::fd::AsFd;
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
use crate::stream::emit;
use crate::text::escaped;
use crate::tools::measure_pair::published;

const BUILDS_MOST: usize = 2;

const USAGE: &str = "\
usage: measure-host share --series FILE [--series FILE]... --record FILE
share reads series of raw and cache runs in pairs on the same drives and prints the ratio of the cache to
the raw side with its 95 percent bound, and the cache's share of the drives' ceiling, which has none. FILE
is one JSON object of form 1 for one metric (hit, fill or mixed), one load (saturation, half or ninety) and
one build. A call takes the three loads of one build, and those of a second build beside them: each row then
holds both, the first named ahead. A series names each record by a file under its own directory and that
file's SHA-256: the sweeps of measure-raw that give the ceiling, a raw point over all drives where there are
several or the boot is later than the sweep's, and for each pair the record of measure-raw point, the record
of measure-host judge, the record of measure-raw condition ahead of each, three instants of CLOCK_MONOTONIC
and the owners' BUSY lines, or FILL-BUSY for fills, which the measuring cell prints with made_ns.
The figure of a pair is the cache's over the raw side's. ratio is the geometric mean over the whole
pairs. bound is one-sided at 95 percent by Student's t on the logarithms: the lower one of a rate and
of delivered, the upper one of a latency. A state stands for each bar, 0.90 and 0.95 or 1.10 for a
latency: met where bound holds the bar, missed where the other side's bound is past it, undecided
between, and no verdict where unjudged says why. A bar is met, of a trial where the clock is scripted or an
owner ran a shape that the product did not select. counted_s is the least count of seconds behind a figure.
  <metric>.saturation.rate       payload bytes a second behind the drive's burst: hits of the saturation,
                                 fills of the load, both of steady for mixed. Each side leaves out the
                                 series' burst_s seconds, or for fills the bytes that the ceiling
                                 moves in them, each drive its own part of these. share is the cache's
                                 rate over the ceiling's
  <metric>.<load>.delivered      the part of its offered rate that the cache served of steady, by hits and
                                 acknowledged fills, over the part that the raw side served of its own
  <metric>.<load>.p90, .p99, .large-p99, .hit-p99, .fill-p99
                                 from the submit; a fill's begins at the offer of its whole object.
                                 intended_ratio counts the cache from the intended send and has no bound:
                                 met does not cover the time that a request waited behind its schedule.
                                 A latency reads no verdict over a ceiling of the kernel's road, whose own
                                 time stands in the raw side's figure (kernel road), and where the bound
                                 of delivered is under 0.95 (load not served): its figures stay printed.
                                 Over several drives met is read against the quickest drive's raw figure
                                 and missed against the slowest's
limit names what bounds the saturation: drive where bound is 0.95 or more; in-flight where the workload holds
fewer requests than the ceiling needed, or for fills where the owners' records state fewer fills in flight;
owner-thread where the busy turns fill nine tenths of the phase and its burst, for fills less made_ns, the
time in which the harness made them; unstated where an owner printed no such line, a fill's line states no
made_ns or no record states the fills' count in flight, which is 1 to 1024; else unknown, as it reads with no sign looked at where the call
holds no judged saturation of the build. A mix never reads owner-thread. Paced rows repeat it from the same call.
one_queue_bytes_per_s is the best rate of the slowest drive's climb on one queue. On nvme the cache writes a
large object's second piece ahead of its first and the raw side writes in order, so a p99 of hits can differ
by that alone.
A series of the condition full is of the metric mixed, on a volume that its owner filled and evicts from. Its
workload file ends with the composition member of measure-composed, its drive's condition is preconditioned,
and each cache side names under full, beside the host's record, one record of measure-composed record for
each owner, or null for an owner that left none, which voids the pair as absent. That record names the side:
its drive by serial and namespace, boot, commit and executable, shape, span, seed and workload digest, with
the words of its clock and journal. A record that lacks one of them, or that states another than the host's
record of the side, is refused, and so is a seed that the workload file does not list. The series names under
left the raw point over the span as the cache left it, read once behind the first cache side that ran whole
and ahead of the next side's condition, with that pair's number, or null. Each row then holds left: the count
of whole cache sides, their ratio to that one point and its bound from ten sides on. left closes no state.
The series' entry states left, the least and the most payload rate of the raw sides in order, and pressure.
Where the most of those raw sides gives more than 1.03 of the least the state is not repeatable: no verdict,
with both rates. A series whose cache sides ran with another journal than open or another clock than
segment reads characterization, one whose every side reads segment-untrusted among them: its rows print
their figures and both words, and give no verdict. Of a full side's phase the record counts requests, refused by cause and failed. The refusals by
pressure, which are the causes that a phase of fills may count, void nothing, and a latency row reads missed,
by pressure where they pass 1 in 1,000 of the requests of one whole cache side. The other refused and the
failed requests void the side past 1 in 1,000. The two counts are held apart, each to its own share.
A pair is void, by one word: absent, cut, late (a release other than 60 to 61 seconds behind the condition or
a first request over 10 behind it), failed (more than 1 in 1,000 requests of the phase refused or failed),
short (a side with under five seconds behind the burst, the cache's own fault where the raw side ran whole), idle (a drive under half of an even
share, a phase that counts nothing, or a host whose steady had no get due while each owner was offered load), band
(the raw side outside 0.85 to 1.15 of the ceiling or of the offered load), segment-untrusted (a clock that
lost a segment in this pair, beside a whole side of the clock segment or scripted), evicted-nothing (on a
full volume, an owner whose record counts no eviction in any phase), or the word by which
measure-host judge refused the cache's
side. No verdict stands under ten whole pairs, behind two pairs in which the cache's own side was at fault,
as cache says of each void in the record, where a pair holds no request of the figure, and where the raw
sides' mean is outside 0.97 to 1.05 of the ceiling at saturation.
A refusal prints one word and the reason, for unlike with both sides' settings:
  unread     a file or member that is absent, not read, of another digest or of no known form, or a cache side
             whose settled bytes, rate, begin or burst its other members do not give
  unlike     sides, ceiling, series or builds of different settings, two metrics in one call, or a raw side
             of half or ninety that left out a burst of its own, by its settled or its load_ahead_s
  ceiling    a ceiling that is unsettled, absent or not of the series' drives, a sweep alone whose held rung
             states a load_ahead_s under the series' burst_s, a count that takes in the rung's own
             warm-up, or a point that was paced, late, too short or left a drive idle
  condition  a condition other than fresh, preconditioned and full, or full beside another metric than mixed
  count      under ten pairs, or another count than was set ahead of the first run
  order      instants against the stated order, ten or more whole pairs of one order alone, or a left point
             that stands elsewhere than behind the first whole cache side and ahead of the next condition
  volatile   fills or mixed on a drive that does not report write through
  doubled    two series of one load and build, more than two builds, or one record named by two sides
A figure is one line SHARE. Exit 0: the record and every line are written whole, whatever the states; with
standard output closed the command writes the record, prints no line and exits 0.
Exit 1: a refusal, with its record and no line. Exit 2: a usage fault or an entry at --record. Exit 3:
a write failed, and the record may stand.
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

pub(super) fn judged(paths: &[PathBuf]) -> Result<(Vec<Judged>, Vec<String>), Refusal> {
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
    let rows = rows::of(&held)?;
    Ok((held, rows))
}

pub(in super::super) fn run(args: &[OsString]) -> u8 {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let (paths, record) = match input::admit(os, arch, args, arguments) {
        Ok(asked) => asked,
        Err(why) => return said(&format!("{why}\n{USAGE}"), 2),
    };
    let judged = judged(&paths);
    if let Err(refusal) = &judged {
        said(&escaped(&format!("{}: {}", refusal.word, refusal.why)), 1);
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
        Err(why) => said(&why, 3),
    }
}
