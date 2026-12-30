//! `mark` records the takeover boundary on the former owner's host; `probe` queries the former owner.
//!
//! `KESTRIKE_CELL_TAKEOVER` gives both the form of the former's start. With `foreign` or `refused` the former stayed
//! attached: the boundary is the last ledger line at the former's answer to `pending`, by that record's length and
//! SHA-256, and no instant of a detach is taken. With no word it is the ledger's last line behind the provider's detach.

use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::super::cell::binding::{Host, OwnerLock};
use super::super::cell::boundary::{
    self, BOUNDARY, Excluded, Last, PROVIDER_CODE, Probe, Record, Silent, celled, instant,
};
use super::super::cell::channel::{Call, Replied, Reply, outcome};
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
use super::super::cell::rules::{Composition, Opening};
use super::super::cell::said::Deferred;
use super::super::cell::state;
use super::super::cell::tools::Printed;
use super::commands::usage;
use super::crash::{filled, sessioned};
use super::takeover::{self, Form};
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::Bounds;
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

/// What `mark` is given: the two cells, and the detach's instants, which a preempt has none of.
pub(super) struct Words {
    former: String,
    successor: String,
    detach: Option<Detach>,
}

/// A detach's ask and return, and the instants of the two listings behind it.
type Detach = (String, String, [String; 2]);

fn named(short: &str, holds: bool) -> Result<(), String> {
    holds.then_some(()).ok_or_else(|| Reader::name(short))
}

/// `preempting` is the form of a takeover on a made mark that `var` names, or `None` for a takeover behind a detach.
///
/// # Errors
///
/// [`Form::read`]'s, and the variable for `self`, whose cycle has one host and no boundary between two.
fn preempting(var: Var<'_>) -> Result<Option<Form>, String> {
    let rule = "the successor of this form is the former's own host, and the two share one state directory";
    match Form::read(var)? {
        Some(Form::Own) => Err(Reader::refused(takeover::TAKEOVER, Form::Own.word(), rule)),
        form => Ok(form),
    }
}

pub(super) fn words(var: Var<'_>, preempt: bool) -> Result<Words, String> {
    let reader = Reader(var);
    let formed = |short: &str, form: fn(&str) -> bool| {
        let word = reader.text(short)?;
        named(short, form(&word)).map(|()| word)
    };
    let (former, successor) = (formed(FORMER, celled)?, formed(SUCCESSOR, celled)?);
    named(SUCCESSOR, former != successor)?;
    let detach = match preempt {
        true => {
            let rule = "unset: the former stayed attached behind the mark of a preempt";
            for short in [ASKED, DETACHED, LISTED[0], LISTED[1]] {
                if let Some(word) = reader.set(short)? {
                    return Err(Reader::refused(short, &word, rule));
                }
            }
            None
        }
        false => {
            let (asked, detached) = (formed(ASKED, instant)?, formed(DETACHED, instant)?);
            named(DETACHED, asked <= detached)?;
            let at = [formed(LISTED[0], instant)?, formed(LISTED[1], instant)?];
            named(LISTED[0], detached < at[0])?;
            named(LISTED[1], at[0] < at[1])?;
            Some((asked, detached, at))
        }
    };
    if boundary::instance().as_deref() != Some(former.as_str()) {
        let name = Reader::name(FORMER);
        return Err(format!("{name}: it is this host's own instance ID"));
    }
    Ok(Words {
        former,
        successor,
        detach,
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
            marking(var, &exercise, (0, exercise.base.bytes), seen, &mut Printed)
        }
        Err(why) => usage(&why),
    }
}

pub(super) fn marking(
    var: Var<'_>,
    exercise: &Exercise,
    (owner, bound): (u32, u64),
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
    let taken = preempting(var).and_then(|form| {
        let words = words(var, form.is_some())?;
        let (last, opening) = last_open(&exercise, &exercise.snapshot()?)?;
        takeover::matched(base, last, form)?;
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
    let read = match acknowledged(dir, &exercise) {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let stated = match words.detach {
        Some((asked, detached, at)) => {
            let marked = dated(now).ok_or("the wall clock".to_owned());
            marked.and_then(|marked| {
                let listened = listening(dir)?;
                let excluded = Excluded::Listing {
                    asked,
                    detached,
                    at,
                    marked,
                    listened,
                    ledger: None,
                };
                Ok((read, excluded))
            })
        }
        None => begun(read, dir, (base, last, bound)).and_then(|(read, pending, ledger)| {
            let listened = listening(dir)?;
            let excluded = Excluded::Preempt {
                listened,
                pending,
                ledger,
            };
            Ok((read, excluded))
        }),
    };
    let ((last_acknowledged, invalidated, book), excluded) = match stated {
        Ok(stated) => stated,
        Err(why) => return failed(&why),
    };
    let record = Record {
        run: base.run.clone(),
        cycle: base.cycle,
        former: (words.former, session),
        successor: (words.successor, None),
        last_acknowledged,
        invalidated,
        excluded,
        replies: Vec::new(),
        silent: None,
        former_end: None,
    };
    let (name, line) = (record_name(KIND, last), record.line());
    let most = state::TEXT_LIMIT - PROBE_ROOM;
    if line.len() > most {
        let (bytes, lines) = (line.len(), record.invalidated.len());
        return failed(&format!(
            "{name}: {lines} invalidations take {bytes} bytes, more than the {most} that leave a probe its room"
        ));
    }
    let published = state::lodged_first(dir, &name, line.as_bytes());
    drop((book, admitted, hold));
    match published {
        Ok(()) => printed(out, &line),
        Err(error) if state::replaced(&error) => usage(&format!("{name} already stands")),
        Err(error) => failed(&format!("{name}: {:?}", error.kind())),
    }
}

type Acknowledged = (Option<Last>, Vec<(u64, u64)>, Option<(Ledger, Book)>);

type Closed = (u64, String);

/// `begun` cuts what `mark` read of the ledger to the lines that stood when the pending record of the start `last`
/// answered its last ask. It returns that reading with the length and SHA-256 of those lines and of the whole file.
/// `bound` is the owner's byte bound, below which that record's extents lie.
///
/// # Errors
///
/// [`takeover::answered`]'s and [`boundary::begun`]'s, no ledger, and a file whose bytes are not the rendered rows.
fn begun(
    (marked, _, book): Acknowledged,
    dir: &Path,
    (base, last, bound): (&Base, u64, u64),
) -> Result<(Acknowledged, Closed, Closed), String> {
    let pending = takeover::answered(base, last, bound)?;
    let (ledger, book) = book.ok_or("the cycle holds no ledger")?;
    let (line, whole) = boundary::begun(&ledger, &pending)?;
    let read = boundary::closed(&dir.join(LEDGER));
    if read.map_err(|error| format!("the ledger: {:?}", error.kind()))? != whole {
        return Err(
            "the ledger's file holds other bytes than the rows its writer renders".to_owned(),
        );
    }
    let mut ahead = ledger.clone();
    let lines = line.and_then(|seq| usize::try_from(seq).ok()?.checked_add(1));
    ahead.lines.truncate(lines.unwrap_or(0));
    let at = marked.map(|last| last.at);
    let last = ahead.lines.last().zip(at).map(|(line, at)| Last {
        seq: line.seq,
        key: line.key,
        at,
    });
    let read = (last, invalidations(&ahead), Some((ledger, book)));
    Ok((read, pending, whole))
}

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
    let (last_acknowledged, _, ledger) = match acknowledged(dir, &exercise) {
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
        let form = preempting(var)?;
        let workload = exercise.snapshot()?;
        let (pattern, _) = exercise.shaped(&workload, None)?;
        let (last, opening) = last_open(&exercise, &workload)?;
        takeover::matched(base, last, form)?;
        let name = record_name(KIND, last);
        let read = state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()));
        let text = read?.ok_or_else(|| format!("{name} does not stand: mark has not run"))?;
        let record = Record::parse(&text).map_err(|why| format!("{name}: {why}"))?;
        if matches!(record.excluded, Excluded::Preempt { .. }) != form.is_some() {
            return Err(format!(
                "{name}: its excluded_by is another than the takeover's word gives"
            ));
        }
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
        let mut probed = Record {
            successor: (record.successor.0.clone(), Some(session)),
            replies,
            silent,
            former_end,
            ..record.clone()
        };
        if let Excluded::Listing { ledger, .. } = &mut probed.excluded {
            *ledger = Some(closed.clone());
        }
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
    let mut read = |op: Op, reply: &Reply| Ok(recorded(op, &reply.replied));
    let asked = call.and_then(|call| match call {
        Some(call) => publish(Vec::new(), Some(Silent::Unanswered), None)
            .and_then(|_| asked(call, &pattern, key, &mut read)),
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
