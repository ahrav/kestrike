//! `mark` records the takeover boundary on the former owner's host; `probe` queries the former owner.

use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::super::cell::binding::Host;
use super::super::cell::boundary::{self, BOUNDARY, Last, Record, Silent, celled, instant};
use super::super::cell::channel::{Call, Replied, outcome};
use super::super::cell::commands::{
    self, Var, answering, last_open, outside_state, own_euid, roomed, stated_as, told,
};
use super::super::cell::exercise::{Exercise, ended, record_name};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::{Book, LEDGER, Ledger};
use super::super::cell::measure::tagged;
use super::super::cell::ops::{Op, Outcome, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::Opening;
use super::super::cell::state;
use super::super::cell::tools::Printed;
use super::commands::usage;
use super::crash::filled;
use crate::storage::recovery::Session;

pub(super) const KIND: &str = "boundary";
pub(super) const FORMER: &str = "FORMER";
pub(super) const SUCCESSOR: &str = "SUCCESSOR";
pub(super) const ASKED: &str = "DETACH_ASKED";
pub(super) const DETACHED: &str = "DETACHED";
pub(super) const LISTED: [&str; 2] = ["LISTED_FIRST", "LISTED_SECOND"];
pub(super) const SESSION: &str = "SUCCESSOR_SESSION";
const RESERVE: usize = 8;

fn failed(why: &str) -> i32 {
    told(format_args!("{why}"));
    1
}

/// `dated` returns `None` before `UNIX_EPOCH`. Hinnant's `civil_from_days` converts days to Gregorian dates using 400-year eras counted from 1 March of year 0.
pub(super) fn dated(time: SystemTime) -> Option<String> {
    let seconds = time.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    let shifted = days.checked_add(719_468)?;
    let (era, day_of_era) = (shifted / 146_097, shifted % 146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = match shifted_month {
        0..=9 => shifted_month + 3,
        _ => shifted_month - 9,
    };
    let year = year_of_era + era.checked_mul(400)? + u64::from(month <= 2);
    let (hour, minute, second) = (rest / 3_600, rest % 3_600 / 60, rest % 60);
    let text = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z");
    instant(&text).then_some(text)
}

pub(super) struct Words {
    former: String,
    successor: String,
    asked: String,
    detached: String,
    at: [String; 2],
}

pub(super) fn words(var: Var<'_>) -> Result<Words, String> {
    let reader = Reader(var);
    let formed = |short: &str, form: fn(&str) -> bool| {
        let word = reader.text(short)?;
        Reader::held(short, form(&word)).map(|()| word)
    };
    let (former, successor) = (formed(FORMER, celled)?, formed(SUCCESSOR, celled)?);
    Reader::held(SUCCESSOR, former != successor)?;
    let (asked, detached) = (formed(ASKED, instant)?, formed(DETACHED, instant)?);
    Reader::held(DETACHED, asked <= detached)?;
    let at = [formed(LISTED[0], instant)?, formed(LISTED[1], instant)?];
    Reader::held(LISTED[0], detached < at[0])?;
    Reader::held(LISTED[1], at[0] < at[1])?;
    if boundary::instance().as_deref() != Some(former.as_str()) {
        let name = Reader::name(FORMER);
        return Err(format!("{name}: it is this host's own instance ID"));
    }
    Ok(Words {
        former,
        successor,
        asked,
        detached,
        at,
    })
}

fn held(exercise: &Exercise, owner: u32) -> Result<(Exercise, std::fs::File), String> {
    let input = [("WORKLOAD", exercise.workload.as_path())];
    outside_state(&exercise.base.state, &input)?;
    let hold = commands::state_held(&exercise.base.state, owner)?;
    let mut pinned = exercise.clone();
    pinned.base.state = commands::pinned(&hold);
    outside_state(&pinned.base.state, &input)?;
    Ok((pinned, hold))
}

fn accepted(last: u64, opening: &Opening) -> Result<u64, String> {
    match (opening.open, opening.session) {
        (Opened::Warm | Opened::Cold, Some(session)) => Ok(session),
        _ => Err(format!("the open of start {last} was refused")),
    }
}

fn locked(base: &Base, command: &str) -> Result<std::fs::File, i32> {
    roomed(base, command, RESERVE).map_err(|(exit, why)| match exit {
        2 => usage(&why),
        _ => failed(&why),
    })
}

fn printed(out: &mut impl Write, line: &str) -> i32 {
    match tagged(out, BOUNDARY, line.trim_end()) {
        Ok(()) => 0,
        Err(error) => failed(&format!("standard output: {:?}", error.kind())),
    }
}

pub(crate) fn mark_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    match stated_as(var, caller) {
        Ok(exercise) => {
            let seen = (SystemTime::now(), &answering as Listening<'_>);
            marking(var, &exercise, 0, seen, &mut Printed)
        }
        Err(why) => usage(&why),
    }
}

pub(super) fn marking(
    var: Var<'_>,
    exercise: &Exercise,
    owner: u32,
    (now, listening): (SystemTime, Listening<'_>),
    out: &mut impl Write,
) -> i32 {
    let (exercise, hold) = match held(exercise, owner) {
        Ok(held) => held,
        Err(why) => return usage(&why),
    };
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let admitted = match locked(base, "mark") {
        Ok(admitted) => admitted,
        Err(exit) => return exit,
    };
    let taken = words(var).and_then(|words| {
        let (last, opening) = last_open(&exercise, &exercise.snapshot()?)?;
        Ok((words, last, opening))
    });
    let (words, last, opening) = match taken {
        Ok(taken) => taken,
        Err(why) => return usage(&why),
    };
    let session = match accepted(last, &opening) {
        Ok(session) => session,
        Err(why) => return failed(&why),
    };
    let (last_acknowledged, invalidated, book) = match acknowledged(dir, &exercise) {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let seen = dated(now).ok_or("the wall clock".to_owned());
    let seen = seen.and_then(|marked| Ok((marked, listening(dir)?)));
    let (marked, listened) = match seen {
        Ok(seen) => seen,
        Err(why) => return failed(&why),
    };
    let record = Record {
        run: base.run.clone(),
        cycle: base.cycle,
        former: (words.former, session),
        successor: (words.successor, None),
        last_acknowledged,
        invalidated,
        asked: words.asked,
        detached: words.detached,
        at: words.at,
        marked,
        listened,
        ledger: None,
        replies: Vec::new(),
        silent: None,
        former_end: None,
    };
    let (name, line) = (record_name(KIND, last), record.line());
    let published = state::lodged_first(dir, &name, line.as_bytes());
    drop((book, admitted, hold));
    match published {
        Ok(()) => printed(out, &line),
        Err(error) if state::replaced(&error) => usage(&format!("{name} already stands")),
        Err(error) => failed(&format!("{name}: {:?}", error.kind())),
    }
}

type Acknowledged = (Option<Last>, Vec<(u64, u64)>, Option<Book>);

fn acknowledged(dir: &Path, exercise: &Exercise) -> Result<Acknowledged, String> {
    let found = |what: &str| match std::fs::symlink_metadata(dir.join(LEDGER)) {
        Ok(entry) => Ok(Some(entry)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("the ledger {what}: {:?}", error.kind())),
    };
    let ahead = found("ahead of its lock")?;
    let Some((ledger, book)) = Book::open(dir, &exercise.header())? else {
        return Ok((None, Vec::new(), None));
    };
    let length = |entry: &Option<std::fs::Metadata>| entry.as_ref().map(std::fs::Metadata::len);
    if length(&ahead) != length(&found("under its lock")?) {
        return Err("the ledger's length changed between the look at it and its lock".to_owned());
    }
    let written = ahead
        .and_then(|entry| entry.modified().ok())
        .and_then(dated);
    let last = match (ledger.lines.last(), written) {
        (None, _) => None,
        (Some(line), Some(at)) => Some(Last {
            seq: line.seq,
            key: line.key,
            at,
        }),
        (Some(_), None) => return Err("the ledger's modification time is unread".to_owned()),
    };
    Ok((last, invalidations(&ledger), Some(book)))
}

fn invalidations(ledger: &Ledger) -> Vec<(u64, u64)> {
    let invalidated = ledger.lines.iter().filter(|line| line.op == Op::Invalidate);
    invalidated.map(|line| (line.key, line.version)).collect()
}

pub(crate) fn probe_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    match stated_as(var, caller) {
        Ok(exercise) => {
            let seams = (&answering as Listening<'_>, commands::remote);
            probing(var, &exercise, 0, seams, &mut Printed)
        }
        Err(why) => usage(&why),
    }
}

pub(super) type Listening<'l> = &'l dyn Fn(&Path) -> Result<bool, String>;

fn unprobed(record: Record, session: u64, opened: u64) -> Result<Record, String> {
    let own = boundary::instance().is_some_and(|cell| cell == record.former.0);
    let why = if !own {
        "it names another former cell than this host"
    } else if record.former.1 != opened {
        "it names another former session than the last start's open"
    } else if record.successor.1.is_some() {
        "it names a successor session: the probe has run"
    } else if !Session::is_activated(session) || session <= record.former.1 {
        let name = Reader::name(SESSION);
        return Err(format!(
            "{name}: a session that a tenure activated, above the former's"
        ));
    } else {
        return Ok(record);
    };
    Err(format!("the boundary record: {why}"))
}

pub(super) fn probing<C: Call>(
    var: Var<'_>,
    exercise: &Exercise,
    owner: u32,
    (listening, connect): (
        Listening<'_>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    out: &mut impl Write,
) -> i32 {
    let (exercise, hold) = match held(exercise, owner) {
        Ok(held) => held,
        Err(why) => return usage(&why),
    };
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let admitted = match locked(base, "probe") {
        Ok(admitted) => admitted,
        Err(exit) => return exit,
    };
    let taken = Reader(var).number(SESSION).and_then(|session| {
        let workload = exercise.snapshot()?;
        let (pattern, _) = exercise.shaped(&workload, None)?;
        let (last, opening) = last_open(&exercise, &workload)?;
        let name = record_name(KIND, last);
        let read = state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()));
        let text = read?.ok_or_else(|| format!("{name} does not stand: mark has not run"))?;
        let record = Record::parse(&text).map_err(|why| format!("{name}: {why}"))?;
        let record = unprobed(record, session, accepted(last, &opening)?)?;
        Ok((pattern, last, opening, record, session))
    });
    let (pattern, last, opening, record, session) = match taken {
        Ok(taken) => taken,
        Err(why) => return usage(&why),
    };
    let ledger = match Book::open(dir, &exercise.header()) {
        Ok(ledger) => ledger,
        Err(why) => return usage(&why),
    };
    let marked = record.last_acknowledged.as_ref().map(|last| last.seq);
    let key = ledger.as_ref().and_then(|(ledger, _)| {
        let mut ahead = ledger.clone();
        ahead
            .lines
            .retain(|line| marked.is_some_and(|last| line.seq <= last));
        filled(&ahead).first().copied()
    });
    let Some(key) = key else {
        return usage(
            "the ledger holds no fill at or below the boundary to ask the former owner for",
        );
    };
    // `ledger` holds the ledger lock until the final publication, so the length and digest read here match the
    // ledger file at every publication.
    let closed = match boundary::closed(&dir.join(LEDGER)) {
        Ok(closed) => closed,
        Err(error) => return failed(&format!("the ledger: {:?}", error.kind())),
    };
    let name = record_name(KIND, last);
    let publish = |replies, silent, former_end| {
        let probed = Record {
            ledger: Some(closed.clone()),
            successor: (record.successor.0.clone(), Some(session)),
            replies,
            silent,
            former_end,
            ..record.clone()
        };
        let line = probed.line();
        let publish = || state::publish(dir, &name, line.as_bytes());
        let published = publish().or_else(|_| publish());
        published
            .map(|()| line)
            .map_err(|error| format!("{name}: {:?}", error.kind()))
    };
    let heard = listening(dir);
    let call = match &heard {
        Ok(true) => match connect(&exercise, &pattern, &opening) {
            Ok(call) => Ok(Some(call)),
            Err(why) if unanswered(&why) => Ok(None),
            Err(why) => Err(why),
        },
        Ok(false) => Ok(None),
        Err(why) => Err(why.clone()),
    };
    let pending = matches!(call, Ok(Some(_)));
    let asked = call.and_then(|call| match call {
        Some(call) => publish(Vec::new(), Some(Silent::Unanswered), None)
            .and_then(|_| asked(call, &pattern, key)),
        None => Ok((Vec::new(), true)),
    });
    let (replies, silent) = match asked {
        Ok(asked) => asked,
        Err(why) => return failed(&why),
    };
    let looked = silent.then(|| listening(dir));
    // When the second look fails after the pending publication, the final record keeps `Silent::Unanswered` and
    // includes the received replies. `probing` reports the look's failure if `publish` succeeds and the
    // publication failure otherwise.
    let (silent, unseen) = match looked {
        None => (None, None),
        Some(Ok(true)) => (Some(Silent::Unanswered), None),
        Some(Ok(false)) => (Some(Silent::Ended), None),
        Some(Err(why)) if pending => (Some(Silent::Unanswered), Some(why)),
        Some(Err(why)) => return failed(&why),
    };
    // The former's end is read only where nobody listened at either look, so it is the end of an owner
    // that this probe asked nothing.
    let former_end = match (&heard, silent) {
        (Ok(false), Some(Silent::Ended)) => former_end(dir, last, base),
        _ => Ok(None),
    };
    let former_end = match former_end {
        Ok(former_end) => former_end,
        Err(why) => return failed(&why),
    };
    let published = publish(replies, silent, former_end);
    drop((ledger, admitted, hold));
    match (published, unseen) {
        (Ok(line), None) => printed(out, &line),
        (Ok(_), Some(why)) | (Err(why), _) => failed(&why),
    }
}

/// `former_end` is the cause the end record of the start `last` states, or none, with the record's modification time in whole seconds, and `None` where no end record of that start stands.
fn former_end(
    dir: &Path,
    last: u64,
    base: &Base,
) -> Result<Option<(Option<String>, String)>, String> {
    let Some((cause, written)) = ended(dir, last, base)? else {
        return Ok(None);
    };
    let at = dated(written).ok_or("the end record's modification time is unread")?;
    Ok(Some((cause, at)))
}

fn unanswered(error: &str) -> bool {
    let texts = [
        "the channel ended",
        "the owner did not answer inside the limit",
    ];
    texts.contains(&error) || error.starts_with("the channel: ")
}

fn recorded(op: Op, replied: &Replied) -> Outcome {
    match (op, replied) {
        (Op::Get, Replied::Acked) => Outcome::Acked,
        (
            Op::Fill,
            Replied::Hit {
                judged_error: false,
                ..
            },
        ) => Outcome::Hit,
        (Op::Fill, Replied::Hit { .. } | Replied::Mismatched) => Outcome::Mismatched,
        (Op::Fill, Replied::Miss) => Outcome::Miss,
        _ => outcome(op, replied),
    }
}

fn asked<C: Call>(
    mut call: C,
    pattern: &Pattern,
    (key, version): (u64, u64),
) -> Result<(Vec<(Op, Outcome)>, bool), String> {
    let mut replies = Vec::new();
    for (op, version) in [(Op::Fill, version), (Op::Get, 0)] {
        let request = Request {
            op,
            key,
            version,
            class: pattern.class(key),
        };
        match call.call(request) {
            Ok(reply) => replies.push((op, recorded(op, &reply.replied))),
            Err(why) if replies.is_empty() && !unanswered(&why) => return Err(why),
            Err(_) => return Ok((replies, true)),
        }
    }
    Ok((replies, false))
}
