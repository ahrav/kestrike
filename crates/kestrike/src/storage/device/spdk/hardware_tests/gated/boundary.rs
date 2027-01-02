//! `mark` records the takeover boundary on the former owner's host; `probe` queries the former owner.

use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::super::cell::binding::{Host, OwnerLock};
use super::super::cell::boundary::preempt::opened;
use super::super::cell::boundary::{
    self, BOUNDARY, Excluded, Last, PROVIDER_CODE, Probe, Record, Silent, celled, instant,
};
use super::super::cell::channel::{Call, Replied, Reply, outcome};
use super::super::cell::commands::{
    self, Var, answering, last_open, outside_state, own_euid, roomed, stated_as, told,
};
use super::super::cell::exercise::{CAUSE_LIMIT, Exercise, ended, opened_launch, record_name};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::{Book, Header, LEDGER, Ledger};
use super::super::cell::measure::{clock_us, persisted_by, tagged};
use super::super::cell::ops::{Op, Outcome, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::{Composition, Opening};
use super::super::cell::said::Deferred;
use super::super::cell::state;
use super::super::cell::tools::Printed;
use super::authority::holder_synced;
use super::commands::{demanded, usage};
use super::crash::{Timing, filled, sessioned};
use super::reading::launched;
use super::takeover::{self, Form};
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::Bounds;
use crate::failover::evidence::Pair;
use crate::failover::reconcile::{Binding, ReconcileError, Reconciler, StandbyGate};
use crate::failover::records::{
    ERA, Layout, MIN_SLOTS, ShardRecord, VolumeId, VolumeRecord, prefix_floor, slot_units,
};
use crate::soak::STORE_DIR;
use crate::storage::recovery::Session;
use crate::storage::store::{Key, StoreError};

pub(super) const KIND: &str = "boundary";
pub(super) const FORMER: &str = "FORMER";
pub(super) const SUCCESSOR: &str = "SUCCESSOR";
pub(super) const ASKED: &str = "DETACH_ASKED";
pub(super) const DETACHED: &str = "DETACHED";
pub(super) const LISTED: [&str; 2] = ["LISTED_FIRST", "LISTED_SECOND"];
pub(super) const SESSION: &str = "SUCCESSOR_SESSION";
pub(super) const ATTACH_ASKED: &str = "ATTACH_ASKED";
pub(super) const CODE: &str = "ATTACH_CODE";
pub(super) const VOLUME: &str = "ATTACH_VOLUME";
pub(super) const COPY: &str = "cell-refused-store";
const COPY_ENTRIES: usize = 1 << 10;
const COPY_BYTES: u64 = 1 << 24;
const RESERVE: usize = 8;
const PROBE_ROOM: usize = 1 << 12;

pub(super) fn failed(why: &str) -> i32 {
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

fn named(short: &str, holds: bool) -> Result<(), String> {
    holds.then_some(()).ok_or_else(|| Reader::name(short))
}

/// `cells` are the instance IDs of the former, which is this host, and of the successor.
///
/// # Errors
///
/// The name of the first of the two words that is outside its form, that names one cell twice, or that is not this host.
pub(super) fn cells(var: Var<'_>) -> Result<(String, String), String> {
    let reader = Reader(var);
    let formed = |short: &str| {
        let word = reader.text(short)?;
        named(short, celled(&word)).map(|()| word)
    };
    let (former, successor) = (formed(FORMER)?, formed(SUCCESSOR)?);
    named(SUCCESSOR, former != successor)?;
    if boundary::instance().as_deref() != Some(former.as_str()) {
        let name = Reader::name(FORMER);
        return Err(format!("{name}: it is this host's own instance ID"));
    }
    Ok((former, successor))
}

pub(super) fn words(var: Var<'_>) -> Result<Words, String> {
    let reader = Reader(var);
    let formed = |short: &str, form: fn(&str) -> bool| {
        let word = reader.text(short)?;
        named(short, form(&word)).map(|()| word)
    };
    let (former, successor) = cells(var)?;
    let (asked, detached) = (formed(ASKED, instant)?, formed(DETACHED, instant)?);
    named(DETACHED, asked <= detached)?;
    let at = [formed(LISTED[0], instant)?, formed(LISTED[1], instant)?];
    named(LISTED[0], detached < at[0])?;
    named(LISTED[1], at[0] < at[1])?;
    Ok(Words {
        former,
        successor,
        asked,
        detached,
        at,
    })
}

pub(super) fn held(exercise: &Exercise, owner: u32) -> Result<(Exercise, std::fs::File), String> {
    let input = [("WORKLOAD", exercise.workload.as_path())];
    outside_state(&exercise.base.state, &input)?;
    let hold = commands::state_opened(&exercise.base.state, owner)?;
    let synced = persisted_by(&exercise.base.state, &mut holder_synced);
    synced.map_err(|error| format!("{}: {:?}", Reader::name("STATE"), error.kind()))?;
    let mut pinned = exercise.clone();
    pinned.base.state = commands::pinned(&hold);
    outside_state(&pinned.base.state, &input)?;
    Ok((pinned, hold))
}

pub(super) fn accepted(last: u64, opening: &Opening) -> Result<u64, String> {
    match (opening.open, opening.session) {
        (Opened::Warm | Opened::Cold, Some(session)) => Ok(session),
        _ => Err(format!("the open of start {last} was refused")),
    }
}

pub(super) fn locked(base: &Base, command: &str) -> Result<std::fs::File, i32> {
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

/// `mark_command` marks the boundary of a takeover behind a detach, or where the takeover's word arms the cycle that of a
/// preempt on a made mark ([`takeover::mark`]).
pub(crate) fn mark_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    match stated_as(var, caller) {
        Ok(exercise) => {
            let of = (0, (demanded(), exercise.base.bytes));
            let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
            mark(var, &exercise, of, (&answering, timing), &mut Printed)
        }
        Err(why) => usage(&why),
    }
}

/// `mark` is [`mark_command`] behind its exercise. The takeover's word alone selects the boundary's form.
pub(super) fn mark(
    var: Var<'_>,
    exercise: &Exercise,
    (owner, of): (u32, (Pair, u64)),
    (listening, timing): (Listening<'_>, Timing<'_>),
    out: &mut impl Write,
) -> i32 {
    match Form::read(var) {
        Ok(Some(form)) => {
            takeover::mark(var, exercise, ((owner, form), of), (listening, timing), out)
        }
        Ok(None) => marking(var, exercise, owner, (SystemTime::now(), listening), out),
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
    let _said = Deferred::begin();
    let admitted = match locked(base, "mark") {
        Ok(admitted) => admitted,
        Err(exit) => return exit,
    };
    let taken = words(var).and_then(|words| {
        let (last, opening) = last_open(&exercise, &exercise.snapshot()?)?;
        takeover::matched(base, last, None)?;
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
    let (last_acknowledged, invalidated, book) = match acknowledged(dir, &exercise, Book::open) {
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
        excluded: Excluded::Listing {
            asked: words.asked,
            detached: words.detached,
            at: words.at,
            marked,
            listened,
            ledger: None,
        },
        replies: Vec::new(),
        silent: None,
        former_end: None,
        former_end_refused: None,
    };
    lodged(dir, last, &record, (book, admitted, hold), out)
}

/// `lodged` publishes `record` as the new entry `cell-boundary.<last>` of `dir`, drops the locks that `held` holds and
/// prints the record's line. It exits 1 for a record that leaves a probe no room and for a publication that fails, and 2
/// where the entry stands.
pub(super) fn lodged<H>(
    dir: &Path,
    last: u64,
    record: &Record,
    held: H,
    out: &mut impl Write,
) -> i32 {
    let (name, line) = (record_name(KIND, last), record.line());
    let most = state::TEXT_LIMIT - PROBE_ROOM;
    if line.len() > most {
        let (bytes, lines) = (line.len(), record.invalidated.len());
        return failed(&format!(
            "{name}: {lines} invalidations take {bytes} bytes, more than the {most} that leave a probe its room"
        ));
    }
    let published = state::lodged_first(dir, &name, line.as_bytes());
    drop(held);
    match published {
        Ok(()) => printed(out, &line),
        Err(error) if state::replaced(&error) => usage(&format!("{name} already stands")),
        Err(error) => failed(&format!("{name}: {:?}", error.kind())),
    }
}

pub(super) type Acknowledged = (Option<Last>, Vec<(u64, u64)>, Option<(Ledger, Book)>);

pub(super) type OpensLedger = fn(&Path, &Header) -> Result<Option<(Ledger, Book)>, String>;

/// `acknowledged` reads the ledger of `dir` as `open` opens it: [`Book::open`], or [`Book::whole`] for a boundary that is a
/// length of the ledger.
pub(super) fn acknowledged(
    dir: &Path,
    exercise: &Exercise,
    open: OpensLedger,
) -> Result<Acknowledged, String> {
    let found = |what: &str| match std::fs::symlink_metadata(dir.join(LEDGER)) {
        Ok(entry) => Ok(Some(entry)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("the ledger {what}: {:?}", error.kind())),
    };
    let ahead = found("ahead of its lock")?;
    let Some((ledger, book)) = open(dir, &exercise.header())? else {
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

pub(super) fn invalidations(ledger: &Ledger) -> Vec<(u64, u64)> {
    let invalidated = ledger.lines.iter().filter(|line| line.op == Op::Invalidate);
    invalidated.map(|line| (line.key, line.version)).collect()
}

pub(super) struct Refusal {
    former: String,
    successor: String,
    asked: String,
    volume: String,
}

pub(super) fn refusal(var: Var<'_>) -> Result<Refusal, String> {
    let reader = Reader(var);
    let formed = |short: &str, form: &dyn Fn(&str) -> bool| {
        let word = reader.text(short)?;
        named(short, form(&word)).map(|()| word)
    };
    let successor = formed(SUCCESSOR, &celled)?;
    let asked = formed(ATTACH_ASKED, &instant)?;
    formed(CODE, &|code| code == PROVIDER_CODE)?;
    let volume = formed(VOLUME, &|volume| VolumeId::new(volume).is_some())?;
    let former = boundary::instance().ok_or("this host's instance ID is unread")?;
    named(SUCCESSOR, former != successor)?;
    Ok(Refusal {
        former,
        successor,
        asked,
        volume,
    })
}

struct Copied {
    name: std::path::PathBuf,
    held: std::fs::File,
}

fn directory(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

fn made(path: &Path, above: &std::fs::Metadata) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    std::fs::DirBuilder::new().mode(0o700).create(path)?;
    let held = directory(path)?;
    let meta = held.metadata()?;
    let own = (meta.uid(), meta.dev()) == (above.uid(), above.dev());
    let private = meta.mode() & 0o7777 == 0o700;
    let empty = std::fs::read_dir(commands::pinned(&held))?.next().is_none();
    match own && private && empty {
        true => Ok(held),
        false => Err(std::io::ErrorKind::InvalidData.into()),
    }
}

impl Copied {
    fn of(state: &Path) -> Result<Self, String> {
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        let failed = |error: std::io::Error| format!("the copy of the store: {:?}", error.kind());
        let above = std::fs::metadata(state).map_err(failed)?;
        let name = state.join(format!("{COPY}.{}", std::process::id()));
        let held = made(&name, &above).map_err(failed)?;
        let copy = Self { name, held };
        #[cfg(test)]
        if let Some(swap) = MADE.take() {
            swap(&copy.name);
        }
        let to = made(&copy.root().join(STORE_DIR), &above).map_err(failed)?;
        let to = commands::pinned(&to);
        let from = directory(&state.join(STORE_DIR)).map_err(failed)?;
        let from = commands::pinned(&from);
        let entries = std::fs::read_dir(&from).map_err(failed)?;
        for entry in entries.take(COPY_ENTRIES + 1).enumerate() {
            let (at, name) = (entry.0, entry.1.map_err(failed)?.file_name());
            let unfit = || {
                format!(
                    "the copy of the store: {} is no regular file of at most {COPY_BYTES} bytes among at most {COPY_ENTRIES} entries",
                    name.display()
                )
            };
            if at == COPY_ENTRIES {
                return Err(unfit());
            }
            let file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(from.join(&name))
                .map_err(failed)?;
            if !file.metadata().map_err(failed)?.is_file() {
                return Err(unfit());
            }
            let mut bytes = Vec::new();
            let read = file.take(COPY_BYTES + 1).read_to_end(&mut bytes);
            if read.map_err(failed)? as u64 > COPY_BYTES {
                return Err(unfit());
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

    fn root(&self) -> std::path::PathBuf {
        commands::pinned(&self.held)
    }

    fn removed(&self) -> std::io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let root = self.root();
        for entry in std::fs::read_dir(&root)? {
            let entry = entry?;
            match entry.file_type()?.is_dir() {
                true => std::fs::remove_dir_all(root.join(entry.file_name()))?,
                false => std::fs::remove_file(root.join(entry.file_name()))?,
            }
        }
        let (named, held) = (
            std::fs::symlink_metadata(&self.name)?,
            self.held.metadata()?,
        );
        match (named.dev(), named.ino()) == (held.dev(), held.ino()) {
            true => std::fs::remove_dir(&self.name),
            false => Err(std::io::ErrorKind::InvalidData.into()),
        }
    }
}

impl Drop for Copied {
    fn drop(&mut self) {
        if let Err(error) = self.removed() {
            told(format_args!(
                "the copy of the store stays at {}: {:?}",
                self.name.display(),
                error.kind()
            ));
        }
    }
}

#[cfg(test)]
type Swap = Box<dyn FnOnce(&Path)>;

#[cfg(test)]
thread_local! {
    pub(super) static MADE: std::cell::Cell<Option<Swap>> = const { std::cell::Cell::new(None) };
}

pub(super) struct Asked {
    pub(super) answer: Result<(), ReconcileError>,
    pub(super) laid: bool,
    reach: &'static str,
}

pub(super) fn asked_standby(
    state: &Path,
    (successor, volume): (&str, &str),
    lay: bool,
) -> Result<Asked, String> {
    let copy = Copied::of(state)?;
    let shown = |what: &str, error: &dyn std::fmt::Debug| format!("the copy's {what}: {error:?}");
    let lock = OwnerLock::acquire(&copy.root());
    let lock = lock.map_err(|error| shown("owner lock", &error.kind()))?;
    let (mut client, (shard, ..)) = crate::soak::gated_client(&lock.0)?;
    let read = client.read::<ShardRecord>(Key::Shard(shard));
    let record = *read.map_err(|error| shown("shard record", &error))?.value();
    let (active, owner) = (record.active, record.owner);
    if active.as_str() != volume {
        return Err(format!(
            "the copy's shard record names the active volume {}, and the refused attach names {volume}",
            active.as_str()
        ));
    }
    let mut reconciler = Reconciler::new(client);
    let laid = match reconciler.read::<VolumeRecord>(Key::Volume(active)) {
        Ok(_) => false,
        Err(StoreError::Absent) => lay,
        Err(error) => return Err(shown("volume record", &error)),
    };
    if laid {
        let layout = floor_layout().ok_or("the laid volume record's layout")?;
        let written = (reconciler
            .provision(
                shard,
                active,
                layout,
                crate::failover::records::Reach::Shared,
            )
            .map(drop))
        .and_then(|()| reconciler.record_attach(active, owner, ERA).map(drop));
        written.map_err(|error| shown("laid volume record", &error))?;
    }
    let standby = owner.get().checked_add(1);
    let standby = standby.and_then(crate::failover::records::Host::new);
    let standby = standby.ok_or("a host beside the store's owner")?;
    let binding = Binding {
        instance: InstanceId::new(successor).ok_or("the successor's instance ID")?,
        unbound: &[],
        listing: None,
        stated: &[],
    };
    let bounds = Bounds::new(2, 1, 10_000_000, 10, 100_000, 0);
    let bounds = bounds.map_err(|error| shown("bounds", &error))?;
    let gate = StandbyGate::qualified();
    let answer = reconciler.record_standby(&gate, shard, active, standby, ERA, &bounds, &binding);
    Ok(Asked {
        answer: answer.map(drop),
        laid,
        reach: record.reach.word(),
    })
}

pub(super) fn standby_refused(state: &Path, words: (&str, &str)) -> Result<bool, String> {
    let (successor, _) = words;
    let asked = asked_standby(state, words, true)?;
    match asked.answer {
        Err(ReconcileError::SingleReach) => Ok(asked.laid),
        Ok(()) => Err(format!(
            "the product took the standby of {successor}: the store's shard record is of {} reach",
            asked.reach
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

fn silence(dir: &Path, listening: Listening<'_>, silent: bool) -> Result<Option<Silent>, String> {
    Ok(match silent {
        false => None,
        true if listening(dir)? => Some(Silent::Unanswered),
        true => Some(Silent::Ended),
    })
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
    let _said = Deferred::begin();
    let admitted = match locked(base, "refused") {
        Ok(admitted) => admitted,
        Err(exit) => return exit,
    };
    let taken = refusal(var).and_then(|words| {
        let workload = exercise.snapshot()?;
        let (pattern, _) = exercise.shaped(&workload, None)?;
        let (last, opening) = last_open(&exercise, &workload)?;
        if matches!(opening.composition, Composition::Cache { .. }) {
            let name = record_name("open", last);
            return Err(format!(
                "{name} is an open of the gated owner, whose check takes no record of a refused successor"
            ));
        }
        let attached = super::super::cell::binding::attached_volume(dir)?;
        if attached.as_deref() != Some(words.volume.as_str()) {
            let name = Reader::name(VOLUME);
            return Err(format!(
                "{name}: the volume of attached reach that the state directory's mappings record names"
            ));
        }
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
    let (last_acknowledged, _, ledger) = match acknowledged(dir, &exercise, Book::open) {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let first = ledger.and_then(|(ledger, book)| Some((*filled(&ledger).first()?, book)));
    let Some(((key, version), mut book)) = first else {
        return usage("the ledger holds no fill to ask the former owner for");
    };
    let name = record_name(KIND, last);
    match state::read(dir, &name) {
        Ok(None) => {}
        Ok(Some(_)) => return usage(&format!("{name} already stands")),
        Err(error) => return failed(&format!("{name}: {:?}", error.kind())),
    }
    let class = pattern.class(key);
    let ahead = (book.room(Op::Fill, key, version, session))
        .and_then(|()| standby_refused(dir, (&words.successor, &words.volume)))
        .and_then(|laid| match listening(dir)? {
            true => Ok(laid),
            false => Err("nobody listens at the owner's socket".to_owned()),
        })
        .and_then(|laid| {
            let mut call = connect(&exercise, &pattern, &opening)?;
            let get = Request {
                op: Op::Get,
                key,
                version: 0,
                class,
            };
            let reply = call.call(get)?;
            sessioned(&reply, session)?;
            match &reply.replied {
                Replied::Hit {
                    bytes,
                    judged_error: false,
                    ..
                } if pattern.intact(key, version, bytes) => Ok((laid, call)),
                Replied::Miss if opening.open == Opened::Cold => Ok((laid, call)),
                other => Err(format!(
                    "the owner does not hold key {key} at version {version} ahead of the fill: it answers {}",
                    outcome(Op::Get, other).word()
                )),
            }
        });
    let (laid, call) = match ahead {
        Ok(ahead) => ahead,
        Err(why) => return failed(&why),
    };
    let probe = Probe {
        key,
        version,
        seq: None,
    };
    let record = Record {
        run: base.run.clone(),
        cycle: base.cycle,
        former: (words.former, session),
        successor: (words.successor, None),
        last_acknowledged,
        invalidated: Vec::new(),
        excluded: Excluded::Refused {
            asked: words.asked.clone(),
            volume: words.volume.clone(),
            laid,
            probe,
        },
        replies: Vec::new(),
        silent: None,
        former_end: None,
        former_end_refused: None,
    };
    match state::lodged_first(dir, &name, record.line().as_bytes()) {
        Ok(()) => {}
        Err(error) if state::replaced(&error) => return usage(&format!("{name} already stands")),
        Err(error) => return failed(&format!("{name}: {:?}", error.kind())),
    }
    let mut seq = None;
    let mut served = |op: Op, reply: &Reply| {
        sessioned(reply, session)?;
        let read = outcome(op, &reply.replied);
        match &reply.replied {
            Replied::Acked if read == Outcome::Acked => {
                seq = Some(book.append(Op::Fill, key, version, session)?.seq);
                Ok(read)
            }
            Replied::Hit { bytes, .. }
                if read == Outcome::Hit && !pattern.intact(key, version, bytes) =>
            {
                Ok(Outcome::Mismatched)
            }
            _ => Ok(read),
        }
    };
    let answered = asked(call, &pattern, (key, version), &mut served)
        .and_then(|(replies, silent)| Ok((replies, silence(dir, listening, silent)?)));
    let (replies, silent) = match answered {
        Ok(asked) => asked,
        Err(why) => return failed(&why),
    };
    let record = Record {
        excluded: Excluded::Refused {
            asked: words.asked,
            volume: words.volume,
            laid,
            probe: Probe { seq, ..probe },
        },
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

/// `of_start` holds the boundary record to the cycle of `base` and to its last start `last`, which was given `form`: a
/// record that an earlier launch left under one ordinal and one session with it is of another start.
fn of_start(record: &Record, base: &Base, last: u64, form: Option<Form>) -> bool {
    let cycle = (record.run.as_str(), record.cycle) == (base.run.as_str(), base.cycle);
    let start = match &record.excluded {
        Excluded::Preempt(preempt) => {
            let started = launched(&base.state, last);
            form.is_some_and(|form| form.word() == preempt.form)
                && (preempt.ordinal, Some(&preempt.started)) == (last, started.as_ref())
        }
        Excluded::Listing { .. } | Excluded::Refused { .. } => form.is_none(),
    };
    cycle && start
}

fn unprobed(record: Record, session: u64, opened: u64) -> Result<Record, String> {
    let own = boundary::instance().is_some_and(|cell| cell == record.former.0);
    let why = if !record.taken_over() {
        "it states a refused successor, which takes no probe"
    } else if !own {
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
    let _said = Deferred::begin();
    let admitted = match locked(base, "probe") {
        Ok(admitted) => admitted,
        Err(exit) => return exit,
    };
    let taken = Reader(var).number(SESSION).and_then(|session| {
        let form = Form::read(var)?;
        let workload = exercise.snapshot()?;
        let (pattern, _) = exercise.shaped(&workload, None)?;
        let (last, opening) = last_open(&exercise, &workload)?;
        takeover::matched(base, last, form)?;
        let name = record_name(KIND, last);
        let read = state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()));
        let text = read?.ok_or_else(|| format!("{name} does not stand: mark has not run"))?;
        let record = Record::parse(&text).map_err(|why| format!("{name}: {why}"))?;
        if !of_start(&record, base, last, form) {
            return Err(format!(
                "{name} is of another cycle or start than start {last}"
            ));
        }
        let record = unprobed(record, session, accepted(last, &opening)?)?;
        Ok((pattern, last, opening, record, session))
    });
    let (pattern, last, opening, record, session) = match taken {
        Ok(taken) => taken,
        Err(why) => return usage(&why),
    };
    // A preempt's boundary is a length of the ledger, so a row behind it that has no line feed is an act that no cut may hide.
    let open = match &record.excluded {
        Excluded::Preempt(_) => Book::whole,
        _ => Book::open,
    };
    let ledger = match open(dir, &exercise.header()) {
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
    // `ledger` holds the ledger lock until the final publication. Each writer of a cycle appends under that lock and no
    // command puts another file at the name, so the length and digest read here match the ledger file at every publication.
    // In the record of a preempt the same read holds the bytes of `pending`.
    let path = dir.join(LEDGER);
    let read = match &record.excluded {
        Excluded::Preempt(preempt) => opened(&path, &preempt.pending),
        _ => boundary::closed(&path).map(|closed| (None, closed)),
    };
    let (rows, closed) = match read {
        Ok(read) => read,
        Err(error) => return failed(&format!("the ledger: {:?}", error.kind())),
    };
    if let (Excluded::Preempt(_), Some((ledger, _))) = (&record.excluded, &ledger) {
        if rows != marked.map_or(Some(0), |last| last.checked_add(1)) {
            return usage(
                "the ledger does not open with the reading that the boundary record states",
            );
        }
        if let Err(why) = record.stated(ledger) {
            return usage(&why);
        }
    }
    let name = record_name(KIND, last);
    let publish = |replies, silent, (former_end, former_end_refused)| {
        let mut probed = Record {
            successor: (record.successor.0.clone(), Some(session)),
            replies,
            silent,
            former_end,
            former_end_refused,
            ..record.clone()
        };
        if let Some(ledger) = probed.excluded.closed_mut() {
            *ledger = Some(closed.clone());
        }
        let line = probed.line();
        let publish = || state::publish(dir, &name, line.as_bytes());
        // The lifecycle lock keeps each command that writes this name out until the last publication, so the second one
        // replaces no record of theirs. An entry that another writer put there stays, where the first one saw it.
        let published = publish().or_else(|error| match state::replaced(&error) {
            true => Err(error),
            false => publish(),
        });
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
    let mut read = |op: Op, reply: &Reply| Ok(recorded(op, &reply.replied));
    let asked = call.and_then(|call| match call {
        Some(call) => publish(
            Vec::new(),
            Some(Silent::Unanswered),
            (record.former_end.clone(), None),
        )
        .and_then(|_| asked(call, &pattern, key, &mut read)),
        None => Ok((Vec::new(), true)),
    });
    let (replies, silent) = match asked {
        Ok(asked) => asked,
        Err(why) => return failed(&why),
    };
    let looked = silent.then(|| listening(dir));
    // An owner that listened and gave no reply did not end ahead of `probe`: whether an ask took effect is open, so a
    // preempt's record does not state that silence as an end.
    let left = heard == Ok(true) && matches!(record.excluded, Excluded::Preempt(_));
    // When the second look fails after the pending publication, the final record keeps `Silent::Unanswered` and
    // includes the received replies. `probing` reports the look's failure if `publish` succeeds and the
    // publication failure otherwise.
    let (silent, unseen) = match looked {
        None => (None, None),
        Some(Ok(true)) => (Some(Silent::Unanswered), None),
        Some(Ok(false)) if left => (Some(Silent::Unanswered), None),
        Some(Ok(false)) => (Some(Silent::Ended), None),
        Some(Err(why)) if pending => (Some(Silent::Unanswered), Some(why)),
        Some(Err(why)) => return failed(&why),
    };
    // The former's end is read only where nobody listened at either look, so it is the end of an owner
    // that this probe asked nothing. A preempt's record states the end once it is known, whoever answered.
    // Behind a detach an end of another launch is no end of the start, as an end of another start is none.
    let former_end = match (&record.excluded, &heard, silent) {
        (Excluded::Preempt(_), ..) if record.former_end.is_some() => Ok(record.former_end.clone()),
        (Excluded::Preempt(_), ..) => former_ended(base, last),
        (_, Ok(false), Some(Silent::Ended)) => {
            former_end(base, last).map(|end| end.and_then(Result::ok))
        }
        _ => Ok(None),
    };
    // A read of the end that fails behind the pending publication keeps the replies that came: they are published with no
    // end, and the failure is told behind them. A preempt's record then states that the reading was refused, and why: the
    // two replies alone would pass the check of the second host, which sees no exit of this command.
    let (former_end, unread) = match former_end {
        Ok(former_end) => (former_end, None),
        Err(why) if pending => (None, Some(why)),
        Err(why) => return failed(&why),
    };
    let preempted = matches!(record.excluded, Excluded::Preempt(_));
    let refused = unread.as_deref().filter(|_| preempted).map(|why| {
        let cut = (0..=why.len().min(CAUSE_LIMIT)).rev();
        let end = cut.into_iter().find(|at| why.is_char_boundary(*at));
        why[..end.unwrap_or(0)].to_owned()
    });
    let published = publish(replies, silent, (former_end, refused));
    drop((ledger, admitted, hold));
    match (published, unseen.or(unread)) {
        (Ok(line), None) => printed(out, &line),
        (Ok(_), Some(why)) | (Err(why), _) => failed(&why),
    }
}

/// What an end record states of the former: the cause or none, and its modification time in whole seconds.
type FormerEnd = (Option<String>, String);

/// `former_end` is what the end record of the start `last` states, and `None` where no end record of that start stands.
/// The `Err` within is an end of another launch than the open record of that start states, with the words that name it.
/// `mark` and `probe`, behind a preempt and behind a detach, take an end behind this one comparison, so neither takes such
/// an end for the start's own: an ordinal and a session can repeat in a restored directory.
///
/// Limit: an end that names no launch, as an owner of an earlier build leaves one, is taken by its ordinal alone.
fn former_end(base: &Base, last: u64) -> Result<Option<Result<FormerEnd, String>>, String> {
    let Some((cause, launch, written)) = ended(&base.state, last, base)? else {
        return Ok(None);
    };
    let at = dated(written).ok_or("the end record's modification time is unread")?;
    if launch.is_some() && launch != opened_launch(&base.state, last, base)? {
        let name = record_name("end", last);
        return Ok(Some(Err(format!(
            "{name} is of another launch than the open record of start {last}"
        ))));
    }
    Ok(Some(Ok((cause, at))))
}

/// `former_ended` is [`former_end`] of the start `last`, with an error for an entry at the end record's name that is none of
/// that start: read as no end it would leave a boundary that no second `mark` mends. An end that names another launch than
/// the start's open record is none of that start: an entry that stands at the name keeps the start's own end out.
pub(super) fn former_ended(base: &Base, last: u64) -> Result<Option<FormerEnd>, String> {
    let name = record_name("end", last);
    let end = || former_end(base, last)?.transpose();
    if let Some(end) = end()? {
        return Ok(Some(end));
    }
    match stands(std::fs::symlink_metadata(base.state.join(&name))) {
        // The record can have come behind the first read.
        Ok(true) => end()?
            .map(Some)
            .ok_or_else(|| format!("{name} is no end record of start {last}")),
        Ok(false) => Ok(None),
        Err(error) => Err(format!("{name}: {:?}", error.kind())),
    }
}

/// `stands` is whether the look at a name found an entry. Every failure of it but an absent name is handed on.
pub(super) fn stands<T>(look: std::io::Result<T>) -> std::io::Result<bool> {
    match look {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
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
        (
            Op::Get,
            Replied::Hit {
                judged_error: false,
                ..
            },
        ) => Outcome::Hit,
        _ => outcome(op, replied),
    }
}

fn asked<C: Call>(
    mut call: C,
    pattern: &Pattern,
    (key, version): (u64, u64),
    judge: Judge<'_>,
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
            Ok(reply) => replies.push((op, judge(op, &reply)?)),
            Err(why) if replies.is_empty() && !unanswered(&why) => return Err(why),
            Err(_) => return Ok((replies, true)),
        }
    }
    Ok((replies, false))
}
