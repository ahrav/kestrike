//! [`judged`] reads the record of one exercise of several owners and answers `pass`, `fail` or `no evidence`.
//!
//! The JSON Lines record contains a `start` line per process, an `act` line per completed act, and a `kill` line
//! ahead of each kill. If the record lacks evidence for a criterion, that criterion reads `no evidence`, and the
//! verdict does too unless another criterion fails.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::json::{self, Field, parse};
use super::super::cell::measure::regular;
use super::super::cell::said;
use super::acts::{BOOTS, Kind, OF_A_KIND, SPAN_US};
use super::pairs::{Share, log_ratio};

pub(crate) const WORD: &str = "siblings-acts";
pub(crate) const RECORD: &str = "KESTRIKE_SIBLINGS_ACTS";
pub(crate) const USAGE: &str = "siblings-acts: KESTRIKE_SIBLINGS_ACTS names the record of one exercise of several owners, a text \
     of JSON lines: a start line for each process, an act line for each act that ended and a kill line ahead of \
     each kill; the exit is 0 for pass, 1 for fail, 3 for no evidence and 2 for a record that is no record";
pub(crate) const FORM: u64 = 1;
pub(crate) const TAIL: f64 = 1.10;
pub(crate) const HITS_LEAST: u64 = 100;
const MOST: u64 = 1 << 53;
pub(crate) const NAMES: [&str; 7] = ["acts", "bytes", "window", "tail", "again", "ends", "reopen"];
const ACTS: usize = 0;
const BYTES: usize = 1;
const WINDOW: usize = 2;
const TAILS: usize = 3;
const AGAIN: usize = 4;
const ENDS: usize = 5;
const REOPEN: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    Pass,
    Unshown(String),
    Fail(String),
}

struct Criteria([Found; 7]);

impl Criteria {
    fn fail(&mut self, at: usize, why: String) {
        if !matches!(self.0[at], Found::Fail(_)) {
            self.0[at] = Found::Fail(why);
        }
    }

    fn unshown(&mut self, at: usize, why: String) {
        if self.0[at] == Found::Pass {
            self.0[at] = Found::Unshown(why);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Open {
    First,
    Warm,
    Cold,
}

const OPENS: [(&str, Open); 3] = [
    ("first", Open::First),
    ("warm", Open::Warm),
    ("cold", Open::Cold),
];

#[derive(Debug, Clone, Copy)]
struct Opened {
    tenure: u64,
    open: Open,
    records: u64,
    compared: u64,
    wrong: u64,
    first_hit_us: Option<u64>,
}

pub(crate) struct Start {
    pub(crate) run: String,
    pub(crate) boot: String,
    pub(crate) process: u64,
    by_unit: bool,
    pace: u64,
    of_rate: u64,
    free: u64,
    an_end_keeps: u64,
    pub(crate) carried: u64,
    opened: Vec<Opened>,
}

#[derive(Debug, Clone, Copy)]
struct Span {
    span_us: u64,
    hits: u64,
    p99_us: Option<u64>,
    compared: u64,
    wrong: u64,
}

pub(crate) struct Played {
    pub(crate) kind: Kind,
    owner: usize,
    tenure: u64,
    hits: u64,
    last_hit_us: Option<u64>,
    window_end_us: Option<u64>,
    ahead: Span,
    behind: Span,
    again: Option<Opened>,
}

pub(crate) enum Line {
    Start(Start),
    Act(Played),
    Kill,
}

fn count(field: &Field<'_>) -> Result<u64, String> {
    field.integer(0, MOST)
}

fn instant(field: Option<Field<'_>>) -> Result<Option<u64>, String> {
    field.map(|field| count(&field)).transpose()
}

fn named<T: Copy, const N: usize>(field: &Field<'_>, words: [(&str, T); N]) -> Result<T, String> {
    let word = field.text()?;
    let found = words.iter().find(|(known, _)| *known == word);
    let unknown = || field.refuse("is no word of the record");
    found.map(|&(_, value)| value).ok_or_else(unknown)
}

fn filled(field: &Field<'_>) -> Result<String, String> {
    match field.text()? {
        "" => Err(field.refuse("is empty")),
        text => Ok(text.to_owned()),
    }
}

fn opened(field: &Field<'_>) -> Result<Opened, String> {
    let keys = ["tenure", "open", "records", "compared", "wrong"];
    let ([tenure, open, records, compared, wrong], [first]) =
        field.members_with(keys, ["first_hit_us"])?;
    Ok(Opened {
        tenure: tenure.integer(1, MOST)?,
        open: named(&open, OPENS)?,
        records: count(&records)?,
        compared: count(&compared)?,
        wrong: count(&wrong)?,
        first_hit_us: instant(first)?,
    })
}

fn span(field: &Field<'_>) -> Result<Span, String> {
    let keys = ["span_us", "hits", "compared", "wrong"];
    let ([span_us, hits, compared, wrong], [p99]) = field.members_with(keys, ["p99_us"])?;
    Ok(Span {
        span_us: count(&span_us)?,
        hits: count(&hits)?,
        p99_us: instant(p99)?,
        compared: count(&compared)?,
        wrong: count(&wrong)?,
    })
}

fn start(field: &Field<'_>) -> Result<Start, String> {
    let [
        _,
        form,
        run,
        boot,
        process,
        commit,
        binary,
        serial,
        by,
        owners,
        pace,
        pages,
        opens,
    ] = field.members([
        "line",
        "form",
        "run",
        "boot",
        "process",
        "commit",
        "binary_sha256",
        "serial",
        "started_by",
        "owners",
        "pace",
        "hugepages",
        "opened",
    ])?;
    form.integer(FORM, FORM)?;
    for stated in [&commit, &binary, &serial] {
        filled(stated)?;
    }
    let owners = owners.integer(2, super::count::MOST as u64)?;
    let [an_owner, of_rate] = pace.members(["an_owner", "of_rate"])?;
    let [total, free, keeps, carried] =
        pages.members(["total", "free", "an_end_keeps", "ends_carried"])?;
    count(&total)?;
    let opened: Result<Vec<Opened>, String> = opens.items()?.iter().map(opened).collect();
    let opened = opened?;
    if opened.len() as u64 != owners {
        return Err(opens.refuse("holds another count of opens than the line has owners"));
    }
    Ok(Start {
        run: filled(&run)?,
        boot: filled(&boot)?,
        process: process.integer(1, MOST)?,
        by_unit: named(&by, [("unit", true), ("hand", false)])?,
        pace: an_owner.integer(1, MOST)?,
        of_rate: of_rate.integer(1, MOST)?,
        free: count(&free)?,
        an_end_keeps: count(&keeps)?,
        carried: count(&carried)?,
        opened,
    })
}

fn act(field: &Field<'_>) -> Result<(String, u64, Played), String> {
    let keys = [
        "line", "boot", "process", "kind", "owner", "at_us", "stopped", "serving",
    ];
    let ([_, boot, process, kind, owner, at, stopped, serving], [cut, again]) =
        field.members_with(keys, ["cut", "again"])?;
    let kind = named(&kind, Kind::ALL.map(|kind| (kind.word(), kind)))?;
    count(&at)?;
    match (kind, &cut) {
        (Kind::End, Some(cut)) => _ = cut.integer(1, MOST)?,
        (Kind::End, None) => return Err(field.refuse("is an end with no cut")),
        (_, Some(cut)) => return Err(cut.refuse("stands on an act that is no end")),
        (_, None) => {}
    }
    let ([tenure, hits], [last, end]) =
        stopped.members_with(["tenure", "hits"], ["last_hit_us", "window_end_us"])?;
    let [beside, ahead, behind] = serving.members(["owner", "ahead", "behind"])?;
    let most = super::count::MOST as u64 - 1;
    let owner = owner.integer(0, most)? as usize;
    if beside.integer(0, most)? as usize == owner {
        return Err(beside.refuse("is the acted owner"));
    }
    let played = Played {
        kind,
        owner,
        tenure: tenure.integer(1, MOST)?,
        hits: count(&hits)?,
        last_hit_us: instant(last)?,
        window_end_us: instant(end)?,
        ahead: span(&ahead)?,
        behind: span(&behind)?,
        again: again.as_ref().map(opened).transpose()?,
    };
    Ok((filled(&boot)?, process.integer(1, MOST)?, played))
}

fn kill(field: &Field<'_>) -> Result<(String, u64), String> {
    let [_, boot, process, at] = field.members(["line", "boot", "process", "at_us"])?;
    count(&at)?;
    Ok((filled(&boot)?, process.integer(1, MOST)?))
}

fn word(value: &json::Value) -> Option<&str> {
    let json::Value::Object(members) = value else {
        return None;
    };
    members.iter().find_map(|(key, value)| match value {
        json::Value::Text(word) if key == "line" => Some(word.as_str()),
        _ => None,
    })
}

pub(crate) fn lines(bytes: &[u8]) -> Result<Vec<Line>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "the record is no UTF-8 text".to_owned())?;
    if !text.is_empty() && !text.ends_with('\n') {
        return Err("the record's last line has no end".to_owned());
    }
    let mut lines = Vec::new();
    let mut last: Option<(String, String, u64, bool)> = None;
    for (at, line) in text.lines().enumerate() {
        let refused = |why: String| format!("line {}: {why}", at + 1);
        let value = parse(line.as_bytes()).map_err(refused)?;
        let field = Field::root(&value);
        let of = |boot: String, process: u64| match &last {
            Some((_, of, at, _)) if *of == boot && *at == process => Ok(()),
            Some(_) => Err(refused(
                "is of another process than the last start".to_owned(),
            )),
            None => Err(refused("stands ahead of the first start".to_owned())),
        };
        match word(&value) {
            Some("start") => {
                let start = start(&field).map_err(refused)?;
                if let Some((run, _, process, _)) = &last {
                    if *run != start.run {
                        return Err(refused("is of another run".to_owned()));
                    }
                    if start.process != process + 1 {
                        let why = format!("process {} follows process {process}", start.process);
                        return Err(refused(why));
                    }
                }
                last = Some((start.run.clone(), start.boot.clone(), start.process, false));
                lines.push(Line::Start(start));
            }
            Some("act") => {
                let (boot, process, played) = act(&field).map_err(refused)?;
                of(boot, process)?;
                lines.push(Line::Act(played));
            }
            Some("kill") => {
                let (boot, process) = kill(&field).map_err(refused)?;
                of(boot, process)?;
                let killed = last
                    .as_mut()
                    .map(|last| std::mem::replace(&mut last.3, true));
                if killed == Some(true) {
                    return Err(refused("is the process's second kill".to_owned()));
                }
                lines.push(Line::Kill);
            }
            _ => return Err(refused("names no kind of line".to_owned())),
        }
    }
    Ok(lines)
}

struct Process<'l> {
    start: &'l Start,
    acts: Vec<&'l Played>,
}

struct Boot<'l> {
    processes: Vec<Process<'l>>,
    killed: bool,
}

impl<'l> Boot<'l> {
    fn id(&self) -> &'l str {
        &self.processes[0].start.boot
    }

    fn acts(&self) -> impl Iterator<Item = &'l Played> + '_ {
        let acts = |process: &Process<'l>| process.acts.clone();
        self.processes.iter().flat_map(acts)
    }
}

fn boots(lines: &[Line]) -> Result<(Vec<Boot<'_>>, bool), String> {
    let mut boots: Vec<Boot<'_>> = Vec::new();
    let mut late = false;
    for line in lines {
        match line {
            Line::Start(start) => {
                let process = Process {
                    start,
                    acts: Vec::new(),
                };
                let known = boots.iter().any(|boot| boot.id() == start.boot);
                match boots.last_mut().filter(|boot| boot.id() == start.boot) {
                    Some(boot) => {
                        late |= boot.killed;
                        boot.processes.push(process);
                    }
                    None if known => {
                        return Err(format!("the boot {} stands in two places", start.boot));
                    }
                    None => boots.push(Boot {
                        processes: vec![process],
                        killed: false,
                    }),
                }
            }
            Line::Act(played) => {
                let boot = boots
                    .last_mut()
                    .ok_or("an act stands ahead of the first start")?;
                late |= boot.killed;
                if let Some(process) = boot.processes.last_mut() {
                    process.acts.push(played);
                }
            }
            Line::Kill => {
                let boot = boots
                    .last_mut()
                    .ok_or("a kill stands ahead of the first start")?;
                boot.killed = true;
            }
        }
    }
    Ok((boots, late))
}

fn compared(found: &mut Criteria, place: &str, owed: bool, compared: u64, wrong: u64) {
    if wrong > 0 {
        let why = format!("{place}: {wrong} wrong bodies of {compared} compared");
        found.fail(BYTES, why);
    } else if owed && compared == 0 {
        found.unshown(BYTES, format!("{place}: no body was compared"));
    }
}

fn act_found(found: &mut Criteria, ratios: &mut Vec<f64>, start: &Start, at: &str, act: &Played) {
    let half = (start.of_rate.saturating_mul(45)..=start.of_rate.saturating_mul(55))
        .contains(&start.pace.saturating_mul(100));
    for (side, span) in [("ahead of", act.ahead), ("behind", act.behind)] {
        let place = format!("{at}: the span {side} the act");
        compared(found, &place, true, span.compared, span.wrong);
        if span.span_us != SPAN_US {
            let why = format!(
                "{place} is {} us long, and the tail is read over {SPAN_US}",
                span.span_us
            );
            found.unshown(TAILS, why);
        } else if !half {
            let (pace, rate) = (start.pace, start.of_rate);
            let why = format!("the pace {pace} is outside 0.45 to 0.55 of the rate {rate}");
            found.unshown(TAILS, why);
        } else if span.hits < HITS_LEAST.max(start.pace.saturating_mul(9)) {
            let why = format!("{place} holds {} hits, under 0.9 of the pace", span.hits);
            found.unshown(TAILS, why);
        }
    }
    let both = act.ahead.p99_us.zip(act.behind.p99_us);
    match both.and_then(|(ahead, behind)| log_ratio(behind as f64, ahead as f64)) {
        Some(ratio) => ratios.push(ratio),
        None => found.unshown(TAILS, format!("{at}: a span holds no p99")),
    }
    match (act.hits, act.last_hit_us, act.window_end_us) {
        (1.., Some(last), Some(end)) if last > end => {
            let past = last - end;
            let why =
                format!("{at}: a hit of the stopped owner ended {past} us past its window's end");
            found.fail(WINDOW, why);
        }
        (1.., Some(_), Some(_)) => {}
        _ => {
            let why =
                format!("{at}: the stopped tenure shows no hit, no last hit or no window's end");
            found.unshown(WINDOW, why);
        }
    }
    let Some(again) = act.again else {
        return found.fail(AGAIN, format!("{at}: the range did not serve again"));
    };
    if again.tenure != act.tenure + 1 {
        let why = format!(
            "{at}: tenure {} follows tenure {}",
            again.tenure, act.tenure
        );
        found.fail(AGAIN, why);
    }
    if again.open != Open::Warm || again.records == 0 {
        let (open, records) = (again.open, again.records);
        found.fail(
            AGAIN,
            format!("{at}: the next tenure opened {open:?} with {records} records"),
        );
    }
    if again.first_hit_us.is_none() {
        found.unshown(AGAIN, format!("{at}: the next tenure shows no hit"));
    }
    compared(
        found,
        &format!("{at}: the next tenure"),
        true,
        again.compared,
        again.wrong,
    );
}

pub(crate) fn judged(bytes: &[u8]) -> Result<Value, String> {
    let lines = lines(bytes)?;
    let (boots, late) = boots(&lines)?;
    let mut found = Criteria(std::array::from_fn(|_| Found::Pass));
    if late {
        found.fail(
            ACTS,
            "an act or a start follows a kill in its boot".to_owned(),
        );
    }
    let played = |boot: &&Boot<'_>| boot.killed || boot.acts().next().is_some();
    let played = boots.iter().filter(played).count();
    if played < BOOTS {
        let why = format!("the record holds {played} boots of acts, under {BOOTS}");
        found.unshown(ACTS, why);
    }
    let mut ratios: [Vec<f64>; 3] = Default::default();
    let mut shown = Vec::new();
    for (at, boot) in boots.iter().enumerate() {
        let id = boot.id();
        let of = |kind: Kind| boot.acts().filter(|act| act.kind == kind).count();
        let played = boot.killed || boot.acts().next().is_some();
        if played && !boot.killed {
            found.unshown(ACTS, format!("boot {id} ends with no kill"));
        }
        for kind in Kind::ALL.into_iter().filter(|_| played) {
            if of(kind) < OF_A_KIND {
                let (acts, kind) = (of(kind), kind.word());
                let why =
                    format!("boot {id} holds {acts} acts of the kind {kind}, under {OF_A_KIND}");
                found.unshown(ACTS, why);
            }
        }
        for process in &boot.processes {
            let start = process.start;
            let place = format!("boot {id}, process {}", start.process);
            for (owner, opened) in start.opened.iter().enumerate() {
                let place = format!("{place}: the open of owner {owner}");
                let owed = opened.open != Open::First;
                compared(&mut found, &place, owed, opened.compared, opened.wrong);
            }
            let ends = process
                .acts
                .iter()
                .filter(|act| act.kind == Kind::End)
                .count() as u64;
            if start.an_end_keeps == 0 {
                let why = format!("{place} states no huge page that an end keeps");
                found.unshown(ENDS, why);
            } else if start.carried > start.free / start.an_end_keeps {
                let why = format!("{place} states more ends than its free huge pages carry");
                found.fail(ENDS, why);
            }
            if ends > start.carried {
                let carried = start.carried;
                let why = format!(
                    "{place} holds {ends} ends of a thread, and its huge pages carry {carried}"
                );
                found.fail(ENDS, why);
            }
            for (index, act) in process.acts.iter().enumerate() {
                let at = format!(
                    "{place}, act {} ({} of owner {})",
                    index + 1,
                    act.kind.word(),
                    act.owner
                );
                act_found(&mut found, &mut ratios[act.kind as usize], start, &at, act);
            }
        }
        if boot.killed {
            match boots.get(at + 1).map(|next| next.processes[0].start) {
                None => found.unshown(REOPEN, format!("no start follows the kill of boot {id}")),
                Some(start) => {
                    if !start.by_unit {
                        let why =
                            format!("the start behind the kill of boot {id} was made by hand");
                        found.unshown(REOPEN, why);
                    }
                    for (owner, opened) in start.opened.iter().enumerate() {
                        let place = format!("behind the kill of boot {id}, owner {owner}");
                        let (open, records) = (opened.open, opened.records);
                        if open != Open::Warm || records == 0 {
                            let why = format!("{place} opened {open:?} with {records} records");
                            found.fail(REOPEN, why);
                        } else if opened.wrong > 0 {
                            found.fail(REOPEN, format!("{place} read a wrong body"));
                        } else if opened.compared == 0 {
                            found.unshown(REOPEN, format!("{place} compared no body"));
                        }
                    }
                }
            }
        }
        shown.push(json!({
            "boot": id,
            "processes": boot.processes.len(),
            "acts": { "stop": of(Kind::Stop), "end": of(Kind::End), "loss": of(Kind::Loss) },
            "kill": boot.killed,
        }));
    }
    let acts: usize = boots.iter().map(|boot| boot.acts().count()).sum();
    if acts == 0 {
        for at in [BYTES, WINDOW, TAILS, AGAIN, ENDS] {
            found.unshown(at, "the record holds no act".to_owned());
        }
    }
    if !boots.iter().any(|boot| boot.killed) {
        found.unshown(REOPEN, "the record holds no kill".to_owned());
    }
    let mut tails = Vec::new();
    for kind in Kind::ALL {
        let (ratios, kind) = (&ratios[kind as usize], kind.word());
        match Share::of(ratios) {
            None => {
                let acts = ratios.len();
                let why = format!("the kind {kind} holds {acts} acts with both p99s, under two");
                found.unshown(TAILS, why);
            }
            Some(share) => {
                if share.upper > TAIL {
                    let upper = share.upper;
                    let why = format!(
                        "the kind {kind}: the upper bound of the p99 behind over ahead is {upper:.3}, above {TAIL}"
                    );
                    found.fail(TAILS, why);
                }
                let (acts, mean, upper) = (share.pairs, share.mean, share.upper);
                tails.push(json!({ "kind": kind, "acts": acts, "mean": mean, "upper": upper }));
            }
        }
    }
    let failed = found.0.iter().any(|found| matches!(found, Found::Fail(_)));
    let whole = found.0.iter().all(|found| *found == Found::Pass);
    let verdict = match (failed, whole) {
        (true, _) => "fail",
        (false, true) => "pass",
        (false, false) => "no evidence",
    };
    let criterion = |(name, found): (&&str, &Found)| {
        let (verdict, why) = match found {
            Found::Pass => ("pass", None),
            Found::Unshown(why) => ("no evidence", Some(why)),
            Found::Fail(why) => ("fail", Some(why)),
        };
        json!({ "criterion": name, "verdict": verdict, "why": why })
    };
    let criteria: Vec<Value> = NAMES.iter().zip(&found.0).map(criterion).collect();
    Ok(json!({
        "form": FORM,
        "verdict": verdict,
        "criteria": criteria,
        "boots": shown,
        "tail": tails,
    }))
}

pub(crate) fn command(var: &dyn Fn(&str) -> Option<OsString>, out: &mut impl Write) -> i32 {
    let usage = |why: &str| {
        said::said(format_args!("siblings-acts: {why}\n{USAGE}"));
        2
    };
    let Some(path) = var(RECORD) else {
        return usage(&format!("{RECORD} is unset"));
    };
    let bytes = match regular(Path::new(&path)) {
        Ok(bytes) => bytes,
        Err(error) => return usage(&format!("{RECORD}: the read gave {:?}", error.kind())),
    };
    let judgement = match judged(&bytes) {
        Ok(judgement) => judgement,
        Err(why) => return usage(&format!("{RECORD}: {why}")),
    };
    if let Err(error) = writeln!(out, "{judgement}").and_then(|()| out.flush()) {
        let kind = error.kind();
        return usage(&format!("standard output refused the verdict: {kind:?}"));
    }
    match judgement["verdict"].as_str() {
        Some("pass") => 0,
        Some("fail") => 1,
        _ => 3,
    }
}

pub(crate) fn entered(arguments: impl Iterator<Item = OsString>) -> bool {
    let words: Vec<OsString> = arguments.skip(1).collect();
    matches!(&words[..], [word] if word == WORD)
}

#[cfg(not(test))]
pub(crate) fn main() -> ! {
    said::entered();
    let var = |name: &str| std::env::var_os(name);
    let status = command(&var, &mut super::super::cell::tools::Printed);
    std::process::exit(status)
}
