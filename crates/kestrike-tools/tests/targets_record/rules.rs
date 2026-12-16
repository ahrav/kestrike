//! `judged` parses the four files of a [`Record`] and returns a [`Tally`] when all checks pass, or
//! the first [`Fault`]. It checks each run's `host` against the cell's facts. The verdict rows of
//! each head name every target once in the targets file's order. For each run, a target cites
//! its ID or `counted` returns its ID for a verdict row. The last check requires the runs file's
//! row count and SHA-256 to equal the pair `files::stated` returns for the cell file.

use std::collections::HashSet;

use kestrike_tools::measure::sha256;
use kestrike_tools::red_green::tree::blob_id;
use sha1::Sha1;

use super::exact::Exact;
use super::files::{self, CELL, Fault, RUNS, Run, TARGETS, Target, VERDICTS, Verdict, form};

pub(super) const RULES: &str = "verification/measurement/targets/value-rules.md";
const START: &str = "a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3";

pub(super) struct Record<'r> {
    pub(super) targets: &'r [u8],
    pub(super) runs: &'r str,
    pub(super) cell: &'r str,
    pub(super) verdicts: &'r str,
    pub(super) rules: &'r str,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Tally {
    pub(super) targets: usize,
    pub(super) run_pointers: usize,
    pub(super) file_pointers: usize,
    pub(super) runs: usize,
    pub(super) host_members: usize,
    pub(super) verdict_rows: usize,
}

pub(super) fn judged(record: &Record<'_>) -> Result<Tally, Fault> {
    let targets = files::targets(record.targets)?;
    let runs = files::runs(record.runs)?;
    let facts = files::cell(record.cell)?;
    let verdicts = files::verdicts(record.verdicts)?;
    let (count, digest) = files::stated(record.cell)?;
    if !record
        .rules
        .contains(&format!("- Start commit: `{START}`."))
    {
        return Err(form(TARGETS, format!("{RULES} names another start commit")));
    }
    let mut tally = Tally {
        targets: targets.len(),
        runs: runs.len(),
        host_members: hosts(&runs, &facts)?,
        verdict_rows: verdicts.len(),
        ..Tally::default()
    };
    let mut read: HashSet<&str> = HashSet::new();
    for target in &targets {
        sealed(target, &runs, record.rules)?;
        read.extend(target.cited.iter().map(String::as_str));
        tally.run_pointers += target.cited.len();
        tally.file_pointers += target.files.len();
    }
    for verdict in &verdicts {
        read.extend(counted(verdict, &targets, &runs)?);
    }
    let ids: Vec<&str> = targets.iter().map(|target| target.id.as_str()).collect();
    let mut heads: Vec<&str> = Vec::new();
    for verdict in &verdicts {
        if heads.contains(&verdict.head.as_str()) {
            continue;
        }
        heads.push(&verdict.head);
        let rows = verdicts.iter().filter(|row| row.head == verdict.head);
        if rows.map(|row| row.target.as_str()).ne(ids.iter().copied()) {
            let reason = format!("the rows at {} are no one row a target", verdict.head);
            return Err(form(VERDICTS, reason));
        }
    }
    if let Some(run) = runs.iter().find(|run| !read.contains(run.id.as_str())) {
        let reason = format!("no target and no verdict reads {}", run.id);
        return Err(form(RUNS, reason));
    }
    let differs = |figure, written: String, computed: String| Fault::Differs {
        row: RUNS.to_owned(),
        figure,
        written,
        computed,
    };
    if count != runs.len() {
        return Err(differs("rows", count.to_string(), runs.len().to_string()));
    }
    let computed = sha256::hex(record.runs.as_bytes());
    if digest != computed {
        return Err(differs("sha256", digest, computed));
    }
    Ok(tally)
}

fn hosts(runs: &[Run], facts: &[(String, String)]) -> Result<usize, Fault> {
    let mut compared = 0usize;
    for run in runs {
        let stated = |member: &str| facts.iter().any(|(name, _)| name == member);
        if let Some((member, _)) = run.host.iter().find(|(member, _)| !stated(member)) {
            let reason = format!("the table states no host.{member} of {}", run.id);
            return Err(form(CELL, reason));
        }
        for (member, written) in facts {
            let Some((_, recorded)) = run.host.iter().find(|(name, _)| name == member) else {
                return Err(form(RUNS, format!("{} holds no host.{member}", run.id)));
            };
            if recorded != written {
                return Err(Fault::Cell {
                    run: run.id.clone(),
                    member: member.clone(),
                    written: written.clone(),
                    recorded: recorded.clone(),
                });
            }
            compared += 1;
        }
    }
    Ok(compared)
}

fn sealed(target: &Target, runs: &[Run], rules: &str) -> Result<(), Fault> {
    let unresolved = |pointer: &str| Fault::Unresolved {
        by: target.id.clone(),
        pointer: pointer.to_owned(),
    };
    let refused = |reason: String| form(TARGETS, format!("{}: {reason}", target.id));
    for [path, anchor, blob] in &target.files {
        let heading = format!("## {anchor}");
        let resolved = path == RULES
            && rules.lines().any(|line| line == heading)
            && *blob == blob_id::<Sha1>(rules.as_bytes());
        if !resolved {
            return Err(unresolved(path));
        }
    }
    let (mut baseline, mut noise, mut builds) = (Vec::new(), Vec::new(), Vec::new());
    for id in &target.cited {
        let run = runs.iter().find(|run| run.id == *id);
        let run = run.ok_or_else(|| unresolved(id))?;
        if run.commit != START {
            return Err(refused(format!(
                "{id} ran another commit than the start commit"
            )));
        }
        let value = run.value(&target.id)?;
        match run.class.as_str() {
            "baseline" => baseline.push(value),
            "noise" => {
                noise.push(value);
                builds.push((
                    id.rsplit('-').next().and_then(|slot| slot.get(..1)),
                    &run.binary,
                ));
            }
            class => return Err(refused(format!("{id} is a run of class {class}"))),
        }
    }
    let letters: HashSet<_> = builds.iter().map(|(letter, _)| letter).collect();
    let binaries: HashSet<_> = builds.iter().map(|(_, binary)| binary).collect();
    let pairs: HashSet<_> = builds.iter().collect();
    let half = |binary: &&&String| {
        builds.iter().filter(|(_, held)| held == *binary).count() * 2 == builds.len()
    };
    if [letters.len(), binaries.len(), pairs.len()] != [2; 3] || !binaries.iter().all(half) {
        return Err(refused(
            "the noise runs are no two builds of equal counts".to_owned(),
        ));
    }
    let (floor, value) = figures(target, &baseline, &noise).map_err(refused)?;
    let differs = |figure, written: Exact, computed: Exact| Fault::Differs {
        row: target.id.clone(),
        figure,
        written: written.text(),
        computed: computed.text(),
    };
    if floor != target.floor {
        return Err(differs("noise_floor", target.floor, floor));
    }
    if value != target.value {
        return Err(differs("value", target.value, value));
    }
    Ok(())
}

/// `figures` returns a row's noise floor and value. The floor is the largest distance of a noise
/// value from the noise median, at least a half for a row whose unit is `requests`, rounded up to
/// three significant digits. The value is the baseline median plus twice the floor for a `below`
/// row, or less twice the floor for an `above` row, rounded to four significant digits. The
/// first ten noise values determine the required count. If their median is nonzero, `figures`
/// requires exactly twenty values when ten times their largest distance from the median exceeds
/// the median. If their median is zero, `figures` requires exactly twenty when that distance
/// exceeds `least`. Otherwise, `figures` requires exactly ten.
fn figures(target: &Target, baseline: &[Exact], noise: &[Exact]) -> Result<(Exact, Exact), String> {
    let range = || "a figure leaves the range of the decimals".to_owned();
    if baseline.len() != target.runs {
        return Err(format!("{} baseline runs are cited", baseline.len()));
    }
    let spread = |values: &[Exact]| {
        let middle = Exact::median(values)?;
        let mut farthest = Exact::ZERO;
        for value in values {
            farthest = farthest.max(value.distance(middle)?);
        }
        Some((middle, farthest))
    };
    let least = match target.unit.as_str() {
        "requests" => Exact::HALF,
        _ => Exact::ZERO,
    };
    let first = noise
        .get(..10)
        .ok_or("fewer than ten noise runs are cited")?;
    let (middle, farthest) = spread(first).ok_or_else(range)?;
    let wide = match middle == Exact::ZERO {
        true => farthest > least,
        false => farthest.times(10).ok_or_else(range)? > middle,
    };
    let farthest = match (wide, noise.len()) {
        (false, 10) => farthest,
        (true, 20) => spread(noise).ok_or_else(range)?.1,
        (_, cited) => return Err(format!("{cited} noise runs are cited, wide {wide}")),
    };
    let floor = farthest.max(least).digits(3, true).ok_or_else(range)?;
    let base = Exact::median(baseline).ok_or_else(range)?;
    let twice = floor.times(2).ok_or_else(range)?;
    let raw = match target.below {
        true => base.plus(twice),
        false => base.less(twice),
    };
    let value = raw.and_then(|raw| raw.digits(4, false)).ok_or_else(range)?;
    Ok((floor, value))
}

fn counted<'r>(
    verdict: &Verdict,
    targets: &[Target],
    runs: &'r [Run],
) -> Result<Vec<&'r str>, Fault> {
    let row = format!("{} at {}", verdict.target, verdict.head);
    let refused = |reason: &str| form(VERDICTS, format!("{row}: {reason}"));
    let target = targets.iter().find(|target| target.id == verdict.target);
    let target = target.ok_or_else(|| refused("the targets file holds no such row"))?;
    if let Some(run) = verdict
        .runs
        .iter()
        .find(|id| !runs.iter().any(|run| run.id == **id))
    {
        return Err(Fault::Unresolved {
            by: row.clone(),
            pointer: run.clone(),
        });
    }
    let differs = |figure, written: String, computed: String| Fault::Differs {
        row: row.clone(),
        figure,
        written,
        computed,
    };
    let texts = |values: &[Exact]| {
        let texts: Vec<String> = values.iter().map(|value| value.text()).collect();
        texts.join(" ")
    };
    let at_head = |run: &&Run| run.class == "candidate" && run.commit.starts_with(&verdict.head);
    let counted: Vec<&Run> = runs.iter().filter(at_head).collect();
    if counted.len() != target.runs {
        return Err(refused(
            "the head's candidate runs are another count than the row takes",
        ));
    }
    let ids: Vec<&str> = counted.iter().map(|run| run.id.as_str()).collect();
    if verdict.runs != ids {
        return Err(differs("runs", verdict.runs.join(" "), ids.join(" ")));
    }
    let values = counted.iter().map(|run| run.value(&target.id));
    let values = values.collect::<Result<Vec<Exact>, Fault>>()?;
    if verdict.values != values {
        return Err(differs("values", texts(&verdict.values), texts(&values)));
    }
    let bound = match target.below {
        true => target.value.less(target.floor),
        false => target.value.plus(target.floor),
    };
    let (Some(median), Some(bound)) = (Exact::median(&values), bound) else {
        return Err(refused("a figure leaves the range of the decimals"));
    };
    if verdict.median != median {
        return Err(differs("median", verdict.median.text(), median.text()));
    }
    let side = if target.below { "under" } else { "over" };
    let line = format!("at or {side} {}", bound.text());
    if verdict.line != line {
        return Err(differs("met line", verdict.line.clone(), line));
    }
    let met = match target.below {
        true => median <= bound,
        false => median >= bound,
    };
    let state = if met { "met" } else { "missed" };
    if verdict.state != state {
        return Err(differs("state", verdict.state.clone(), state.to_owned()));
    }
    Ok(ids)
}
