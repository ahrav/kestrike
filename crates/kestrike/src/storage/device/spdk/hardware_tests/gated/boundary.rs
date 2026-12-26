//! `mark` records the takeover boundary on the former owner's host; `probe` queries the former owner.

use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::super::cell::binding::{Host, OwnerLock};
use super::super::cell::boundary::{
    self, BOUNDARY, Excluded, Last, PROVIDER_CODE, Record, Silent, celled, instant,
};
use super::super::cell::channel::{Call, Replied, Reply, outcome};
use super::super::cell::commands::{
    self, Var, answering, last_open, outside_state, own_euid, roomed, stated_as, told,
};
use super::super::cell::exercise::{Exercise, record_name, reserved};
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
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::Bounds;
use crate::failover::reconcile::{Binding, ReconcileError, Reconciler, StandbyGate};
use crate::failover::records::{
    ERA, Layout, MIN_SLOTS, ShardRecord, VolumeRecord, prefix_floor, slot_units,
};
use crate::soak::STORE_DIR;
use crate::storage::recovery::Session;
use crate::storage::store::{Key, StoreError};

pub(super) const KIND: &str = "boundary";
pub(super) const FORMER: &str = "FORMER";
pub(super) const SUCCESSOR: &str = "SUCCESSOR";
pub(super) const DETACHED: &str = "DETACHED";
pub(super) const LISTED: [&str; 2] = ["LISTED_FIRST", "LISTED_SECOND"];
pub(super) const SESSION: &str = "SUCCESSOR_SESSION";
pub(super) const ASKED: &str = "ATTACH_ASKED";
pub(super) const CODE: &str = "ATTACH_CODE";
pub(super) const COPY: &str = "cell-refused-store";
const COPY_ENTRIES: usize = 1 << 10;
const COPY_BYTES: u64 = 1 << 24;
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
    let detached = formed(DETACHED, instant)?;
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
        Ok(exercise) => marking(var, &exercise, 0, &mut Printed),
        Err(why) => usage(&why),
    }
}

pub(super) fn marking(var: Var<'_>, exercise: &Exercise, owner: u32, out: &mut impl Write) -> i32 {
    let (exercise, hold) = match held(exercise, owner) {
        Ok(held) => held,
        Err(why) => return usage(&why),
    };
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let taken = words(var).and_then(|words| {
        reserved(dir, "mark", RESERVE)?;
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
    let admitted = match locked(base, "mark") {
        Ok(admitted) => admitted,
        Err(exit) => return exit,
    };
    let (last_acknowledged, invalidated, book) = match acknowledged(dir, &exercise) {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let record = Record {
        run: base.run.clone(),
        cycle: base.cycle,
        former: (words.former, session),
        successor: (words.successor, None),
        last_acknowledged,
        invalidated,
        excluded: Excluded::Listing {
            detached: words.detached,
            at: words.at,
        },
        replies: Vec::new(),
        silent: None,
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

type Acknowledged = (Option<Last>, Vec<(u64, u64)>, Option<(Ledger, Book)>);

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
    let invalidated = invalidations(&ledger);
    Ok((last, invalidated, Some((ledger, book))))
}

fn invalidations(ledger: &Ledger) -> Vec<(u64, u64)> {
    let invalidated = ledger.lines.iter().filter(|line| line.op == Op::Invalidate);
    invalidated.map(|line| (line.key, line.version)).collect()
}

pub(super) struct Refusal {
    former: String,
    successor: String,
    asked: String,
}

pub(super) fn refusal(var: Var<'_>) -> Result<Refusal, String> {
    let reader = Reader(var);
    let formed = |short: &str, form: &dyn Fn(&str) -> bool| {
        let word = reader.text(short)?;
        Reader::held(short, form(&word)).map(|()| word)
    };
    let successor = formed(SUCCESSOR, &celled)?;
    let asked = formed(ASKED, &instant)?;
    formed(CODE, &|code| code == PROVIDER_CODE)?;
    let former = boundary::instance().ok_or("this host's instance ID is unread")?;
    Reader::held(SUCCESSOR, former != successor)?;
    Ok(Refusal {
        former,
        successor,
        asked,
    })
}

struct Copied(std::path::PathBuf);

impl Copied {
    fn of(state: &Path) -> Result<Self, String> {
        use std::io::Read;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let failed = |error: std::io::Error| format!("the copy of the store: {:?}", error.kind());
        let private = |dir: &Path| std::fs::DirBuilder::new().mode(0o700).create(dir);
        let made = state.join(format!("{COPY}.{}", std::process::id()));
        private(&made).map_err(failed)?;
        let copy = Self(made);
        let (from, to) = (state.join(STORE_DIR), copy.0.join(STORE_DIR));
        private(&to).map_err(failed)?;
        let from = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(from)
            .map_err(failed)?;
        let from = commands::pinned(&from);
        let entries = std::fs::read_dir(&from).map_err(failed)?;
        for entry in entries.take(COPY_ENTRIES + 1).enumerate() {
            let (at, name) = (entry.0, entry.1.map_err(failed)?.file_name());
            let file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(from.join(&name))
                .map_err(failed)?;
            let regular = file.metadata().map_err(failed)?.is_file();
            let mut bytes = Vec::new();
            let read = file.take(COPY_BYTES + 1).read_to_end(&mut bytes);
            let length = read.map_err(failed)? as u64;
            if at == COPY_ENTRIES || !regular || length > COPY_BYTES {
                return Err(format!(
                    "the copy of the store: {} is no regular file of at most {COPY_BYTES} bytes among at most {COPY_ENTRIES} entries",
                    name.display()
                ));
            }
            let mut copied = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(to.join(&name))
                .map_err(failed)?;
            copied.write_all(&bytes).map_err(failed)?;
            copied.sync_all().map_err(failed)?;
        }
        Ok(copy)
    }
}

impl Drop for Copied {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            told(format_args!(
                "the copy of the store stays at {}: {:?}",
                self.0.display(),
                error.kind()
            ));
        }
    }
}

pub(super) fn standby_refused(state: &Path, successor: &str) -> Result<(), String> {
    let copy = Copied::of(state)?;
    let shown = |what: &str, error: &dyn std::fmt::Debug| format!("the copy's {what}: {error:?}");
    let lock = OwnerLock::acquire(&copy.0).map_err(|error| shown("owner lock", &error.kind()))?;
    let (mut client, (shard, ..)) = crate::soak::gated_client(&lock.0)?;
    let read = client.read::<ShardRecord>(Key::Shard(shard));
    let record = *read.map_err(|error| shown("shard record", &error))?.value();
    let (volume, owner) = (record.active, record.owner);
    let mut reconciler = Reconciler::new(client);
    match reconciler.read::<VolumeRecord>(Key::Volume(volume)) {
        Ok(_) => {}
        Err(StoreError::Absent) => {
            let layout = floor_layout().ok_or("the laid volume record's layout")?;
            let laid = (reconciler.provision(volume, layout).map(drop))
                .and_then(|()| reconciler.record_attach(volume, owner, ERA).map(drop));
            laid.map_err(|error| shown("laid volume record", &error))?;
        }
        Err(error) => return Err(shown("volume record", &error)),
    }
    let standby = owner.get().checked_add(1);
    let standby = standby.and_then(crate::failover::records::Host::new);
    let standby = standby.ok_or("a host beside the store's owner")?;
    let binding = Binding {
        instance: InstanceId::new(successor).ok_or("the successor's instance ID")?,
        unbound: &[],
        listing: None,
    };
    let bounds = Bounds::new(2, 1, 10_000_000, 10, 100_000, 0);
    let bounds = bounds.map_err(|error| shown("bounds", &error))?;
    let gate = StandbyGate::qualified();
    match reconciler.record_standby(&gate, shard, volume, standby, ERA, &bounds, &binding) {
        Err(ReconcileError::SingleReach) => Ok(()),
        Ok(_) => Err(format!(
            "the product took the standby of {successor}: the store's shard record is of {} reach",
            record.reach.word()
        )),
        Err(other) => Err(format!(
            "the product refused the standby of {successor} for another cause: {other:?}"
        )),
    }
}

fn floor_layout() -> Option<Layout> {
    let entries = 1;
    Some(Layout {
        units: prefix_floor(MIN_SLOTS, entries)?,
        slots: u32::try_from(MIN_SLOTS).ok()?,
        slot_units: u32::try_from(slot_units(entries)).ok()?,
        entries: u32::try_from(entries).ok()?,
    })
}

pub(crate) fn refused_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    match stated_as(var, caller) {
        Ok(exercise) => {
            let seams = (&answering as Listening<'_>, commands::remote);
            refusing(var, &exercise, 0, seams, &mut Printed)
        }
        Err(why) => usage(&why),
    }
}

pub(super) fn refusing<C: Call>(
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
    let taken = refusal(var).and_then(|words| {
        reserved(dir, "refused", RESERVE)?;
        let workload = exercise.snapshot()?;
        let (pattern, _) = exercise.shaped(&workload, None)?;
        let (last, opening) = last_open(&exercise, &workload)?;
        Ok((words, pattern, last, opening))
    });
    let (words, pattern, last, opening) = match taken {
        Ok(taken) => taken,
        Err(why) => return usage(&why),
    };
    let session = match accepted(last, &opening) {
        Ok(session) => session,
        Err(why) => return failed(&why),
    };
    let admitted = match locked(base, "refused") {
        Ok(admitted) => admitted,
        Err(exit) => return exit,
    };
    let (last_acknowledged, invalidated, ledger) = match acknowledged(dir, &exercise) {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let asked = ledger.and_then(|(ledger, book)| Some((*filled(&ledger).first()?, book)));
    let Some((key, mut book)) = asked else {
        return usage("the ledger holds no fill to ask the former owner for");
    };
    let name = record_name(KIND, last);
    if let Err(why) = (book.room(Op::Fill, key.0, key.1, session))
        .and_then(|()| standby_refused(dir, &words.successor))
    {
        return failed(&why);
    }
    let record = Record {
        run: base.run.clone(),
        cycle: base.cycle,
        former: (words.former, session),
        successor: (words.successor, None),
        last_acknowledged,
        invalidated,
        excluded: Excluded::Refused { asked: words.asked },
        replies: Vec::new(),
        silent: None,
    };
    match state::lodged_first(dir, &name, record.line().as_bytes()) {
        Ok(()) => {}
        Err(error) if state::replaced(&error) => return usage(&format!("{name} already stands")),
        Err(error) => return failed(&format!("{name}: {:?}", error.kind())),
    }
    let connected = || connect(&exercise, &pattern, &opening);
    let mut served = |op: Op, reply: &Reply| {
        let read = outcome(op, &reply.replied);
        match &reply.replied {
            Replied::Acked if read == Outcome::Acked && reply.session != session => Err(format!(
                "the owner acknowledged the fill under session {}",
                reply.session
            )),
            Replied::Acked if read == Outcome::Acked => {
                (book.append(Op::Fill, key.0, key.1, session)).map(|_| read)
            }
            Replied::Hit { bytes, .. }
                if read == Outcome::Hit && !pattern.intact(key.0, key.1, bytes) =>
            {
                Ok(Outcome::Mismatched)
            }
            _ => Ok(read),
        }
    };
    let answered = answers(dir, listening, connected, (&pattern, key), &mut served);
    let (replies, silent) = match answered {
        Ok(asked) => asked,
        Err(why) => return failed(&why),
    };
    let record = Record {
        replies,
        silent,
        ..record
    };
    let line = record.line();
    let published = state::publish(dir, &name, line.as_bytes());
    drop((book, admitted, hold));
    match published {
        Ok(()) => printed(out, &line),
        Err(error) => failed(&format!("{name}: {:?}", error.kind())),
    }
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
    let taken = Reader(var).number(SESSION).and_then(|session| {
        reserved(dir, "probe", RESERVE)?;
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
    let admitted = match locked(base, "probe") {
        Ok(admitted) => admitted,
        Err(exit) => return exit,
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
    let connected = || connect(&exercise, &pattern, &opening);
    let mut read = |op: Op, reply: &Reply| Ok(outcome(op, &reply.replied));
    let (replies, silent) = match answers(dir, listening, connected, (&pattern, key), &mut read) {
        Ok(asked) => asked,
        Err(why) => return failed(&why),
    };
    let record = Record {
        successor: (record.successor.0, Some(session)),
        replies,
        silent,
        ..record
    };
    let (name, line) = (record_name(KIND, last), record.line());
    let published = state::publish(dir, &name, line.as_bytes());
    drop((ledger, admitted, hold));
    match published {
        Ok(()) => printed(out, &line),
        Err(error) => failed(&format!("{name}: {:?}", error.kind())),
    }
}

fn unanswered(error: &str) -> bool {
    let texts = [
        "the channel ended",
        "the owner did not answer inside the limit",
    ];
    texts.contains(&error) || error.starts_with("the channel: ")
}

type Judge<'j> = &'j mut dyn FnMut(Op, &Reply) -> Result<Outcome, String>;
type Answered = (Vec<(Op, Outcome)>, Option<Silent>);

/// `answers` preserves earlier outcomes on silence. A fresh `listening(dir)` check classifies silence as `Silent::Unanswered` if the owner is listening and `Silent::Ended` otherwise.
fn answers<C: Call>(
    dir: &Path,
    listening: Listening<'_>,
    connect: impl FnOnce() -> Result<C, String>,
    (pattern, key): (&Pattern, (u64, u64)),
    judge: Judge<'_>,
) -> Result<Answered, String> {
    let (replies, silent) = match listening(dir)? {
        true => asked(connect(), pattern, key, judge)?,
        false => (Vec::new(), true),
    };
    let silent = match silent {
        false => None,
        true if listening(dir)? => Some(Silent::Unanswered),
        true => Some(Silent::Ended),
    };
    Ok((replies, silent))
}

fn asked<C: Call>(
    connected: Result<C, String>,
    pattern: &Pattern,
    (key, version): (u64, u64),
    judge: Judge<'_>,
) -> Result<(Vec<(Op, Outcome)>, bool), String> {
    let mut replies = Vec::new();
    let silent = |why: String, replies| match unanswered(&why) {
        true => Ok((replies, true)),
        false => Err(why),
    };
    let mut call = match connected {
        Ok(call) => call,
        Err(why) => return silent(why, replies),
    };
    for (op, version) in [(Op::Fill, version), (Op::Get, 0)] {
        let request = Request {
            op,
            key,
            version,
            class: pattern.class(key),
        };
        match call.call(request) {
            Ok(reply) => replies.push((op, judge(op, &reply)?)),
            Err(why) => return silent(why, replies),
        }
    }
    Ok((replies, false))
}
