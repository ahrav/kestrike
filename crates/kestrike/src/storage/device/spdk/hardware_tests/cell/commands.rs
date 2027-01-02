#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::command_unit_test! { $($test)* } };
}

use std::io::{BufRead, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use super::super::AbortOnUnwind;
use super::binding::{Binder, Host, Manifest, OwnerLock, Recorded};
use super::channel::{Call, Remote, SOCKET, dial};
use super::device::{
    Spdk, Teardown, authorities, cell_arena, finish, held_dir, no_iommu_allowed, reported,
    state_of, unbound,
};
use super::exercise::{
    CHECK_RESERVE, FILL_RESERVE, OWNER_REMAINDER, OWNER_RESERVE, START_RESERVE, reserved,
};
use super::exercise::{
    DISK, Ended, Exercise, OWNED, Scene, USAGE, blank_book, caused_end_record, clean, composed,
    end_record, end_status, identity_serial, in_host_time, last_start, last_start_of_all,
    open_record, open_row, opening, ordinals, record_name, serial_held, serial_named, serve,
    start_reading, start_record, started, successor_pattern, tenure_record, unopened,
};
use super::extend::Extending;
use super::inputs::{Base, Launch, Reader};
use super::ledger::{
    BOUNDS, Book, HEADER_BOUND, Header, LEDGER, Ledger, Link, MAX_LEDGER, UNENDED, Unread, streamed,
};
use super::measure::{
    Admitted, Ahead, IDENTITY_UNSYNCED, Left, MARK_PAUSE, NO_END, NodeRead, NodeResolved,
    ReadDeadline, Reads, ReleaseReadError, Standing, Steps, Stopped, Untenured, WHOLE_READ,
    bind_by, carried, clock_us, collides, custody_begun, custody_ended, handed_back, handed_serial,
    held_to, inside, kernel_node, kernel_read, mark_written, marked, pause_node, placed,
    poll_slice, read_within, released_then, reused_under, state_rule, tagged, unrecorded_read,
};
use super::owner::{
    Attach, Cut, ENGINE_BUDGET, FORM, OpenRecord, Opened, Refused, Shape, Storages, Turn, cpus,
    open, opened_row, startable,
};
use super::pattern::Pattern;
#[cfg(test)]
use super::record::Released;
use super::rules::{Boundary, Case, Event, Opening, Peer};
use super::state;
use super::tools::{
    Clock, Printed, PrintedWithin, children_awaited, limits_as_errors, sha256_of, window,
};
use super::units::{
    OWNER_CASE, POLL, Runner, Systemd, Units, Unlaunched, awaited, beside_refused, cased_words,
    digest_formed, ended, loaded_another, none_above, prefix, ready_name, ready_record, stop_exit,
    stop_timeout_ms, unit_name,
};
use crate::net::serving::Serving;
use crate::storage::os::clock_ticks;
use crate::storage::test_platform::TestPlatform;

const ORDINAL: &str = "ORDINAL";
/// The unit variable that carries the SHA-256 of the workload snapshot `start` chose the owner by.
const CHOSEN: &str = "WORKLOAD_SHA256";
const IMAGE: &str = "IMAGE_SHA256";
const WITHHELD: [&str; 4] = [
    "EVENT",
    "PEER_OPEN",
    "PEER_LEDGER",
    super::boundary::BOUNDARY,
];
const ARM: &str = "ARM";
/// The variable whose one value, [`IN_SERVICE`], names the launch that [`in_service`] admits.
pub(crate) const EXERCISE: &str = "EXERCISE";
pub(crate) const IN_SERVICE: &str = "volume-in-service";
const LAUNCHED: [&str; 2] = ["LAUNCH", "STATE_ID"];
/// `submitted` sets `NO_IOMMU` to `1` in the unit's environment when `no_iommu_allowed()` returns true.
const NO_IOMMU: &str = "KESTRIKE_ALLOW_NO_IOMMU";
const PASSED: [&str; 10] = [
    "RUN",
    "CYCLE",
    "DEVICE",
    "BYTES",
    "STATE",
    "LIMIT_S",
    "WC_MANIFEST",
    "WORKLOAD",
    "SEED",
    "KEYS",
];

pub(crate) type Var<'v> = &'v dyn Fn(&str) -> Option<std::ffi::OsString>;
pub(crate) type Publish<'p> = &'p mut dyn FnMut(&Path, &str, &[u8], Put) -> std::io::Result<()>;

/// A caller's witness that the cycle's first tenure was held ahead of its open: it is handed the exercise, with
/// the state directory the check holds, and the judged start, and reads true where the caller's own records of
/// that directory show that the cycle's first tenure was held ahead of its open and left no open record, and
/// that no start between it and the judged one entered a tenure. The judged start's
/// open is then the cycle's first. A `fill` connects only behind an open record, and the exercise's steps send
/// none behind that open.
pub(crate) type Unfilled<'p> = &'p dyn Fn(&Exercise, u64) -> bool;

/// The sixth argument of [`checked`]: the caller's publisher of the check report, or none, and for a caller
/// that publishes a report behind its own judgment the place where `checked` leaves the ledger's hold and the place
/// where it leaves the boundary record that it judged by. An
/// `Option` of a [`Publish`] is a seam that keeps no hold: for a caller that hands `None` or
/// `Some(publisher)` the ledger's lock is let go as `checked` returns. A caller whose records can show a
/// cycle whose first tenure was held ahead of its open hands its witness of that, an [`Unfilled`]: the gated
/// check is that caller, and the constructor `Seam::unfilled` is compiled with it, for the test build alone.
/// Every other seam holds none.
pub(crate) struct Seam<'p> {
    publisher: Option<Publish<'p>>,
    kept: Option<&'p mut Option<(Ledger, Book)>>,
    marked: Option<&'p mut Option<super::boundary::Record>>,
    unfilled: Option<Unfilled<'p>>,
}

impl<'p> From<Option<Publish<'p>>> for Seam<'p> {
    fn from(publisher: Option<Publish<'p>>) -> Self {
        Self {
            publisher,
            kept: None,
            marked: None,
            unfilled: None,
        }
    }
}

impl<'p> Seam<'p> {
    /// The seam of a caller that publishes the report under the ledger's lock: `checked` hands `publisher` the
    /// report and, where it exits 0, leaves in `kept` the ledger as it read it under the lock, ahead of its
    /// judgment, with the `Book` that holds that lock. The rows that the judgment itself appended, one for
    /// each refill that its owner acknowledged, stand in the file and not in that ledger. The lock is the
    /// caller's from there: no other command opens the ledger until the caller drops the `Book`. Where
    /// `checked` exits above 0 it leaves `kept` as it stood and lets the lock go as it returns.
    pub(crate) fn keeping(publisher: Publish<'p>, kept: &'p mut Option<(Ledger, Book)>) -> Self {
        Self {
            publisher: Some(publisher),
            kept: Some(kept),
            marked: None,
            unfilled: None,
        }
    }

    /// `stating` has `checked` leave in `marked`, where it exits 0, the boundary record as it read it for its own rules, or
    /// `None` for a check that was given none. A caller whose further rules judge that record so judges the one that the
    /// standing verdict rests on, whatever stands at its path by then.
    #[cfg(test)]
    pub(crate) fn stating(self, marked: &'p mut Option<super::boundary::Record>) -> Self {
        Self {
            marked: Some(marked),
            ..self
        }
    }

    /// The seam of a caller that hands no publisher and keeps no hold, with `held`, its witness of a cycle
    /// whose first tenure was held ahead of its open: `checked` asks it only behind a warm or cold open with no
    /// pattern record, under no event and beside no takeover boundary that inherits a former owner's ledger
    /// ([`unsent`]).
    #[cfg(test)]
    pub(crate) fn unfilled(held: Unfilled<'p>) -> Self {
        Self {
            unfilled: Some(held),
            ..Self::from(None)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Put {
    /// The write renames the record into place, as `state::publish` does.
    Replacing,
    /// The write links the record at a vacant name, as `state::lodged_first` does.
    First,
}

pub(crate) fn put(dir: &Path, name: &str, bytes: &[u8], form: Put) -> std::io::Result<()> {
    match form {
        Put::Replacing => state::publish(dir, name, bytes),
        Put::First => state::lodged_first(dir, name, bytes),
    }
}

pub(crate) fn closed(why: &str, usage: &str) -> String {
    let reason = why.lines().next().unwrap_or_default();
    format!("{why}\n{usage}\ncell: refused with 2: {reason}")
}

pub(crate) fn usage(why: &str) -> i32 {
    told(format_args!("{}", closed(why, USAGE)));
    2
}

fn failed(why: &str) -> i32 {
    told(format_args!("{why}"));
    1
}

#[cfg(test)]
pub(crate) fn exited(exit: i32, why: &str) -> i32 {
    match exit {
        1 => failed(why),
        _ => usage(why),
    }
}

/// `told` lets its caller continue after a write or flush error of the error stream. Each diagnostic between an
/// unproven driver stop and the owner's hold goes through `told`, so the owner reaches the hold.
pub(crate) fn told(line: std::fmt::Arguments<'_>) {
    super::said::said(format_args!("cell: {line}"));
}

const NOT_ROOT: &str = "the command runs as root";
const NOT_HOST_PID: &str = "the command runs in the host's PID namespace";

enum StatePath {
    UnitEnvironment,
    Recovery,
}

pub(crate) fn ruled_by(base: &Base, owner: u32) -> Result<(), String> {
    state_path_ruled(base, owner, StatePath::UnitEnvironment)
}

fn state_path_ruled(base: &Base, owner: u32, form: StatePath) -> Result<(), String> {
    let stated = |why: String| format!("{}: {why}", Reader::name("STATE"));
    let spelled: std::path::PathBuf = base.state.components().collect();
    if spelled.as_os_str() != base.state.as_os_str() {
        return Err(stated("a path spelled as its components".to_owned()));
    }
    if base
        .state
        .components()
        .any(|part| part == std::path::Component::ParentDir)
    {
        return Err(stated("a path with no parent step".to_owned()));
    }
    let text = (base.state.to_str())
        .filter(|text| !text.chars().any(char::is_whitespace))
        .ok_or_else(|| stated("a path of UTF-8 text with no white space".to_owned()))?;
    if let (StatePath::UnitEnvironment, Some(class)) = (&form, unpassable(text)) {
        return Err(stated(format!("a path with no {class}")));
    }
    state_rule(&base.state, owner).map_err(stated)?;
    if !placed(&base.state) {
        return Err(stated("a directory outside /run".to_owned()));
    }
    super::binding::private_state_dir(&base.state, owner)
        .map_err(|shared| stated(format!("{} is writable by another user", shared.display())))
}

fn noncharacter(ch: char) -> bool {
    let point = u32::from(ch);
    matches!(point, 0xfdd0..=0xfdef) || matches!(point & 0xffff, 0xfffe | 0xffff)
}

fn unpassable(text: &str) -> Option<&'static str> {
    if text.chars().any(char::is_control) {
        return Some("control character");
    }
    (text.chars().any(noncharacter)).then_some("Unicode noncharacter")
}

pub(crate) fn passable(env: &[(String, String)]) -> Result<(), String> {
    let refused = (env.iter()).find_map(|(name, value)| Some((name, unpassable(value)?)));
    match refused {
        Some((name, class)) => Err(format!("{name}: a value with no {class}")),
        None => Ok(()),
    }
}

#[cfg(test)]
thread_local! {
    /// What [`caller_ruled`] takes on the calling thread for the host's own answer to whether the command
    /// runs in the initial PID namespace, or `None` for that answer. A case that runs a command whole, its
    /// admission of the caller included, states it: the kernel gives the initial PID namespace one inode
    /// number, which no fixture directory holds, and a case's process may stand in another namespace.
    pub(crate) static IN_HOST_PID: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

fn caller_ruled((euid, host): (u32, &Host)) -> Result<(), String> {
    if euid != 0 {
        return Err(NOT_ROOT.to_owned());
    }
    let hosted = host.in_initial_pid_namespace().is_ok_and(|own| own);
    #[cfg(test)]
    let hosted = IN_HOST_PID.get().unwrap_or(hosted);
    if !hosted {
        return Err(NOT_HOST_PID.to_owned());
    }
    Ok(())
}

/// Requires effective UID 0 in the initial PID namespace before reading `base.state`.
pub(crate) fn ruled(base: &Base, owner: u32, caller: (u32, &Host)) -> Result<(), String> {
    caller_ruled(caller)?;
    ruled_by(base, owner)
}

pub(crate) fn stated_as(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
) -> Result<Exercise, String> {
    let exercise = Exercise::read(var)?;
    ruled(&exercise.base, owner, caller)?;
    Ok(exercise)
}

fn commanded(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    body: impl FnOnce(Exercise) -> i32,
) -> i32 {
    match stated_as(var, (owner, caller)) {
        Ok(exercise) => body(exercise),
        Err(reason) => usage(&reason),
    }
}

/// `ceased` starts the `base.limit_s` window before it stops the unit of `ordinal` alone, and succeeds when the active
/// listing omits that unit.
pub(crate) fn ceased(
    units: &mut dyn Units,
    base: &Base,
    ordinal: u64,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Result<(), String> {
    let unit = unit_name(base, ordinal);
    let limit = window(clock, base.limit_s).ok_or("the clock")?;
    units.stop(&unit, limit)?;
    loop {
        let live = units.active(&prefix(base), limit)?;
        if !clock().is_some_and(|now| now < limit) {
            return Err(format!(
                "the unit {unit} was not seen ended inside the limit"
            ));
        }
        if !live.iter().any(|live| live.may_be(&unit)) {
            return Ok(());
        }
        std::thread::sleep(POLL);
    }
}

fn binder(base: &Base) -> Binder {
    Binder::new(Host::system(), base.state.clone())
}

/// `Owner` supplies the operations that `owner`, `start` and `stop` need beyond [`Steps`].
pub(crate) trait Owner: Steps {
    /// `admitted` checks the standing record under `lock` against `pair`, `serial` and, when given, `whole`.
    fn admitted(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, Refused>;

    fn case(&self) -> &'static str;

    fn passed(&self) -> Vec<(String, String)>;

    /// `read_names` lists the full names of all unit variables the kind's owner reads.
    fn read_names(&self) -> Vec<String>;

    fn recorded_serial(&self) -> Result<Option<String>, String>;

    /// `stated_volume` returns the volume name the bind will record when the kind can supply it in advance.
    #[cfg(test)]
    fn stated_volume(&self) -> Option<String> {
        None
    }

    /// `release_under` releases the device of `serial` under `lock`, which the caller holds, and checks the standing
    /// record against `whole` when given, as [`Steps::release`] does, with `left` as that release takes it.
    fn release_under(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String> {
        self.release_within(lock, serial, whole, left, NO_END)
    }

    fn release_within(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
        ahead: Ahead<'_>,
    ) -> Result<Recorded, String>;

    fn waits_behind_its_bind(&self) -> bool;
}

pub(crate) type Kind<'k> = &'k dyn Fn(Binder, Option<&str>) -> Result<Box<dyn Owner>, String>;

fn ebs(binder: Binder, _: Option<&str>) -> Result<Box<dyn Owner>, String> {
    Ok(Box::new(binder))
}

impl Owner for Binder {
    fn admitted(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, Refused> {
        super::binding::admitted_volume(lock, pair, serial, whole)
    }

    fn case(&self) -> &'static str {
        OWNER_CASE
    }

    fn passed(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    fn read_names(&self) -> Vec<String> {
        Vec::new()
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        super::binding::recorded_serial(Binder::state_dir(self))
    }

    fn release_within(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
        _: Ahead<'_>,
    ) -> Result<Recorded, String> {
        Binder::release_under(self, lock, serial, whole, left)
    }

    fn waits_behind_its_bind(&self) -> bool {
        false
    }
}

/// `unit_env` is the launch data `start` gives every kind's owner unit: each variable of `PASSED` that the starter
/// holds as UTF-8 text, then the start's ordinal and `workload_sha256`, the digest of the workload snapshot `start`
/// chose the owner by. The starter's event, peer, boundary and arm variables are not among them. `submitted` adds
/// the kind's own variables behind these, and the unit unsets each of the starter's variables named here that the
/// kind does not set.
pub(crate) fn unit_env(var: Var<'_>, ordinal: u64, workload_sha256: &str) -> Vec<(String, String)> {
    let mut env = passed_env(var);
    env.push((Reader::name(ORDINAL), ordinal.to_string()));
    env.push((Reader::name(CHOSEN), workload_sha256.to_owned()));
    env
}

fn passed_env(var: Var<'_>) -> Vec<(String, String)> {
    (PASSED.iter())
        .filter_map(|short| Some((Reader::name(short), Reader(var).set(short).ok()??)))
        .collect()
}

/// `passed_once` reads each `PASSED` variable from `var` once at call time. The returned closure reuses those results, including `None`, and delegates each other lookup to `var`.
pub(crate) fn passed_once(var: Var<'_>) -> impl Fn(&str) -> Option<std::ffi::OsString> + '_ {
    once_each(var, PASSED.map(Reader::name).to_vec())
}

/// `once_each` calls `var` once for each of `names`, in order. For one of those names the returned closure gives
/// that first result, including `None`; it hands every other name to `var`.
pub(crate) fn once_each(
    var: Var<'_>,
    names: Vec<String>,
) -> impl Fn(&str) -> Option<std::ffi::OsString> + '_ {
    let words: Vec<_> = names.iter().map(|name| var(name)).collect();
    move |asked| match names.iter().position(|name| name == asked) {
        Some(at) => words[at].clone(),
        None => var(asked),
    }
}

fn owned_names() -> impl Iterator<Item = String> {
    let cell = (PASSED.iter().chain(&WITHHELD)).chain([&ORDINAL, &CHOSEN, &IMAGE]);
    let cell = cell.chain(&LAUNCHED);
    cell.map(|short| Reader::name(short))
        .chain([NO_IOMMU.to_owned()])
}

pub(crate) fn kind_env(passed: Vec<(String, String)>) -> Vec<(String, String)> {
    let owned = |name: &str| {
        // The service manager splits an assignment at its first `=`.
        let key = name.split('=').next().unwrap_or(name);
        owned_names().any(|held| held == key)
    };
    passed
        .into_iter()
        .filter(|(name, _)| !owned(name))
        .collect()
}

/// `chosen` holds the owner to the workload `start` chose it by: `loaded`, the SHA-256 of the bytes the owner
/// admitted, equals the digest `start` passed as launch data. The owner calls it ahead of its entry, so a refusal
/// leaves the device, the owner file and the cycle's records as they stood.
///
/// # Errors
///
/// If `CHOSEN` holds a valid digest that differs from `loaded`, `chosen` returns an error naming the variable and identifying start `ordinal` as the start whose owner admitted a different workload.
pub(crate) fn chosen(var: Var<'_>, ordinal: u64, loaded: &str) -> Result<(), String> {
    let passed = Reader(var).text(CHOSEN)?;
    let rule = "64 lowercase hexadecimal digits";
    Reader::held(CHOSEN, &passed, rule, digest_formed(&passed))?;
    if passed != loaded {
        return Err(format!(
            "{}: the owner of start {ordinal} admitted another workload than start chose it by",
            Reader::name(CHOSEN)
        ));
    }
    Ok(())
}

pub(crate) fn same_image(
    var: Var<'_>,
    ordinal: u64,
    own: impl FnOnce() -> std::io::Result<String>,
) -> Result<(), String> {
    let passed = Reader(var).text(IMAGE)?;
    let rule = "64 lowercase hexadecimal digits";
    Reader::held(IMAGE, &passed, rule, digest_formed(&passed))?;
    let named = Reader::name(IMAGE);
    let own = own().map_err(|error| format!("{named}: the owner's image: {:?}", error.kind()))?;
    if passed != own {
        return Err(format!(
            "{named}: the owner of start {ordinal} runs another executable than start ran from"
        ));
    }
    Ok(())
}

/// `blank` rejects a ledger that already holds acts because each cycle's pattern is written once.
pub(crate) fn blank(dir: &Path, header: &Header) -> Result<(), String> {
    match Book::open(dir, header)? {
        Some((ledger, _)) if !ledger.lines.is_empty() => {
            Err("the ledger holds acts: a cycle's pattern is written once".to_owned())
        }
        _ => Ok(()),
    }
}

pub(crate) fn own_euid() -> u32 {
    // SAFETY: `geteuid` always returns the calling process's effective user ID.
    unsafe { libc::geteuid() }
}

/// `admitted_start` reads the start history under the owner lock before calling `probe` and returns the next start's
/// ordinal with the device and lock. It returns error code 1 when `admit` reports an unsynced identity record and code
/// 2 for all other errors.
pub(crate) fn admitted_start(
    base: &Base,
    owner: u32,
    probe: impl FnOnce(&OwnerLock) -> Result<super::measure::Device, String>,
) -> Result<(super::measure::Device, OwnerLock, u64), (i32, String)> {
    admitted_start_by(base, owner, probe, super::measure::claimed)
}

pub(crate) fn admitted_start_by(
    base: &Base,
    owner: u32,
    probe: impl FnOnce(&OwnerLock) -> Result<super::measure::Device, String>,
    claim: impl FnOnce(&Path, &str) -> Result<bool, super::measure::Unclaimed>,
) -> Result<(super::measure::Device, OwnerLock, u64), (i32, String)> {
    let mut next = None;
    let probe = |lock: &OwnerLock| {
        let read = history(base);
        let probed = match &read {
            Ok(_) => probe(lock),
            Err(broken) => Err(broken.clone()),
        };
        next = Some(read);
        probed
    };
    let admitted = super::measure::admit_by(base, owner, probe, claim);
    if let Some(Err(broken)) = &next {
        return Err((2, format!("{}: {broken}", Reader::name("STATE"))));
    }
    let Admitted { device, lock, left } = admitted.map_err(|why| (2, why))?;
    if let Some(left) = left {
        return Err((1, format!("{IDENTITY_UNSYNCED}: {left}")));
    }
    match next {
        Some(Ok(next)) => Ok((device, lock, next)),
        _ => Err((2, "the start history was not read".to_owned())),
    }
}

fn history(base: &Base) -> Result<u64, String> {
    let last = last_start(&base.state)
        .map_err(|error| format!("the start history: {:?}", error.kind()))?;
    super::units::none_above(&base.state, last)?;
    if last > 0 {
        started(&base.state, last, base)?;
    }
    last.checked_add(1)
        .ok_or_else(|| "the cycle's starts are past u64".to_owned())
}

/// `stop`'s step for the mappings file it reads under the owner lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Settle {
    /// A binding from the current boot requires a release attempt.
    Release,
    /// When the mappings file is missing or belongs to an earlier boot, `stop` reads the block node directly.
    Read,
    Refuse(String),
}

pub(crate) fn settle_step(held: Result<Option<bool>, String>) -> Settle {
    match held {
        Ok(Some(true)) => Settle::Release,
        Ok(Some(false) | None) => Settle::Read,
        Err(why) => Settle::Refuse(why),
    }
}

#[cfg(test)]
pub(crate) fn settle_of(dir: &Path, serial: &str, pair: Option<(String, String)>) -> Settle {
    settle_by(dir, serial, pair, &Host::system())
}

#[cfg(test)]
pub(crate) fn settle_by(
    dir: &Path,
    serial: &str,
    pair: Option<(String, String)>,
    kind: &dyn Reads,
) -> Settle {
    settle_held(dir, serial, pair, kind).0
}

/// `settle_held` drops any owner lock acquired by [`settle_under`] before returning.
#[cfg(test)]
pub(crate) fn settle_held(
    dir: &Path,
    serial: &str,
    pair: Option<(String, String)>,
    kind: &dyn Reads,
) -> (Settle, Option<Recorded>) {
    let (step, read, _) = settle_under(dir, serial, pair, kind);
    (step, read)
}

/// `LockedDir` pairs an owner lock with the device and inode of the directory [`held_dir`] admitted under that lock.
pub(crate) type LockedDir = (OwnerLock, (u64, u64));

/// `settle_under` admits the directory, identifies it and reads the mappings record under one owner lock.
pub(crate) fn settle_under(
    dir: &Path,
    serial: &str,
    pair: Option<(String, String)>,
    kind: &dyn Reads,
) -> (Settle, Option<Recorded>, Option<LockedDir>) {
    let taken = OwnerLock::acquire(dir)
        .map_err(|error| format!("the owner lock: {:?}", error.kind()))
        .and_then(|lock| {
            held_dir(&lock, dir).map_err(|cut| cut.what)?;
            let held =
                state_of(&lock).map_err(|error| format!("state-directory {:?}", error.kind()))?;
            Ok((lock, held))
        });
    let (lock, held_at) = match taken {
        Ok(taken) => taken,
        Err(why) => return (settle_step(Err(why)), None, None),
    };
    let held =
        (pair.ok_or_else(|| "the host's identity".to_owned())).and_then(|(instance, boot)| {
            match kind.held(&lock, (&instance, &boot))? {
                Some((recorded, _)) if recorded.serial() != serial => {
                    Err("the mappings record names another volume".to_owned())
                }
                held => Ok(held),
            }
        });
    let (held, read) = match held {
        Ok(Some((record, current))) => (Ok(Some(current)), Some(record)),
        Ok(None) => (Ok(None), None),
        Err(why) => (Err(why), None),
    };
    if let Ok(Some(false)) = held {
        let earlier = "the mappings file is of an earlier boot: stop reads the block node";
        told(format_args!("{earlier}"));
    }
    (settle_step(held), read, Some((lock, held_at)))
}

/// `within_state` reports whether `path`, as its entry or as the file it resolves to, lies under the state directory
/// `state`.
pub(crate) fn within_state(state: &Path, path: &Path) -> bool {
    let Ok(state) = std::fs::canonicalize(state) else {
        return true;
    };
    let entry = (path
        .parent()
        .and_then(|parent| std::fs::canonicalize(parent).ok()))
    .zip(path.file_name())
    .map(|(parent, name)| parent.join(name));
    let target = std::fs::canonicalize(path).ok();
    [entry, target]
        .into_iter()
        .flatten()
        .any(|resolved| resolved.starts_with(&state))
}

/// Each `(short, path)` of `given` pairs a variable's short name with its input path. `outside_state` rejects a path
/// when [`within_state`] returns `true` or when [`collides`] or [`crosses`] returns `Ok(true)` or an error. The error
/// names the first rejected path's variable. If canonicalizing `state` fails, the error includes
/// `Reader::name("STATE")`, the `state` path and the error kind.
pub(crate) fn outside_state(state: &Path, given: &[(&str, &Path)]) -> Result<(), String> {
    let resolved = std::fs::canonicalize(state).map_err(|error| {
        let kind = error.kind();
        let name = Reader::name("STATE");
        format!(
            "{name}: the state directory {} does not resolve: {kind:?}",
            state.display()
        )
    })?;
    let refused = |path: &Path| {
        within_state(&resolved, path)
            || collides(&resolved, path).unwrap_or(true)
            || crosses(&resolved, path).unwrap_or(true)
    };
    match given.iter().find(|(_, path)| refused(path)) {
        Some((short, _)) => Err(format!(
            "{}: a path outside the state directory",
            Reader::name(short)
        )),
        None => Ok(()),
    }
}

pub(crate) const LINKS: usize = 40;

pub(crate) fn crosses(state: &Path, path: &Path) -> std::io::Result<bool> {
    use std::path::Component;
    let mut left: Vec<std::ffi::OsString> = Vec::new();
    let mut at = match path.is_absolute() {
        true => std::path::PathBuf::from("/"),
        false => std::env::current_dir()?.canonicalize()?,
    };
    let parts = |path: &Path, left: &mut Vec<std::ffi::OsString>| {
        let parts: Vec<_> = path.components().collect();
        for part in parts.iter().rev() {
            match part {
                Component::Normal(name) => left.push(name.to_os_string()),
                Component::ParentDir => left.push("..".into()),
                Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
            }
        }
    };
    parts(path, &mut left);
    let mut links = 0;
    while let Some(name) = left.pop() {
        if name == ".." {
            at.pop();
            continue;
        }
        let entry = at.join(&name);
        if entry.starts_with(state) {
            return Ok(true);
        }
        match std::fs::symlink_metadata(&entry) {
            Ok(meta) if meta.file_type().is_symlink() => {
                links += 1;
                if links > LINKS {
                    return Err(std::io::Error::from_raw_os_error(libc::ELOOP));
                }
                let target = std::fs::read_link(&entry)?;
                if target.is_absolute() {
                    at = std::path::PathBuf::from("/");
                }
                parts(&target, &mut left);
            }
            Ok(_) => at = entry,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => at = entry,
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

pub(crate) type Settled = ((String, Result<(), String>), Option<(u64, u64)>);

/// `settled_on` releases against `caller`, or against the record its settle step read under the owner lock where
/// `caller` is `None`. A node read behind a refused or skipped release compares with `caller`, or with `serial`.
/// `settled_on` holds the owner lock from the mappings record's read through `release_under`, and returns the
/// device and inode of the directory the settle step admitted under that lock.
pub(crate) fn settled_on(
    binder: &dyn Owner,
    serial: &str,
    caller: Option<&Recorded>,
    (clock, limit_us): (&mut dyn FnMut() -> Option<u64>, u64),
    (recorded, unrecorded): (
        impl Fn(&dyn Reads, &str, &Recorded, Ahead<'_>) -> Result<Option<String>, String>,
        impl Fn(&dyn Reads, &str, Ahead<'_>) -> Option<String>,
    ),
) -> Settled {
    let dir = binder.state_dir();
    let (step, read, taken) = settle_under(dir, serial, binder.host().instance_and_boot(), binder);
    let whole = caller.or(read.as_ref());
    let (lock, held) = taken.unzip();
    let lock = match &step {
        Settle::Release => lock,
        Settle::Read | Settle::Refuse(_) => {
            drop(lock);
            None
        }
    };
    let clock = std::cell::RefCell::new(clock);
    let tick = || {
        let mut clock = clock.borrow_mut();
        (*clock)()
    };
    let (mut waited, mut settled) = (tick, tick);
    let release = || {
        released_then(
            || {
                let lock = lock.ok_or("release: the settle step holds no owner lock")?;
                binder.release_under(
                    lock,
                    serial,
                    whole,
                    &ReadDeadline {
                        end: limit_us,
                        clock: &tick,
                    },
                )
            },
            || limit_us,
            |admitted| recorded(binder, serial, admitted, &|| inside(tick(), limit_us)),
            &mut waited,
            pause_node,
        )
    };
    let outcome = settled_reading(
        step,
        release,
        || match caller {
            Some(expected) => recorded(binder, serial, expected, &|| inside(tick(), limit_us)),
            None => Ok(unrecorded(binder, serial, &|| inside(tick(), limit_us))),
        },
        (&mut settled, limit_us),
    );
    (outcome, held)
}

#[cfg(test)]
pub(crate) fn settled_by(
    step: Settle,
    release: impl FnOnce() -> Released,
    mut read: impl FnMut() -> Option<String>,
    timed: (&mut dyn FnMut() -> Option<u64>, u64),
) -> (String, Result<(), String>) {
    settled_reading(
        step,
        || release().map_err(ReleaseReadError::Step),
        || Ok(read()),
        timed,
    )
}

fn settled_reading(
    step: Settle,
    release: impl FnOnce() -> Result<String, ReleaseReadError>,
    mut read: impl FnMut() -> Result<Option<String>, String>,
    (clock, limit_us): (&mut dyn FnMut() -> Option<u64>, u64),
) -> (String, Result<(), String>) {
    let refused = match step {
        Settle::Release => match release() {
            Ok(label) if inside(clock(), limit_us) => return (label, Ok(())),
            Ok(_) => {
                Err("the release's read of the block node returned at or past the limit".to_owned())
            }
            Err(ReleaseReadError::Resolution(why)) => return ("Unopened".to_owned(), Err(why)),
            Err(error) => Err(error.reason()),
        },
        Settle::Read => Ok(()),
        Settle::Refuse(why) => Err(why),
    };
    let label = loop {
        if !inside(clock(), limit_us) {
            break None;
        }
        let found = match read() {
            Ok(found) => found,
            Err(why) => {
                let why = match refused {
                    Ok(()) => why,
                    Err(first) => format!("{first}; {why}"),
                };
                return ("Unopened".to_owned(), Err(why));
            }
        };
        let Some((delay, wake)) = clock().and_then(|now| poll_slice(now, limit_us)) else {
            break None;
        };
        if found.is_some() {
            break found;
        }
        pause_node(delay, wake);
    };
    match (label, refused) {
        (Some(label), refused) => (label, refused),
        (None, refused) => {
            let late = "the volume's block node did not return inside the limit";
            let why = refused
                .err()
                .map_or_else(|| late.to_owned(), |why| format!("{why}; {late}"));
            ("Unopened".to_owned(), Err(why))
        }
    }
}

pub(crate) type Freed = (bool, Option<(u64, u64)>);

/// `limit` sets the deadline for settling the release. [`PrintedWithin`] uses a separate window of `limit_s` seconds on `clock` when waiting to write the `RELEASE` line.
pub(crate) fn released(
    binder: &dyn Owner,
    serial: &str,
    whole: Option<&Recorded>,
    (clock, limit): (&mut dyn FnMut() -> Option<u64>, u64),
    limit_s: u64,
) -> Freed {
    let timed: Clock<'_> = (&mut || clock(), limit);
    let settled = settled_on(binder, serial, whole, timed, (kernel_read, unrecorded_read));
    released_by(settled, &mut PrintedWithin { clock, limit_s })
}

pub(crate) fn released_by(
    ((read, released), held): Settled,
    out: &mut impl std::io::Write,
) -> Freed {
    if let Err(error) = &released {
        told(format_args!("{error}"));
    }
    let line = serde_json::json!({"kernel_read": read}).to_string();
    let written = tagged(out, "RELEASE", &line);
    if let Err(error) = &written {
        told(format_args!("standard output: {:?}", error.kind()));
    }
    (released.is_ok() && written.is_ok(), held)
}

pub(crate) fn refusal(code: &str) -> OpenRecord {
    OpenRecord {
        open: Opened::Refused,
        reason_code: code.to_owned(),
        reason: None,
        generation: None,
        session: None,
        owner_file: false,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    }
}

fn boot_id() -> Option<String> {
    Host::system().instance_and_boot().map(|(_, boot)| boot)
}

pub(crate) fn custody_held(dir: &Path, boot: &str) -> bool {
    marked(dir, boot).is_err()
}

pub(crate) fn custody_exit(exit: i32, dir: &Path, boot: Option<&str>, no_iommu: bool) -> i32 {
    let held = match boot {
        Some(boot) => custody_held(dir, boot),
        None => (no_iommu && exit != 2) || custody_held(dir, ""),
    };
    if held { 1 } else { exit }
}

/// For `Stopped::Unproven(_)`, `yielded` retains `lock` until process exit because the driver may still reach the device.
/// Behind a proven stop, `yielded` reads the start history under `lock` before it clears a record. If a later start
/// supersedes `ordinal` or the history read fails, `yielded` preserves the custody mark, the took record and the
/// binding and returns `false`.
pub(crate) fn yielded(
    dir: &Path,
    (ordinal, boot, early): (u64, Option<String>, bool),
    stopped: Stopped,
    lock: OwnerLock,
    release: impl FnOnce(OwnerLock) -> Result<(), String>,
    hold: impl FnOnce(&Path),
) -> bool {
    if matches!(stopped, Stopped::Unproven(_)) {
        let marked = Ok(((), stopped.clone()));
        let kept = match boot {
            Some(boot) => custody_ended(dir, &boot, early, Ok(((), stopped))),
            None => Err(Untenured::refused(
                "a driver's stop is unproven and the host's boot id is unreadable".to_owned(),
            )),
        };
        match &kept {
            Ok((_, Stopped::Unproven(why) | Stopped::Unfinished(why))) => {
                told(format_args!("{why}"));
            }
            Err(refused) => told(format_args!("{}", refused.why())),
            Ok((_, Stopped::Clean)) => {}
        }
        if kept != marked {
            hold(dir);
        }
        std::mem::forget(lock);
        return false;
    }
    if let Err(refused) = still_last(dir, ordinal, &lock) {
        told(format_args!(
            "start {ordinal} hands nothing back: {}",
            refused.code
        ));
        if let Stopped::Unfinished(why) = stopped {
            told(format_args!("{why}"));
        }
        return false;
    }
    let cleared = match early {
        true => mark_cleared(dir, ordinal, boot),
        false => took_cleared(dir, ordinal),
    };
    let freed = release(lock).map_err(|error| told(format_args!("{error}")));
    match stopped {
        Stopped::Clean => cleared && freed.is_ok(),
        Stopped::Unfinished(why) | Stopped::Unproven(why) => {
            told(format_args!("{why}"));
            false
        }
    }
}

pub(crate) fn took_record(ordinal: u64, boot: &str) -> String {
    format!(
        "{}\n",
        serde_json::json!({"ordinal": ordinal, "boot_id": boot})
    )
}

pub(crate) fn refused_cleared(dir: &Path, ordinal: u64, boot: Option<String>) -> bool {
    let name = record_name("took", ordinal);
    let own = boot.as_deref().is_some_and(|boot| {
        let read = state::read(dir, &name);
        read.is_ok_and(|text| text.as_deref() == Some(took_record(ordinal, boot).as_str()))
    });
    if !own {
        told(format_args!(
            "the custody mark stays: no {name} of this boot stands"
        ));
        return false;
    }
    mark_cleared(dir, ordinal, boot)
}

pub(crate) fn untaken(dir: &Path, ordinal: u64, early: Option<Option<String>>) -> bool {
    match early {
        Some(boot) => refused_cleared(dir, ordinal, boot),
        None => took_cleared(dir, ordinal),
    }
}

pub(crate) fn mark_cleared(dir: &Path, ordinal: u64, boot: Option<String>) -> bool {
    let Some(boot) = boot else {
        told(format_args!("the host's boot id"));
        return false;
    };
    if !took_cleared(dir, ordinal) {
        return false;
    }
    match custody_ended(dir, &boot, true, Ok(((), Stopped::Clean))) {
        Ok((_, Stopped::Clean)) => true,
        Ok((_, Stopped::Unfinished(why) | Stopped::Unproven(why))) => {
            told(format_args!("{why}"));
            false
        }
        Err(refused) => {
            told(format_args!("{}", refused.why()));
            false
        }
    }
}

fn took_cleared(dir: &Path, ordinal: u64) -> bool {
    let name = record_name("took", ordinal);
    match state::remove(dir, &name) {
        Ok(()) => true,
        Err(error) => {
            told(format_args!("{name}: {:?}", error.kind()));
            false
        }
    }
}

/// `unentered` is `Ok` where no owner of start `ordinal` has run: no entry stands at the name of the start's
/// tenure record or of a record that only an owner writes behind it, which are the open, ready, took and end
/// records, a gated owner's endings, instant, loaded, successor, returned and gated records and its record of its last
/// status, the pending, fence, overwrite, readback and late records of its recording disk, and the fixture owner's
/// hold record. An entry of any type at such a name counts by its presence, whatever it holds.
///
/// # Errors
///
/// `unentered` returns an error where such an entry stands, and where the lookup of one of the names fails for
/// another cause than that no entry stands.
pub(crate) fn unentered(dir: &Path, ordinal: u64) -> Result<(), String> {
    for kind in ["tenure"].into_iter().chain(OWNED) {
        match std::fs::symlink_metadata(dir.join(record_name(kind, ordinal))) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(format!("an owner of start {ordinal} has run")),
        }
    }
    Ok(())
}

pub(crate) fn returned(
    dir: &Path,
    ordinal: u64,
    lock: OwnerLock,
    held: impl FnOnce(),
    release: impl FnOnce(OwnerLock),
) -> bool {
    let last = still_last(dir, ordinal, &lock);
    match &last {
        Ok(()) => {
            held();
            release(lock);
        }
        Err(refused) => told(format_args!(
            "start {ordinal} hands nothing back: {}",
            refused.code
        )),
    }
    last.is_ok()
}

/// The owner's parting ends this long ahead of the unit's stop timeout, for the signal's way to the owner's first
/// reading and the end record behind the parting: one sixteenth of the limit.
const PARTING_RESERVE_US_PER_LIMIT_S: u64 = 62_500;

/// `parting_end` is the reading at which a parting that follows a stop request read at `asked` ends: the unit's stop
/// timeout behind `asked`, less the parting's reserve.
pub(crate) fn parting_end(asked: Option<u64>, limit_s: u64) -> Option<u64> {
    let timeout_us = stop_timeout_ms(limit_s).checked_mul(1_000)?;
    let reserve_us = limit_s.checked_mul(PARTING_RESERVE_US_PER_LIMIT_S)?;
    asked?.checked_add(timeout_us.checked_sub(reserve_us)?)
}

pub(crate) struct Hand<'a> {
    pub(crate) base: &'a Base,
    pub(crate) ordinal: u64,
    pub(crate) serial: &'a str,
    pub(crate) binder: &'a dyn Owner,
    pub(crate) early: bool,
    pub(crate) clock: &'a dyn Fn() -> Option<u64>,
    /// The read of a released record's block node: `kernel_node` in the owner. The call resolves the record's controller on the owner's thread, and the read it returns opens and reads the node.
    pub(crate) read: &'a ResolveNode<'a>,
    pub(crate) wait: &'a WaitNode<'a>,
    /// Whether the unit's stop was requested: `Serving::requested` in the owner.
    pub(crate) stop_asked: &'a dyn Fn() -> bool,
    pub(crate) pause: &'a dyn Fn(Duration, u64),
}

type ResolveNode<'a> = dyn Fn(&dyn Reads, &str, &Recorded, Ahead<'_>) -> NodeResolved + 'a;
type WaitNode<'a> = dyn Fn(NodeRead, ReadDeadline<'_>) -> Result<Option<String>, String> + 'a;

pub(crate) type Parting = std::cell::Cell<Option<Option<u64>>>;

fn node_unread(why: &str) -> String {
    format!("the block node is unread: {why}")
}

impl Hand<'_> {
    /// When `stop_asked` reports a stop whose arrival time is unknown, `Some(0)` gives the parting zero remaining
    /// time.
    pub(crate) fn unread(&self) -> Option<u64> {
        (self.stop_asked)().then_some(0)
    }

    pub(crate) fn looked(&self) -> Parting {
        Parting::new(self.unread().map(Some))
    }

    pub(crate) fn asked(&self, seen: &Parting) -> bool {
        let asked = (self.stop_asked)();
        if asked && seen.get().is_none() {
            seen.set(Some(parting_end((self.clock)(), self.base.limit_s)));
        }
        asked
    }

    pub(crate) fn until(&self, seen: &Parting) -> Option<u64> {
        seen.get().unwrap_or_else(|| {
            let now = (self.clock)();
            self.unread()
                .or_else(|| parting_end(now, self.base.limit_s))
        })
    }

    /// `whole` carries the admission record when the owner has one. The hand-back holds no reading of a stop
    /// request. Its release's wait behind its own bind takes no time where the stop is already requested when the
    /// wait opens, and the span of a parting otherwise, which a stop timeout that starts behind the wait's opening
    /// outlasts. The node wait's window of one whole limit opens at the clock's first reading after `release_under`
    /// returns.
    pub(crate) fn back(&self, lock: OwnerLock, whole: Option<&Recorded>, took: bool) {
        self.back_with(lock, whole, took, |error| told(format_args!("{error}")));
    }

    pub(super) fn back_with(
        &self,
        lock: OwnerLock,
        whole: Option<&Recorded>,
        took: bool,
        report: impl FnOnce(String),
    ) {
        let (dir, host) = (self.base.state.as_path(), self.binder.host());
        let held = || {
            if took {
                let boot = || host.instance_and_boot().map(|(_, boot)| boot);
                untaken(dir, self.ordinal, self.early.then(boot));
            }
        };
        returned(dir, self.ordinal, lock, held, |lock| {
            let span = || match (self.stop_asked)() {
                true => Duration::ZERO,
                false => {
                    Duration::from_micros(parting_end(Some(0), self.base.limit_s).unwrap_or(0))
                }
            };
            let released = (self.binder)
                .release_under(lock, self.serial, whole, &span)
                .and_then(|admitted| {
                    let end = window(&mut || (self.clock)(), self.base.limit_s).unwrap_or(0);
                    self.read_returned(&admitted, end, "the end of the hand-back's limit")
                });
            if let Err(error) = released {
                report(error);
            }
        });
    }

    /// `attached` publishes attachment failures as open refusal records.
    pub(crate) fn attached<E>(
        &self,
        bound: Result<(OwnerLock, E), Untenured>,
        binding: &Recorded,
    ) -> Option<(OwnerLock, E)> {
        let noted = |code: &str| open_published(self.base, self.ordinal, &refusal(code), &mut put);
        let untenured = match bound {
            Ok(bound) => return Some(bound),
            Err(untenured) => untenured,
        };
        if untenured.is_marked() {
            told(format_args!("{}", untenured.why()));
            noted("custody");
            return None;
        }
        let code = untenured.why();
        noted(code);
        let state = &self.base.state;
        let held = (OwnerLock::acquire(state).ok())
            .filter(|lock| super::binding::state_held(Some(lock), state).is_ok());
        if let (false, Some(lock)) = (code == "lock", held) {
            self.back(lock, Some(binding), false);
        }
        None
    }

    pub(crate) fn parted(
        &self,
        boot: String,
        binding: &Recorded,
        stopped: Stopped,
        (lock, until): (OwnerLock, Option<u64>),
    ) -> bool {
        let freed = |lock: OwnerLock| {
            let released = self.released(lock, binding, until);
            released.map_err(|error| format!("release: {error}"))
        };
        let custody = (self.ordinal, Some(boot), self.early);
        let host = self.binder.host();
        let unbegun = std::cell::Cell::new(None);
        let extending = match stopped {
            Stopped::Unproven(_) => extending(self.base.limit_s)
                .map_err(|error| unbegun.set(Some(error.kind())))
                .ok(),
            Stopped::Clean | Stopped::Unfinished(_) => None,
        };
        let unbegun = || {
            if let Some(kind) = unbegun.take() {
                told(format_args!(
                    "the asks to extend the unit's stop timeout did not start: {kind:?}"
                ));
            }
        };
        let hold = |dir: &Path| {
            unbegun();
            let boot = || host.instance_and_boot().map(|(_, boot)| boot);
            mark_written(dir, boot, || std::thread::sleep(MARK_PAUSE));
        };
        let held = super::binding::held_state(&lock);
        let parted = yielded(&held, custody, stopped, lock, freed, hold);
        unbegun();
        if let Some((failed, kind)) = extending.and_then(Extending::ended) {
            told(format_args!(
                "{failed} asks to extend the unit's stop timeout failed, the last with {kind:?}"
            ));
        }
        parted
    }

    /// For every binder, `until` bounds the block-node read. `released` starts the block-node read only if the
    /// post-release clock reading exists and precedes `until`.
    pub(crate) fn released(
        &self,
        lock: OwnerLock,
        binding: &Recorded,
        until: Option<u64>,
    ) -> Result<(), String> {
        let until_us = until.unwrap_or(0);
        let unended = || inside((self.clock)(), until_us);
        let waits = self.binder.waits_behind_its_bind();
        let passed = "the parting's end has passed or is unread";
        if waits && !unended() {
            return Err(format!("no device step: {passed}"));
        }
        let left = ReadDeadline {
            end: until_us,
            clock: self.clock,
        };
        let admitted =
            (self.binder).release_within(lock, self.serial, Some(binding), &left, &unended)?;
        if !unended() {
            return Err(node_unread(passed));
        }
        self.read_returned(&admitted, until_us, "the parting's end")
    }

    fn read_returned(&self, admitted: &Recorded, end: u64, ends_at: &str) -> Result<(), String> {
        let deadline = ReadDeadline {
            end,
            clock: self.clock,
        };
        let unread = std::cell::Cell::new(false);
        let ahead = || match (self.clock)() {
            Some(now) => !unread.get() && now < end,
            None => {
                unread.set(true);
                false
            }
        };
        let unreturned = || format!("the volume's block node did not return by {ends_at}");
        loop {
            if deadline.remaining()?.is_zero() {
                return Err(unreturned());
            }
            let node = (self.read)(self.binder, self.serial, admitted, &ahead);
            if unread.get() {
                return Err("the clock is unread during the block node's resolution".to_owned());
            }
            if let Some(read) = node.map_err(|why| node_unread(&why))?
                && let Some(label) = (self.wait)(read, deadline)?
            {
                match (self.clock)() {
                    Some(now) if now < end => (),
                    Some(_) => {
                        return Err(format!(
                            "the block node's read returned at or past {ends_at}"
                        ));
                    }
                    None => {
                        return Err("the clock is unread behind the block node's read".to_owned());
                    }
                }
                return if label == WHOLE_READ {
                    Ok(())
                } else {
                    Err(format!("the block node's read answered {label}"))
                };
            }
            let (delay, wake) = deadline.poll()?.ok_or_else(unreturned)?;
            (self.pause)(delay, wake);
        }
    }
}

/// Behind an unproven driver stop, this process's owner lock holds custody of the device until the stop mark
/// stands. `extending` requests more time for the process to write the stop mark before the unit sends SIGKILL.
fn extending(limit_s: u64) -> std::io::Result<Extending> {
    let timeout = Duration::from_millis(stop_timeout_ms(limit_s));
    let socket = std::env::var_os(super::extend::NOTIFY_SOCKET);
    Extending::begin(socket.as_deref(), timeout)
}

/// What an owner's command has its entry do under the owner lock, ahead of the tenure record: one step, or none.
/// Beside the step stands the count of the names that it can leave in the state directory.
pub(crate) type Step<'s> = Option<(usize, &'s dyn Fn() -> Result<(), String>)>;

/// `entered` admits one owner of start `ordinal` under the owner lock, where `ordinal` names the last start, and
/// records its entry ahead of the owner's first device step so that every later owner of `ordinal` is refused.
/// The last start is the highest start record. An entry above it at the name of a record that only an owner
/// writes is of a later start whose own record is gone, so `entered` refuses it ahead of the tenure record with
/// the code `history`, tells the line of `none_above` and returns that line as the refusal's reason. It reads
/// the start's own records first: an entry of any type at one of their names answers `entered`, also one that
/// the listing of `none_above` would refuse.
/// `step` runs behind that admission and ahead of the tenure record. An owner whose step fails leaves no tenure
/// record, and an owner that is refused ahead of it takes no step. The names that the step can leave count toward
/// the owner's reserve, so an owner that enters is not refused behind its attach for the room they took.
pub(crate) fn entered(
    base: &Base,
    ordinal: u64,
    lock: OwnerLock,
    step: Step<'_>,
) -> Result<OwnerLock, Refused> {
    let dir = base.state.as_path();
    if let Err(reason) = super::binding::state_held(Some(&lock), dir) {
        told(format_args!("{reason}"));
        return Err(Refused::new("lock"));
    }
    is_last(last_start(dir), ordinal)?;
    unentered(dir, ordinal).map_err(|why| Refused::because("entered", why))?;
    if let Err(reason) = super::units::none_above(dir, ordinal) {
        told(format_args!("{reason}"));
        return Err(Refused {
            reason: Some(reason),
            ..Refused::new("history")
        });
    }
    let names = step.map_or(0, |(names, _)| names);
    if let Err(reason) = reserved(dir, "the owner", OWNER_RESERVE + names) {
        drop(lock);
        told(format_args!("{reason}"));
        return Err(Refused::new("history"));
    }
    if let Some(Err(reason)) = step.map(|(_, step)| step()) {
        drop(lock);
        told(format_args!("{reason}"));
        return Err(Refused::new("step"));
    }
    let line = tenure_record(base, ordinal);
    let entry = state::publish(dir, &record_name("tenure", ordinal), line.as_bytes());
    entry
        .map(|()| lock)
        .map_err(|error| Refused::because("entry", format!("{error:?}")))
}

fn is_last(last: std::io::Result<u64>, ordinal: u64) -> Result<(), Refused> {
    match last.map_err(|error| Refused::because("history", format!("{error:?}")))? {
        0 => Err(Refused::new("history")),
        last if last == ordinal => Ok(()),
        _ => Err(Refused::new("superseded")),
    }
}

pub(crate) fn still_last(dir: &Path, ordinal: u64, _lock: &OwnerLock) -> Result<(), Refused> {
    is_last(last_start_of_all(dir), ordinal)
}

/// `held_last` returns `Some((lock, env))` when `ordinal` matches the last start in `base.state` and `reserved`
/// confirms room for `OWNER_REMAINDER`.
///
/// Otherwise `held_last` attempts to publish the open refusal. Regardless of the publication outcome, `held_last` runs
/// `teardown(env)` under `lock`, drops `lock`, and returns `None`.
pub(crate) fn held_last<E>(
    base: &Base,
    ordinal: u64,
    (lock, env): (OwnerLock, E),
    teardown: impl FnOnce(E) -> Result<(), String>,
) -> Option<(OwnerLock, E)> {
    let held = super::binding::state_held(Some(&lock), &base.state)
        .map_err(|reason| (Refused::new("lock"), Some(reason)));
    let last = held.and_then(|()| {
        is_last(last_start(&base.state), ordinal).map_err(|refused| (refused, None))
    });
    let roomy = last.and_then(|()| {
        let room = reserved(&base.state, "the owner", OWNER_REMAINDER);
        room.map_err(|reason| (Refused::new("history"), Some(reason)))
    });
    let Err((refused, reason)) = roomy else {
        return Some((lock, env));
    };
    open_published(base, ordinal, &refusal(&refused.code), &mut put);
    if let Err(unfinished) = teardown(env) {
        told(format_args!("{unfinished}"));
    }
    drop(lock);
    if let Some(reason) = reason {
        told(format_args!("{reason}"));
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Untaken {
    Custody(Untenured),
    Took(String),
}

/// `taken` can return a took publication error after `custody_begun` succeeds.
pub(crate) fn taken(dir: &Path, ordinal: u64, boot: &str, early: bool) -> Result<(), Untaken> {
    custody_begun(dir, boot, early).map_err(Untaken::Custody)?;
    let took = took_record(ordinal, boot);
    state::publish(dir, &record_name("took", ordinal), took.as_bytes())
        .map_err(|error| Untaken::Took(format!("the took record: {:?}", error.kind())))
}

impl Untaken {
    pub(crate) fn why(&self) -> &str {
        match self {
            Self::Custody(refused) => refused.why(),
            Self::Took(why) => why,
        }
    }

    #[cfg(test)]
    pub(crate) fn is_marked(&self) -> bool {
        matches!(self, Self::Custody(refused) if refused.is_marked())
    }
}

pub(crate) fn relinquished(
    dir: &Path,
    (ordinal, boot, early): (u64, &str, bool),
    refused: &Untaken,
    unbound: Result<(), String>,
) -> bool {
    if let Err(unfinished) = unbound {
        told(format_args!("{unfinished}"));
    }
    match refused {
        Untaken::Custody(refused) => !refused.is_marked(),
        Untaken::Took(_) => untook(dir, ordinal, boot, early),
    }
}

fn untook(dir: &Path, ordinal: u64, boot: &str, early: bool) -> bool {
    let (name, took) = (record_name("took", ordinal), took_record(ordinal, boot));
    let read = state::read(dir, &name);
    let own = read.is_ok_and(|text| text.as_deref() == Some(took.as_str()));
    // `remove_read` reads the name once more and removes the file it read those bytes from, so an entry that
    // takes the name behind that read stays.
    let removed = || state::remove_read(dir, &name, took.len(), |held| held == took.as_bytes());
    if own && let Err(error) = removed() {
        told(format_args!("{name}: {:?}", error.kind()));
        return false;
    }
    match custody_ended(dir, boot, early, Ok(((), Stopped::Clean))) {
        Ok((_, Stopped::Clean)) => true,
        Ok((_, Stopped::Unfinished(why) | Stopped::Unproven(why))) => {
            told(format_args!("{why}"));
            false
        }
        Err(refused) => {
            told(format_args!("{}", refused.why()));
            false
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Held {
    Confirmed,
    Pending,
    Other,
    Absent,
    Unread(std::io::ErrorKind),
}

#[cfg(test)]
thread_local! {
    pub(crate) static UNREAD: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

fn held(dir: &Path, name: &str, (pending, line): (&str, &str)) -> Held {
    let read = state::read(dir, name);
    #[cfg(test)]
    let read = match UNREAD.take() {
        Some(errno) => Err(std::io::Error::from_raw_os_error(errno)),
        None => read,
    };
    match read {
        Ok(Some(text)) if text == line => Held::Confirmed,
        Ok(Some(text)) if text == pending => Held::Pending,
        Ok(Some(_)) => Held::Other,
        Ok(None) => Held::Absent,
        Err(error) => Held::Unread(error.kind()),
    }
}

/// `confirmed` writes no diagnostic: it pushes each onto `notes`, in order, for its caller to print once no
/// driver runs. Behind a refused publication it installs `over`, where the name stands empty, by `state::lodged`,
/// which links a file that has no name. It removes no entry: an entry at `name` that holds neither `pending` nor
/// `line` stays as it stands and reads `Held::Other`.
fn confirmed(
    dir: &Path,
    name: &str,
    (pending, line, over): (&str, &str, Option<&str>),
    publish: Publish<'_>,
    notes: &mut Vec<String>,
) -> Held {
    let Err(error) = publish(dir, name, line.as_bytes(), Put::Replacing) else {
        return Held::Confirmed;
    };
    if over.is_none() && (state::replaced(&error) || state::foreign_staging(&error)) {
        let other = match state::foreign_staging(&error) {
            true => format!("{name}.tmp"),
            false => name.to_owned(),
        };
        notes.push(format!(
            "{name}'s confirmation: {:?}; {other} holds another file than the one written, which stays",
            error.kind()
        ));
        return Held::Other;
    }
    let held = held(dir, name, (pending, line));
    // After publication fails, the writer treats a `Held::Confirmed` line at `name` as foreign and preserves it,
    // with one exception: the ready record behind `installed_unsynced`, where the writer found its own file at
    // `name` before the directory sync failed.
    let own = over.is_none() && super::binding::installed_unsynced(&error);
    let foreign = held == Held::Confirmed && !own;
    let read = match foreign {
        true => Held::Other,
        false => held,
    };
    let stays = "holds an entry of no confirmed publication, which stays";
    let cleared =
        match (&read, over) {
            (Held::Other, _) => Some(Ok(stays)),
            (Held::Absent, Some(text)) => Some(state::lodged(dir, name, text.as_bytes()).map(
                |own| match own {
                    true => "holds the failed record",
                    false => "holds an entry that arrived behind the read, which stays",
                },
            )),
            (Held::Confirmed | Held::Pending | Held::Unread(_), _) | (Held::Absent, None) => None,
        };
    notes.push(format!(
        "{name}'s confirmation: {:?}; {name} held {read:?}",
        error.kind()
    ));
    match cleared {
        Some(Ok(done)) => notes.push(format!("{name} {done}")),
        Some(Err(kept)) => notes.push(format!("{name}'s cleanup: {:?}", kept.kind())),
        None => {}
    }
    read
}

/// `published` calls `publish` once with `line`. If `publish` fails, `published` returns the original error whatever
/// the recovery does, and appends any recovery diagnostics to `notes`. If `state::replaced` or
/// `state::foreign_staging` matches the `line` error, `published` preserves the other writer's entry at `name` or at
/// its staging name. After any other `line` error, `published` attempts cleanup at `name` through
/// `state::remove_read`, then links `spare` at `name` only if `name` is vacant.
/// `Unpublished::foreign` is true when the recovery leaves another writer's entry at `name` or at the removal's
/// aside name.
pub(crate) fn published(
    dir: &Path,
    name: &str,
    (line, spare): (&str, &str),
    publish: Publish<'_>,
    notes: &mut Vec<String>,
) -> Result<(), Unpublished> {
    let Err(error) = publish(dir, name, line.as_bytes(), Put::First) else {
        return Ok(());
    };
    let kept = |error| Unpublished {
        error,
        spared: false,
        foreign: false,
    };
    if state::replaced(&error) {
        notes.push(format!("{name} holds another writer's entry, which stays"));
        return Err(kept(error));
    }
    if state::foreign_staging(&error) {
        notes.push(format!(
            "{name}'s staging name holds another writer's entry, which stays"
        ));
        return Err(kept(error));
    }
    let own = |bytes: &[u8]| bytes == line.as_bytes();
    let spared = state::remove_read(dir, name, state::TEXT_LIMIT, own)
        .and_then(|_| state::lodged(dir, name, spare.as_bytes()));
    let foreign = match &spared {
        Ok(spared) => !spared,
        Err(error) => {
            state::replaced(error) || state::restored_unsynced(error) || state::unreturned(error)
        }
    };
    if foreign {
        notes.push(format!(
            "{name} holds an entry of no confirmed publication, which stays"
        ));
    } else if let Err(kept) = &spared {
        notes.push(format!("{name}'s cleanup: {:?}", kept.kind()));
    }
    Err(Unpublished {
        error,
        spared: matches!(spared, Ok(true)),
        foreign,
    })
}

/// `Unpublished` preserves the original `publish` error. `foreign` records whether the recovery left another
/// writer's entry at `name` or at the removal's aside name.
#[derive(Debug)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the cases read the recovery's two outcomes")
)]
pub(crate) struct Unpublished {
    pub(crate) error: std::io::Error,
    pub(crate) spared: bool,
    pub(crate) foreign: bool,
}

/// The diagnostics of `open_published` wait in the owner's `said` scope, which `owned` opens, and are written
/// behind the end record. `held_last` and `tenure`'s custody and arena refusals call it ahead of the teardown of
/// the driver environment they bound, so their lines wait in that queue through the teardown. The announcement,
/// which runs beside a driver, calls [`open_noted`].
pub(crate) fn open_published(
    base: &Base,
    ordinal: u64,
    record: &OpenRecord,
    publish: Publish<'_>,
) -> bool {
    let mut notes = Vec::new();
    let made = open_noted(base, ordinal, record.json(), publish, &mut notes);
    Deferred(notes).tell();
    made
}

/// `open_noted` publishes the open record and pushes its diagnostics onto `notes`.
fn open_noted(
    base: &Base,
    ordinal: u64,
    row: serde_json::Value,
    publish: Publish<'_>,
    notes: &mut Vec<String>,
) -> bool {
    let line = open_row(base, ordinal, row);
    let spare = open_record(base, ordinal, &refusal("publication"));
    let name = record_name("open", ordinal);
    match published(&base.state, &name, (&line, &spare), publish, notes) {
        Ok(()) => true,
        Err(failed) => {
            notes.push(format!("the open record: {:?}", failed.error.kind()));
            false
        }
    }
}

/// `Parted` is what a tenure hands the owner's entry at its end: whether it served and stopped clean, and the cause its owner states of an end that is not clean. A `bool` states the first alone, as the fixture owner's tenure does.
pub(crate) struct Parted {
    pub(crate) clean: bool,
    pub(crate) cause: Option<String>,
}

impl From<bool> for Parted {
    fn from(clean: bool) -> Self {
        Self { clean, cause: None }
    }
}

pub(crate) fn owned<P: Into<Parted>>(
    base: &Base,
    ordinal: u64,
    step: Step<'_>,
    tenure: impl FnOnce(OwnerLock) -> P,
) -> i32 {
    let _said = super::said::Deferred::begin();
    let another = |code: &str| format!("start {ordinal} is another owner's or none's: {code}");
    let claimed = OwnerLock::acquire(&base.state)
        .map_err(|_| another("lock"))
        .and_then(|lock| {
            let held = held_dir(&lock, &base.state);
            held.map(|_| lock)
                .map_err(|cut| format!("start {ordinal}: {}", cut.what))
        })
        .and_then(|lock| {
            entered(base, ordinal, lock, step).map_err(|refused| another(&refused.code))
        });
    match claimed {
        Ok(lock) => {
            let Parted { clean, cause } = tenure(lock).into();
            let ended = match clean {
                true => Ended::Clean,
                false => Ended::Failed,
            };
            let caused = cause.filter(|_| !clean);
            match caused.and_then(|cause| caused_end_record(base, ordinal, &cause)) {
                Some(line) => end_caused(base, ordinal, &line),
                None => end_published(base, ordinal, ended),
            }
        }
        Err(why) => failed(&why),
    }
}

/// `in_service` is true where `var` names the exercise `volume-in-service`, whose start opens a volume that a build of the binding file's start form stopped. That build's owner line states no format ID, and this launch alone loads such a line. `start` and the fixture owner call it with the object of their volume's kind.
///
/// # Errors
///
/// `in_service` refuses another word, and the word on an `owner` of another kind than `ebs`.
pub(crate) fn in_service(var: Var<'_>, owner: &dyn Owner) -> Result<bool, String> {
    let Some(word) = Reader(var).set(EXERCISE)? else {
        return Ok(false);
    };
    let rule = "unset, or volume-in-service on a volume of the kind ebs";
    let named = word == IN_SERVICE && owner.attached(super::binding::KIND).is_ok();
    Reader::held(EXERCISE, &word, rule, named)?;
    Ok(true)
}

/// `Windowed::of` computes the deadline before `open` begins.
pub(crate) struct Windowed<'c> {
    clock: &'c mut dyn FnMut() -> Option<u64>,
    until_us: Option<u64>,
    stop_asked: &'c dyn Fn() -> bool,
    /// The first `turn` starts stop checks for subsequent `admit` calls: each returns `stop-request` if the unit has requested a stop.
    waited: bool,
    /// The answer of [`in_service`] for this owner's launch; `Windowed::of` sets `false`.
    pub(crate) in_service: bool,
}

impl<'c> Windowed<'c> {
    pub(crate) fn of(
        clock: &'c mut dyn FnMut() -> Option<u64>,
        limit_s: u64,
        stop_asked: &'c dyn Fn() -> bool,
    ) -> Self {
        let until_us = window(clock, limit_s);
        Self {
            clock,
            until_us,
            stop_asked,
            waited: false,
            in_service: false,
        }
    }

    fn unstopped(&self) -> Result<(), Cut> {
        match (self.stop_asked)() {
            true => Err(Cut::new("stop-request")),
            false => Ok(()),
        }
    }
}

impl Attach for Windowed<'_> {
    fn admit(&mut self) -> Result<(), Cut> {
        match self.waited {
            true => self.unstopped(),
            false => Ok(()),
        }
    }

    fn turn(&mut self) -> Turn {
        self.waited = true;
        if let Err(cut) = self.unstopped() {
            return Turn::Cut(cut);
        }
        match self.until_us {
            Some(until_us) => Turn::within((self.clock)(), until_us),
            None => Turn::Cut(Cut::new("clock")),
        }
    }

    fn unstated(&self) -> bool {
        self.in_service
    }
}

fn tenure(
    exercise: &Exercise,
    (ordinal, lock): (u64, OwnerLock),
    (serial, workload_sha256): (&str, &str),
    shape: &Shape,
    (binder, in_service): (&dyn Owner, bool),
) -> bool {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let noted = |record: &OpenRecord| open_published(base, ordinal, record, &mut put);
    let hand = Hand {
        base,
        ordinal,
        serial,
        binder,
        early: no_iommu_allowed(),
        clock: &clock_us,
        read: &kernel_node,
        wait: &read_within,
        stop_asked: &Serving::requested,
        pause: &pause_node,
    };
    let binding = (binder.host().instance_and_boot())
        .ok_or_else(|| Refused::new("host"))
        .and_then(|(instance, boot)| {
            let admitted = binder.admitted(&lock, (&instance, &boot), serial, None);
            admitted.map(|binding| (binding, boot))
        });
    let (binding, boot) = match binding {
        Ok(binding) => binding,
        Err(refused) => {
            noted(&refusal(&refused.code));
            hand.back(lock, None, false);
            return false;
        }
    };
    drop(lock);
    let Some((lock, env)) = hand.attached(binder.bound(dir, &binding, &boot, shape.cpus), &binding)
    else {
        return false;
    };
    let Some((mut lock, env)) = held_last(base, ordinal, (lock, env), unbound) else {
        return false;
    };
    if let Err(refused) = taken(dir, ordinal, &boot, hand.early) {
        told(format_args!("{}", refused.why()));
        noted(&refusal("custody"));
        match relinquished(dir, (ordinal, &boot, hand.early), &refused, unbound(env)) {
            true => hand.back(lock, Some(&binding), false),
            false => drop(lock),
        }
        return false;
    }
    let authorities = authorities(&mut lock, 2);
    let arena = match cell_arena(shape, TestPlatform::linux()) {
        Ok(arena) => arena,
        Err(refused) => {
            noted(&refusal(&refused.code));
            if let Err(unfinished) = unbound(env) {
                told(format_args!("{unfinished}"));
            }
            hand.back(lock, Some(&binding), true);
            return false;
        }
    };
    let guard = AbortOnUnwind;
    let unwound = super::said::Deferred::begin();
    let mut rig = Spdk {
        lock: &lock,
        host: Host::system(),
        env: &env,
        arena: &arena,
        registration: None,
        authorities,
        pair: crate::storage::gate_fixture::own(),
        records: None,
        failed: None,
        closed: 0,
        serial: serial.to_owned(),
        run: base.run.clone(),
        cycle: base.cycle,
        bytes: shape.bytes,
        depth: shape.values().table_depth,
        tick: shape.tick(),
        bounded: shape.bounded(),
        budget: ENGINE_BUDGET,
        unstopped: false,
        io: None,
        started: Vec::new(),
        limits: None,
    };
    let storages = Storages::default();
    let mut clock = clock_us;
    let mut windowed = Windowed::of(&mut clock, base.limit_s, hand.stop_asked);
    windowed.in_service = in_service;
    let (record, tenure) = open(&mut rig, dir, shape, &storages, &mut windowed);
    reported(&mut rig.started);
    let row = opened_row(&record, tenure.as_ref());
    let noted = announced_row(base, ordinal, row, workload_sha256);
    let parting = hand.looked();
    let served = tended(&mut rig, tenure, noted.is_ok(), |rig, tenure| {
        serve(
            rig,
            dir,
            (shape, exercise.seed),
            (&base.run, base.cycle),
            tenure,
            || hand.asked(&parting),
            (
                clock_us,
                || in_host_time(Path::new("/proc")).unwrap_or(false),
                base.limit_s,
            ),
        )
        .map_err(|cut| told(format_args!("{}", cut.what)))
        .is_ok()
    });
    let idle = rig.idle();
    drop(rig);
    drop(unwound);
    drop(guard);
    let stopped = tenure_stopped_by(idle, (env, arena), |(env, arena)| finish(env, arena));
    let until = hand.until(&parting);
    let parted = hand.parted(boot, &binding, stopped, (lock, until));
    // `said` queues the announcement diagnostics; the `Deferred` scope writes them after the owner hands back
    // the device and publishes its end record.
    let (Ok(deferred) | Err(deferred)) = noted;
    deferred.tell();
    parted && served
}

/// When `idle` is false, `tenure_stopped_by` suppresses destruction of `pair` because the driver's stop is unproven.
pub(crate) fn tenure_stopped_by(
    idle: bool,
    pair: Teardown,
    finish: impl FnOnce(Teardown) -> Result<(), String>,
) -> Stopped {
    if !idle {
        std::mem::forget(pair);
        return Stopped::Unproven("a driver's stop is unproven".to_owned());
    }
    match finish(pair) {
        Ok(()) => Stopped::Clean,
        Err(unfinished) => Stopped::Unfinished(unfinished),
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static CHECKED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn admitted_workload(exercise: &Exercise) -> Result<Vec<u8>, String> {
    let path = exercise.workload.as_path();
    let held = super::workload::admitted(&exercise.base.state, path)?;
    #[cfg(test)]
    if let Some(between) = CHECKED.take() {
        between();
    }
    let named = |entry: &std::fs::Metadata| (entry.dev(), entry.ino());
    match (std::fs::symlink_metadata(path), held.metadata()) {
        (Ok(standing), Ok(opened)) if named(&standing) == named(&opened) => {
            super::workload::captured(&held)
        }
        _ => Err(Reader::refused(
            "WORKLOAD",
            &path.display().to_string(),
            "a path that names the file the walk opened",
        )),
    }
}

pub(crate) fn owner_command(var: Var<'_>) -> i32 {
    owner_of(var, &ebs)
}

pub(crate) fn owner_of(var: Var<'_>, kind: Kind<'_>) -> i32 {
    owner_with(var, (0, (own_euid(), &Host::system())), kind)
}

pub(crate) fn owner_with(var: Var<'_>, caller: (u32, (u32, &Host)), kind: Kind<'_>) -> i32 {
    owner_by(var, caller, kind, |exercise, given, binder| {
        let (ordinal, (_, loaded), _) = given;
        let armed = in_service(var, binder).and_then(|in_service| {
            let hold = super::holds::arm(var, exercise, (ordinal, loaded))?;
            Ok((hold, in_service))
        });
        match armed {
            Ok((_hold, in_service)) => served(exercise, given, (binder, in_service)),
            Err(reason) => usage(&reason),
        }
    })
}

#[cfg(test)]
pub(crate) fn owner_as(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    serve: impl FnOnce(&Exercise, u64, (&str, &str), &Shape) -> i32,
) -> i32 {
    owner_by(
        var,
        caller,
        &ebs,
        |exercise, (ordinal, loaded, shape), _| serve(exercise, ordinal, loaded, shape),
    )
}

pub(crate) fn owner_by(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    kind: Kind<'_>,
    serve: impl FnOnce(&Exercise, (u64, (&str, &str), &Shape), &dyn Owner) -> i32,
) -> i32 {
    commanded(var, (owner, caller), |mut exercise| {
        let read = Reader(var).number(ORDINAL).and_then(|ordinal| {
            exercise.base.launch = Reader(var).launch()?;
            same_image(var, ordinal, super::tools::built)?;
            super::exercise::stoppable::<Spdk<'_, '_>>(exercise.base.limit_s)?;
            let workload = admitted_workload(&exercise)?;
            let loaded = sha256_of(&workload);
            chosen(var, ordinal, &loaded)?;
            let pair = cpus()?;
            startable(&pair)?;
            let (word, _, shape) = exercise.kinded(&workload, Some(pair))?;
            let launch = (exercise.base.launch.as_ref()).ok_or_else(|| Reader::name("LAUNCH"))?;
            let held = entered_state(&exercise.base.state, owner, launch)?;
            exercise.base.state = pinned(&held);
            // The binder is made of the held directory's spelling, so its locks, its record and the release's
            // stop-mark read stay in the directory this owner entered.
            let binder = kind(binder(&exercise.base), Some(&word))?;
            let serial = identity_serial(&exercise.base.state, &exercise.base)?;
            let serial = serial_named(serial, binder.recorded_serial()?)?;
            started(&exercise.base.state, ordinal, &exercise.base)?;
            unentered(&exercise.base.state, ordinal)?;
            Ok((ordinal, shape, (serial, loaded), binder, held))
        });
        match read {
            Ok((ordinal, shape, (serial, loaded), binder, _held)) => {
                serve(&exercise, (ordinal, (&serial, &loaded), &shape), &*binder)
            }
            Err(reason) => usage(&reason),
        }
    })
}

fn served(
    exercise: &Exercise,
    (ordinal, loaded, shape): (u64, (&str, &str), &Shape),
    launch: (&dyn Owner, bool),
) -> i32 {
    owner_held(&exercise.base, ordinal, None, |lock| {
        tenure(exercise, (ordinal, lock), loaded, shape, launch)
    })
}

pub(crate) fn owner_held<P: Into<Parted>>(
    base: &Base,
    ordinal: u64,
    step: Step<'_>,
    tenure: impl FnOnce(OwnerLock) -> P,
) -> i32 {
    let (serving, banner) = super::binding::serving();
    // SAFETY: The installing thread has exclusive access to SPDK's log callback and DPDK's log stream during callback installation.
    let held = unsafe { super::binding::HeldLog::begin() };
    let said = super::said::Deferred::begin();
    if let Some(banner) = banner {
        super::said::said(format_args!("{banner}"));
    }
    let exit = owned(base, ordinal, step, tenure);
    drop(said);
    drop(held);
    drop(serving);
    exit
}

/// `end_published` returns 0 when `ended` equals `Ended::Clean` and the clean line's publication succeeds, which
/// `state::publish` reports only where the end name holds the file it wrote behind its rename and the directory's
/// sync. Otherwise, `end_published` returns 1: a publication that failed leaves the writer of the entry unknown,
/// a failed directory sync behind the owner's own rename included.
///
/// The owner replaces and unlinks no entry at the end name that it did not publish. An entry that stands there
/// ahead of the pending line stays and the end reads 1. The failed end line, of a failed tenure and behind a
/// refused pending or clean line, is installed by `state::lodged`, a link that keeps an entry at the name: the
/// owner's pending line, which reads as status 1, and another writer's entry alike. Behind a refused clean line an
/// entry that holds the clean line's bytes stays too and confirms nothing, so a reader of the name reads status 0
/// beside the owner's exit 1. The check for an entry ahead of the pending line and that line's rename are two
/// steps, and the clean line replaces the pending line by a rename: an entry that another writer puts at the name
/// between a check and its rename is replaced, and the publication then succeeds over it.
pub(crate) fn end_published(base: &Base, ordinal: u64, ended: Ended) -> i32 {
    end_published_by(base, ordinal, ended, &mut put)
}

pub(crate) fn end_published_by(
    base: &Base,
    ordinal: u64,
    ended: Ended,
    publish: Publish<'_>,
) -> i32 {
    let (dir, name) = (&base.state, record_name("end", ordinal));
    let spare = end_record(base, ordinal, Ended::Failed);
    if ended == Ended::Failed {
        failed_lodged(dir, &name, &spare);
        return 1;
    }
    let pending = super::exercise::pending_end_record(base, ordinal);
    let tenure = (record_name("tenure", ordinal), tenure_record(base, ordinal));
    let held = match held_beside(dir, (&tenure.0, &tenure.1)) {
        Ok(held) => held,
        Err(why) => {
            told(format_args!("{why}"));
            return 1;
        }
    };
    let within = within(&held);
    // The owner has published no end line yet, so an entry at the name is another writer's.
    match std::fs::symlink_metadata(within.join(&name)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            told(format_args!("the end record: {:?}", error.kind()));
            return 1;
        }
        Ok(_) => {
            told(format_args!("{name} holds another entry, which stays"));
            return 1;
        }
    }
    if let Err(error) = publish(&within, &name, pending.as_bytes(), Put::Replacing) {
        told(format_args!("the end record: {:?}", error.kind()));
        failed_lodged(&within, &name, &spare);
        return 1;
    }
    let line = end_record(base, ordinal, Ended::Clean);
    let mut notes = Vec::new();
    let lines = (pending.as_str(), line.as_str(), Some(spare.as_str()));
    let read = confirmed(&within, &name, lines, publish, &mut notes);
    // The tenure has ended, so no driver runs behind these diagnostics.
    Deferred(notes).tell();
    i32::from(read != Held::Confirmed)
}

/// `end_caused` installs `line`, the failed end line that states the tenure's cause, as `end_published` installs
/// the failed line of a failed tenure, and returns 1.
fn end_caused(base: &Base, ordinal: u64, line: &str) -> i32 {
    failed_lodged(&base.state, &record_name("end", ordinal), line);
    1
}

/// `failed_lodged` installs the failed end line `spare` at `dir/name` by `state::lodged`, so an entry that stands
/// at the name stays as it is.
fn failed_lodged(dir: &Path, name: &str, spare: &str) {
    match state::lodged(dir, name, spare.as_bytes()) {
        Ok(true) => {}
        Ok(false) => told(format_args!("{name} holds an entry, which stays")),
        Err(error) => told(format_args!("the end record: {:?}", error.kind())),
    }
}

/// Under the lifecycle lock, `idle_with_room` repeats start's two preflight checks: no unit of the cycle is
/// active, and the state directory's entries and start's reserve stay within the scan budget. On reserve failure,
/// `idle_with_room` drops `cycle` before reporting the reason, so a stalled error stream leaves the lifecycle lock
/// free.
pub(crate) fn idle_with_room(
    cycle: std::fs::File,
    units: &mut dyn Units,
    base: &Base,
) -> Result<std::fs::File, i32> {
    idle(units, base)?;
    match reserved(&base.state, "start", START_RESERVE) {
        Ok(()) => Ok(cycle),
        Err(reason) => {
            drop(cycle);
            Err(usage(&reason))
        }
    }
}

fn idle(units: &mut dyn Units, base: &Base) -> Result<(), i32> {
    let Some(limit) = window(&mut clock_us, base.limit_s) else {
        return Err(failed("the clock"));
    };
    match units.active(&prefix(base), limit) {
        Ok(live) if live.is_empty() => Ok(()),
        Ok(live) => {
            let live = super::units::named(&live);
            Err(usage(&format!("the unit {live} is still active")))
        }
        Err(error) => Err(failed(&error)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    Unstarted,
    Own,
    Past,
    Unshown,
}

pub(crate) fn ceasing(
    unlaunched: Option<&Unlaunched>,
    shown: impl FnOnce() -> Result<bool, String>,
) -> Result<Unit, String> {
    let other = match unlaunched {
        Some(Unlaunched::Unstarted(_)) => return Ok(Unit::Unstarted),
        None => Unit::Past,
        Some(Unlaunched::Refused(_) | Unlaunched::Unknown(_)) => Unit::Unshown,
    };
    Ok(if shown()? { Unit::Own } else { other })
}

pub(crate) fn unwound(
    ceasing: Result<Unit, String>,
    (units, base, ordinal): (&mut dyn Units, &Base, u64),
    clock: &mut dyn FnMut() -> Option<u64>,
    release: impl FnOnce(u64) -> bool,
) -> Result<(), String> {
    let unit = unit_name(base, ordinal);
    let kept =
        |what: String| format!("{what}: start releases nothing while the unit {unit} may run");
    match ceasing.map_err(kept)? {
        Unit::Unstarted => {}
        Unit::Own => ceased(units, base, ordinal, clock).map_err(kept)?,
        Unit::Past => {
            let limit = window(clock, base.limit_s).ok_or_else(|| kept("the clock".to_owned()))?;
            let live = units.active(&prefix(base), limit).map_err(kept)?;
            if !clock().is_some_and(|now| now < limit) {
                return Err(kept(
                    "the units were listed at or past the limit".to_owned(),
                ));
            }
            if live.iter().any(|live| live.may_be(&unit)) {
                return Err(kept(format!(
                    "an active unit {unit} is not shown as this start's"
                )));
            }
        }
        Unit::Unshown => {
            return Err(kept(format!(
                "the unit {unit} is not shown as this start's"
            )));
        }
    }
    let limit = window(clock, base.limit_s).ok_or_else(|| kept("the clock".to_owned()))?;
    match release(limit) {
        true => Ok(()),
        false => Err(format!(
            "the release failed: start did not hand the device of the unit {unit} back"
        )),
    }
}

pub(crate) const LIFECYCLE: &str = "cell-lifecycle.lock";
pub(crate) const BUSY: &str =
    "another start, fill, check, stop or measure of this state directory runs";

/// `lifecycle` takes the state directory's start lock without waiting and fails with `WouldBlock` while another
/// holder has it. An open of the lock file that would block, as under a lease on the file, fails with
/// `ResourceBusy`. The lock file's `flock` serializes calls to [`sole`] for that lock file and expires when
/// `lifecycle` returns. The returned `File` is the state directory's and holds the lock [`sole`] places.
pub(crate) fn lifecycle(dir: &Path) -> std::io::Result<std::fs::File> {
    use std::io::ErrorKind;
    use std::os::unix::fs::OpenOptionsExt;
    let held = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(dir)?;
    let opened = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(within(&held).join(LIFECYCLE));
    let file = opened.map_err(|error| match error.kind() {
        ErrorKind::WouldBlock => ErrorKind::ResourceBusy.into(),
        _ => error,
    })?;
    if !file.metadata()?.is_file() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    file.try_lock()?;
    sole(&held)?;
    Ok(held)
}

/// `sole` places a shared open-file-description lock on the directory `held` and fails with `WouldBlock` when
/// another open file description holds one. The lock is on the directory's inode, so a holder's lock stands when
/// the lock file is removed, moved or replaced. A `flock` lock on the directory leaves the result unchanged.
fn sole(held: &std::fs::File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let mut mark = libc::flock {
        l_type: libc::F_RDLCK as libc::c_short,
        l_whence: libc::SEEK_SET as libc::c_short,
        l_start: 0,
        l_len: 1,
        l_pid: 0,
    };
    let fd = held.as_raw_fd();
    // SAFETY: `F_OFD_SETLK` reads one `flock` record, and `mark` lives through the call.
    if unsafe { libc::fcntl(fd, libc::F_OFD_SETLK, &raw const mark) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    mark.l_type = libc::F_WRLCK as libc::c_short;
    // SAFETY: `F_OFD_GETLK` reads and writes one `flock` record, and `mark` is writable through the call.
    if unsafe { libc::fcntl(fd, libc::F_OFD_GETLK, &raw mut mark) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    match libc::c_int::from(mark.l_type) {
        libc::F_UNLCK => Ok(()),
        _ => Err(std::io::ErrorKind::WouldBlock.into()),
    }
}

/// `state_opened` checks ownership and mode on the same handle it returns.
pub(crate) fn state_opened(dir: &Path, owner: u32) -> Result<std::fs::File, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let stated = |why: String| format!("{}: {why}", Reader::name("STATE"));
    let held = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
        .map_err(|error| stated(format!("{:?}", error.kind())))?;
    let meta = (held.metadata()).map_err(|error| stated(format!("{:?}", error.kind())))?;
    if !meta.is_dir() || meta.uid() != owner || meta.mode() & 0o7777 != 0o700 {
        return Err(stated(
            "a directory of mode 0700 that the command's user owns".to_owned(),
        ));
    }
    Ok(held)
}

pub(crate) fn state_held(dir: &Path, owner: u32) -> Result<std::fs::File, String> {
    let stated = |why: String| format!("{}: {why}", Reader::name("STATE"));
    let held = state_opened(dir, owner)?;
    let synced = super::measure::persisted(dir);
    synced.map_err(|error| stated(format!("{:?}", error.kind())))?;
    Ok(held)
}

/// `launch_of` makes the launch of one `start`: an identifier of 16 bytes from the kernel's random source, and the
/// device and inode of `held`, the state directory that `start` locks.
pub(crate) fn launch_of(held: &std::fs::File) -> Result<Launch, String> {
    use std::io::Read;
    let unread = |error: std::io::Error| format!("the launch identifier: {:?}", error.kind());
    let mut drawn = [0u8; 16];
    let mut source = std::fs::File::open("/dev/urandom").map_err(unread)?;
    source.read_exact(&mut drawn).map_err(unread)?;
    let meta = held.metadata().map_err(unread)?;
    Ok(Launch {
        id: super::tools::hex(&drawn),
        state: (meta.dev(), meta.ino()),
    })
}

/// `entered_state` opens the owner's state directory once, as [`state_held`] does, and returns it where it is the
/// directory of `launch`: the device and inode that the launching `start` read from the directory it locks.
///
/// # Errors
///
/// The refusal of [`state_held`], and `KESTRIKE_CELL_STATE_ID` where the directory at the path is another one.
pub(crate) fn entered_state(
    dir: &Path,
    owner: u32,
    launch: &Launch,
) -> Result<std::fs::File, String> {
    let held = state_held(dir, owner)?;
    let meta = held.metadata();
    match meta.map(|meta| (meta.dev(), meta.ino()) == launch.state) {
        Ok(true) => Ok(held),
        Ok(false) => Err(format!(
            "{}: the state directory is not the one start holds",
            Reader::name("STATE_ID")
        )),
        Err(error) => Err(format!("{}: {:?}", Reader::name("STATE"), error.kind())),
    }
}

pub(crate) fn within(held: &std::fs::File) -> std::path::PathBuf {
    use std::os::fd::AsRawFd;
    Path::new("/proc/thread-self/fd").join(held.as_raw_fd().to_string())
}

/// `pinned` spells the directory that `held` names as a state path: [`within`] closed by `.`, so the path's last
/// name is the directory itself and an open that follows no final link takes it. A command that sets its base's
/// state path to it reads and writes its records in that directory, whatever its configured path names later.
pub(crate) fn pinned(held: &std::fs::File) -> std::path::PathBuf {
    within(held).join(".")
}

pub(crate) fn held_beside(dir: &Path, (name, line): (&str, &str)) -> Result<std::fs::File, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let held = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
        .map_err(|error| format!("the state directory, held for {name}: {:?}", error.kind()))?;
    let unread = |error: std::io::Error| format!("the state directory: {name}: {:?}", error.kind());
    match state::read(&within(&held), name).map_err(unread)? {
        Some(text) if text == line => Ok(held),
        _ => Err(format!(
            "the state directory: {name} is not the owner's record"
        )),
    }
}

pub(crate) fn prelaunch<T>(
    bound: Result<T, (String, Standing)>,
    custody: impl FnOnce() -> Result<(), String>,
    release: impl FnOnce(Option<&Recorded>) -> bool,
) -> Result<T, String> {
    let why = match bound {
        Ok(bound) => {
            let Err(why) = custody() else {
                return Ok(bound);
            };
            release(None);
            why
        }
        Err((why, standing)) => {
            let _ = handed_back(standing, |wrote| Ok(release(wrote)));
            why
        }
    };
    Err(why)
}

type OpenResult = Result<Option<(Opening, String)>, String>;

pub(crate) fn opened_by(opened: OpenResult, out: &mut impl Write) -> Result<(), Option<String>> {
    match opened {
        Ok(Some((opening, line))) => match tagged(out, "OPEN", line.trim_end()) {
            Ok(()) if opening.open != Opened::Refused => Ok(()),
            Ok(()) => Err(None),
            Err(error) => Err(Some(format!("standard output: {:?}", error.kind()))),
        },
        Ok(None) => Err(Some("the unit ended with no open record".to_owned())),
        Err(error) => Err(Some(error)),
    }
}

pub(crate) fn start_command(var: Var<'_>) -> i32 {
    start_of(var, &super::holds::owning(var, &ebs))
}

pub(crate) fn start_of(var: Var<'_>, kind: Kind<'_>) -> i32 {
    let var: Var<'_> = &passed_once(var);
    let micros = |clock| clock_ticks(clock).map(|ticks| ticks / 1_000);
    let clocks = (
        clock_us(),
        micros(libc::CLOCK_BOOTTIME),
        micros(libc::CLOCK_REALTIME),
    );
    let host_time = in_host_time(Path::new("/proc")).unwrap_or(false);
    let host = Host::system();
    start_by(
        var,
        (0, (own_euid(), &host)),
        kind,
        |base| Systemd::new(base.limit_s),
        |exercise, held, manifest, units, binder, workload_sha256| {
            launched(
                var,
                held,
                binder,
                (exercise, manifest, workload_sha256),
                units,
                (clocks, host_time),
                (0, &host),
            )
        },
    )
}

#[cfg(test)]
pub(crate) fn start_as<U: Units>(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    units: impl FnOnce(&Base) -> U,
    launch: impl FnOnce(&Exercise, &Manifest, &mut U) -> i32,
) -> i32 {
    start_by(
        var,
        caller,
        &ebs,
        units,
        |exercise, _, manifest, units, _, _| launch(exercise, manifest, units),
    )
}

/// `worded` returns the workload's kind word and the SHA-256 of the one snapshot the word was read from.
pub(crate) fn worded(exercise: &Exercise) -> Result<(String, String), String> {
    let workload = admitted_workload(exercise)?;
    let (word, _, _) = exercise.kinded(&workload, None)?;
    Ok((word, sha256_of(&workload)))
}

fn admitted_manifest(exercise: &Exercise, owner: u32) -> Result<Manifest, String> {
    let (state, path) = (&exercise.base.state, &exercise.base.wc_manifest);
    let route = super::workload::routed(state, path, "WC_MANIFEST")?;
    Manifest::read(&route.named(), owner)
        .map_err(|error| format!("{}: {error}", Reader::name("WC_MANIFEST")))
}

/// `start_by` passes `launch` the state directory it opened; the exercise's state path names that directory.
/// `start_by` passes `launch` the SHA-256 of the workload snapshot whose kind word selected the binder.
pub(crate) fn start_by<U: Units>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    kind: Kind<'_>,
    units: impl FnOnce(&Base) -> U,
    launch: impl FnOnce(&Exercise, &std::fs::File, &Manifest, &mut U, &dyn Owner, &str) -> i32,
) -> i32 {
    let read = Exercise::read(var).and_then(|mut exercise| {
        ruled(&exercise.base, owner, caller)?;
        super::exercise::stoppable::<Spdk<'_, '_>>(exercise.base.limit_s)?;
        passable(&passed_env(var))?;
        let given = [
            ("WORKLOAD", exercise.workload.as_path()),
            ("WC_MANIFEST", exercise.base.wc_manifest.as_path()),
        ];
        outside_state(&exercise.base.state, &given)?;
        reserved(&exercise.base.state, "start", START_RESERVE)?;
        let (word, workload_sha256) = worded(&exercise)?;
        let manifest = admitted_manifest(&exercise, owner)?;
        // The binder is made of the held directory's spelling, so its bind, its locks and the unwind's release
        // stay in the directory this start holds, whatever its configured path names later.
        let held = state_held(&exercise.base.state, owner)?;
        exercise.base.state = pinned(&held);
        let binder = kind(binder(&exercise.base), Some(&word))?;
        passable(&binder.passed())?;
        Ok((exercise, manifest, binder, workload_sha256, held))
    });
    let (exercise, manifest, binder, workload_sha256, held) = match read {
        Ok(read) => read,
        Err(reason) => return usage(&reason),
    };
    let mut units = units(&exercise.base);
    if let Err(exit) = idle(&mut units, &exercise.base) {
        return exit;
    }
    launch(
        &exercise,
        &held,
        &manifest,
        &mut units,
        &*binder,
        &workload_sha256,
    )
}

type Clocks = (Option<u64>, Option<u64>, Option<u64>);

/// `start` requires a record from its bind to hand the volume back. When `whole` is `None`, `held_or_kept` returns
/// `false` and leaves the binding for `stop`.
pub(crate) fn held_or_kept(
    whole: Option<&Recorded>,
    hand: impl FnOnce(Option<&Recorded>) -> bool,
) -> bool {
    if whole.is_none() {
        told(format_args!(
            "start holds no record of its bind: it handed nothing back, and the binding stands for stop"
        ));
        return false;
    }
    hand(whole)
}

pub(crate) fn spelled(path: std::io::Result<std::path::PathBuf>) -> Option<String> {
    path.ok()?.into_os_string().into_string().ok()
}

/// `held` is the state directory the caller opened through [`state_held`]. `launched` takes the lifecycle lock in
/// that directory and writes the start's records there.
pub(crate) fn launched(
    var: Var<'_>,
    held: &std::fs::File,
    binder: &dyn Owner,
    (exercise, manifest, workload_sha256): (&Exercise, &Manifest, &str),
    units: &mut impl Runner,
    ((first, booted, wall), host_time): (Clocks, bool),
    (owner, host): (u32, &Host),
) -> i32 {
    let Some(first) = first else {
        return usage("the clock");
    };
    let _said = super::said::Deferred::begin();
    let base = &exercise.base;
    let Some((_, boot)) = host.instance_and_boot() else {
        return usage("the host's boot id is unreadable");
    };
    let Some(executable) = spelled(std::env::current_exe()) else {
        return failed("the test executable's path is unreadable or not UTF-8");
    };
    let launch = match launch_of(held) {
        Ok(launch) => launch,
        Err(reason) => return failed(&reason),
    };
    let launched = Base {
        state: pinned(held),
        launch: Some(launch),
        ..base.clone()
    };
    let (base, dir) = (&launched, launched.state.as_path());
    let cycle = match lifecycle(&within(held)) {
        Ok(cycle) => cycle,
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            return usage(BUSY);
        }
        Err(error) => return failed(&format!("{LIFECYCLE}: {:?}", error.kind())),
    };
    let cycle = match idle_with_room(cycle, units, base) {
        Ok(cycle) => cycle,
        Err(exit) => return exit,
    };
    #[cfg(test)]
    let replaced = std::cell::Cell::new(None);
    let probe = |lock: &OwnerLock| super::measure::device_started(base, binder, lock);
    let admission = admitted_start(base, owner, |lock| {
        let probed = probe(lock);
        #[cfg(not(test))]
        let probed = probed.and_then(|device| super::replace::unfinished(base).map(|()| device));
        #[cfg(test)]
        let probed = {
            let parks = (
                binder.case() == super::binding::PARKS,
                binder.stated_volume(),
            );
            let held = || super::binding::shard_held(&lock.0);
            super::replace::slotted(probed, (base, exercise.event), parks, &held, &replaced)
        };
        #[cfg(test)]
        let probed = super::returned::readmitted(probed, (base, exercise.event), &replaced);
        probed
    });
    #[cfg(test)]
    if let Some((exit, reason)) = replaced.take() {
        return exited(exit, &reason);
    }
    let (device, lock, ordinal) = match admission {
        Ok(admitted) => admitted,
        Err((1, reason)) => return failed(&reason),
        Err((_, reason)) => return usage(&reason),
    };
    let record = start_record(base, ordinal, &boot, (first, booted, wall), host_time);
    if let Err(error) = state::publish(dir, &record_name("start", ordinal), record.as_bytes()) {
        return failed(&format!("the start record: {:?}", error.kind()));
    }
    let Some(limit) = window(&mut clock_us, base.limit_s) else {
        return failed("the clock");
    };
    let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut clock_us, limit);
    let bound = bind_by(&device, manifest, binder, lock, clock, base, probe);
    let custody = || reused_under(carried(dir, &boot)?, device.clone()).map(drop);
    let handed = |serial: &str, whole: Option<&Recorded>| {
        window(&mut clock_us, base.limit_s).is_some_and(|limit| {
            released(binder, serial, whole, (&mut clock_us, limit), base.limit_s).0
        })
    };
    let wrote = held_to(device.step, device.bound.as_ref(), bound.as_ref().ok()).cloned();
    let release = |made: Option<&Recorded>| {
        let hand = |whole: Option<&Recorded>| handed(handed_serial(&device.serial, made), whole);
        held_or_kept(made.or(wrote.as_ref()), hand)
    };
    let admitted = match prelaunch(bound, custody, release) {
        Ok(admitted) => admitted,
        Err(reason) => {
            drop(cycle);
            return failed(&reason);
        }
    };
    let unopened = submit_bound(
        var,
        binder,
        (base, ordinal, &executable, workload_sha256),
        &admitted,
        units,
        &clock_us,
    );
    drop(cycle);
    exit_told(unopened)
}

pub(crate) fn exit_told(unopened: Result<(), Vec<String>>) -> i32 {
    let Err(reasons) = unopened else {
        return 0;
    };
    for why in reasons {
        told(format_args!("{why}"));
    }
    1
}

pub(crate) fn submit_bound(
    var: Var<'_>,
    binder: &dyn Owner,
    given: (&Base, u64, &str, &str),
    admitted: &Recorded,
    units: &mut impl Runner,
    clock: &dyn Fn() -> Option<u64>,
) -> Result<(), Vec<String>> {
    let limit_s = given.0.limit_s;
    let write_open = |opened| {
        let clock = &mut || clock();
        opened_by(opened, &mut PrintedWithin { clock, limit_s })
    };
    let release = |limit| {
        let timed: Clock<'_> = (&mut || clock(), limit);
        released(binder, admitted.serial(), Some(admitted), timed, limit_s).0
    };
    submitted(var, binder, given, units, clock, write_open, release)
}

/// `submitted` launches the owner of start `ordinal` as one unit with the kind's variables and waits for its open
/// record. The unit unsets each name that start owns or the kind reads and the launch leaves unset.
pub(crate) fn submitted(
    var: Var<'_>,
    binder: &dyn Owner,
    (base, ordinal, executable, workload_sha256): (&Base, u64, &str, &str),
    units: &mut impl Runner,
    clock: &dyn Fn() -> Option<u64>,
    write_open: impl FnOnce(OpenResult) -> Result<(), Option<String>>,
    release: impl FnOnce(u64) -> bool,
) -> Result<(), Vec<String>> {
    let dir = base.state.as_path();
    let mut env = unit_env(var, ordinal, workload_sha256);
    let image = super::tools::built()
        .map_err(|error| format!("start's own executable is unread: {:?}", error.kind()));
    env.extend(
        image
            .iter()
            .map(|image| (Reader::name(IMAGE), image.clone())),
    );
    env.extend(base.launch.iter().flat_map(Launch::passed));
    env.extend(kind_env(binder.passed()));
    if no_iommu_allowed() {
        env.push((NO_IOMMU.to_owned(), "1".to_owned()));
    }
    let mut unset: Vec<String> = Vec::new();
    for name in (owned_names().chain([Reader::name(ARM)])).chain(binder.read_names()) {
        if env.iter().all(|(set, _)| *set != name) && !unset.contains(&name) {
            unset.push(name);
        }
    }
    let unit = unit_name(base, ordinal);
    let launch = (env.as_slice(), unset.as_slice());
    let lane = (binder.case(), super::subcommands::started());
    let words = (image.map(drop))
        .and_then(|()| passable(&env))
        .and_then(|()| cased_words(&unit, base.limit_s, launch, executable, lane));
    let ran = words
        .map_err(Unlaunched::Unstarted)
        .and_then(|words| units.run(&words));
    let opened = (ran.as_ref())
        .map_err(ToString::to_string)
        .and_then(|()| units.deadline())
        .and_then(|limit| {
            let clock: Clock<'_> = (&mut || clock(), limit);
            awaited((dir, base, ordinal), workload_sha256, units, clock)
        });
    let Err(unopened) = write_open(opened) else {
        return Ok(());
    };
    // The unit's environment states the path `var` holds, where `base.state` may spell a held descriptor, and
    // the launch's two variables, which tell this start's unit from one of another launch under that path.
    let ceasing = ceasing(ran.as_ref().err(), || {
        let launch = base.launch.as_ref();
        units.shows(&unit, &Reader(var).path("STATE")?, ordinal, launch)
    });
    let unwound = unwound(ceasing, (units, base, ordinal), &mut || clock(), release);
    Err(unopened.into_iter().chain(unwound.err()).collect())
}

/// `stop_command` reads its base once and hands that base to [`stop_by`] and, through the kind, to
/// [`ebs_stop`]: the stop resolves the configured state path at that read alone.
pub(crate) fn stop_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    let base = match Reader(var).stop_base() {
        Ok(base) => base,
        Err(reason) => return usage(&reason),
    };
    let mut units = Systemd::new(base.limit_s);
    let kind: Kind<'_> = &|binder, _| ebs_stop(&base, binder);
    stop_by(&base, caller, kind, &mut units, &mut clock_us)
}

/// `ebs_stop` holds the mappings file of the binder's state directory to the identity record that stands
/// there for `base`, the base that its caller admitted. It reads through the binder's directory alone and
/// resolves no path of its own, so a state path that another entry takes behind the caller's hold changes
/// nothing that it reads.
pub(crate) fn ebs_stop(base: &Base, binder: Binder) -> Result<Box<dyn Owner>, String> {
    let recorded = super::binding::stop_serial(binder.state_dir())?;
    let held = identity_serial(binder.state_dir(), base);
    match (recorded, held) {
        (Some(recorded), Ok(held)) if recorded != held => {
            Err("the mappings file records another device than the state directory's".to_owned())
        }
        _ => Ok(Box::new(binder)),
    }
}

pub(crate) fn stop_of(var: Var<'_>, kind: Kind<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    let units = |base: &Base| Systemd::new(base.limit_s);
    stop_as(
        var,
        &super::inputs::placed,
        caller,
        kind,
        units,
        &mut clock_us,
    )
}

/// When `placed` reports `Overlap::DeviceUnread`, `stop_as` calls `stop_by` if the remaining input validation succeeds. On input validation failure, `stop_as` returns 2 before calling `units`.
pub(crate) fn stop_as<U: Units>(
    var: Var<'_>,
    placed: super::inputs::Placed<'_>,
    caller: (u32, (u32, &Host)),
    kind: Kind<'_>,
    units: impl FnOnce(&Base) -> U,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> i32 {
    let base = match Reader(var).stop_base_by(placed) {
        Ok(base) => base,
        Err(reason) => return usage(&reason),
    };
    let mut units = units(&base);
    stop_by(&base, caller, kind, &mut units, clock)
}

/// `stop_by` pins `base.state` to the directory handle it passes to `stop_run`.
pub(crate) fn stop_by(
    base: &Base,
    (owner, caller): (u32, (u32, &Host)),
    kind: Kind<'_>,
    units: &mut dyn Units,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> i32 {
    if let Err(reason) =
        caller_ruled(caller).and_then(|()| state_path_ruled(base, owner, StatePath::Recovery))
    {
        return usage(&reason);
    }
    let held = match state_opened(&base.state, owner) {
        Ok(held) => held,
        Err(reason) => return usage(&reason),
    };
    let base = &Base {
        state: pinned(&held),
        ..base.clone()
    };
    let boot = boot_id();
    let custody = (boot.as_deref(), no_iommu_allowed());
    let clock = std::cell::RefCell::new(clock);
    let mut read = || (*clock.borrow_mut())();
    let mut waited = || (*clock.borrow_mut())();
    if let Err(reason) = kind(binder(base), None) {
        return usage(&reason);
    }
    let own = || {
        let binder = kind(binder(base), None)?;
        Ok(move |serial: &str, limit: u64| {
            released(&*binder, serial, None, (&mut read, limit), base.limit_s)
        })
    };
    stop_run(base, &held, units, &mut waited, own, custody)
}

/// `stop_run` takes the lifecycle lock of `held` through [`alone`] and calls `own` under it, ahead of its first
/// listing of the units. `own` reads the standing record of the command's kind and returns that kind's release. A
/// start over the same state directory holds that lock from ahead of its bind through its unit's launch, its wait
/// for the open record and its unwind, so `own` runs either before that start takes the lock or after it frees it.
///
/// `stop_run` returns 1 where [`alone`] fails. Where `own` returns `Err`, it returns 2 ahead of its first listing of
/// the units.
pub(crate) fn stop_run<R: FnOnce(&str, u64) -> Freed>(
    base: &Base,
    held: &std::fs::File,
    units: &mut dyn Units,
    clock: &mut dyn FnMut() -> Option<u64>,
    own: impl FnOnce() -> Result<R, String>,
    (boot, no_iommu): (Option<&str>, bool),
) -> i32 {
    let _said = super::said::Deferred::begin();
    let base = &Base {
        state: pinned(held),
        ..base.clone()
    };
    let state = match held.metadata() {
        Ok(meta) => (meta.dev(), meta.ino()),
        Err(error) => {
            return failed(&format!("{}: {:?}", Reader::name("STATE"), error.kind()));
        }
    };
    let _cycle = match alone(base, clock) {
        Ok(cycle) => cycle,
        Err(error) => return failed(&error),
    };
    let release = match own() {
        Ok(release) => release,
        Err(reason) => return usage(&reason),
    };
    let exit = match identity_serial(&base.state, base) {
        Ok(serial) => {
            let stopped = stopped(base, state, units, clock, |limit| release(&serial, limit));
            stopped.unwrap_or_else(|error| failed(&error))
        }
        Err(reason) => unidentified(base, state, units, clock, &reason),
    };
    custody_exit(exit, &base.state, boot, no_iommu)
}

fn unidentified(
    base: &Base,
    state: (u64, u64),
    units: &mut dyn Units,
    clock: &mut dyn FnMut() -> Option<u64>,
    reason: &str,
) -> i32 {
    let ended = window(clock, base.limit_s)
        .ok_or_else(|| "the clock".to_owned())
        .and_then(|limit| ended(base, state, units, (&mut *clock, limit)));
    match ended {
        Ok(false) => usage(reason),
        Ok(true) => failed(&format!("{reason}: stop ended a unit and released nothing")),
        Err(error) => failed(&format!("{reason}; {error}")),
    }
}

/// `alone` returns the lifecycle lock of `base.state`. While another holder has the lock, `alone` tries again after
/// each sleep of `POLL`.
///
/// # Errors
///
/// `alone` returns an error where `window` returns `None`, where a clock reading ahead of a try or the reading
/// behind a successful take is `None` or stands at or past that window's end, or where `lifecycle` returns an error
/// other than `WouldBlock`.
pub(crate) fn alone(
    base: &Base,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Result<std::fs::File, String> {
    let limit = window(clock, base.limit_s).ok_or("the clock")?;
    let late = || {
        format!(
            "stop took no {LIFECYCLE} inside its limit and ended no unit; while a command keeps that lock, \
             each stop ends here until that command returns or is ended"
        )
    };
    loop {
        if !clock().is_some_and(|now| now < limit) {
            return Err(late());
        }
        match lifecycle(&base.state) {
            Ok(cycle) if clock().is_some_and(|now| now < limit) => return Ok(cycle),
            Ok(_) => return Err(late()),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(format!("{LIFECYCLE}: {:?}", error.kind())),
        }
        std::thread::sleep(POLL);
    }
}

/// `stopped` propagates errors from `ended` and `stop_exit`. On success, it returns `stop_exit`'s status if `release`
/// freed the device, or `1` otherwise. `stopped` calls `release(limit)` exactly when the second `window` call returns
/// `Some(limit)`, even if `ended` is `Err`. `state` is the device and inode that stop expects for `base.state`.
/// `stopped` returns an error if the device or inode of the directory admitted by `release`'s settle step differs
/// from the corresponding value in `state`.
pub(crate) fn stopped(
    base: &Base,
    state: (u64, u64),
    units: &mut dyn Units,
    clock: &mut dyn FnMut() -> Option<u64>,
    release: impl FnOnce(u64) -> Freed,
) -> Result<i32, String> {
    let ended = window(clock, base.limit_s)
        .ok_or_else(|| "the clock".to_owned())
        .and_then(|limit| ended(base, state, units, (&mut *clock, limit)));
    let (freed, held) = window(clock, base.limit_s).map_or((false, None), release);
    let exit = ended.and_then(|ended_now| stop_exit(&base.state, base, ended_now))?;
    if held.is_some_and(|held| held != state) {
        return Err(
            "state-directory: the settle step's owner lock holds another directory than stop's"
                .to_owned(),
        );
    }
    Ok(if freed { exit } else { 1 })
}

fn unended(base: &Base, last: u64) -> Result<(), String> {
    match end_status(&base.state, last, base)? {
        None => Ok(()),
        Some(status) => Err(format!(
            "the owner of start {last} has ended with status {status}"
        )),
    }
}

#[cfg(test)]
pub(crate) fn readied(base: &Base, ordinal: u64, workload_sha256: &str) -> std::io::Result<()> {
    let record = ready_record(base, ordinal, workload_sha256);
    state::publish(&base.state, &ready_name(ordinal), record.as_bytes())
}

/// `Deferred` holds diagnostics as data, in the order they arose, until the code that made them may block on the
/// error stream: `tell` prints each as one line.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Deferred(pub(crate) Vec<String>);

impl Deferred {
    pub(crate) fn tell(self) {
        for line in self.0 {
            told(format_args!("{line}"));
        }
    }
}

/// `announced` publishes the open record and the ready record beside a running driver, so it writes nothing to
/// the error stream. `Ok` is a made announcement and `Err` a refused one; each carries the diagnostics of its
/// publications and its confirmation, which the caller prints with `Deferred::tell` once the driver has stopped
/// and the device is handed back.
#[cfg(test)]
pub(crate) fn announced(
    base: &Base,
    ordinal: u64,
    record: &OpenRecord,
    workload_sha256: &str,
) -> Result<Deferred, Deferred> {
    announced_row(base, ordinal, record.json(), workload_sha256)
}

pub(crate) fn announced_row(
    base: &Base,
    ordinal: u64,
    row: serde_json::Value,
    workload_sha256: &str,
) -> Result<Deferred, Deferred> {
    let mut notes = Vec::new();
    if !open_noted(base, ordinal, row.clone(), &mut put, &mut notes) {
        return Err(Deferred(notes));
    }
    let dir = &base.state;
    let open = (record_name("open", ordinal), open_row(base, ordinal, row));
    let held = held_beside(dir, (&open.0, &open.1)).map_err(|why| Deferred(vec![why]))?;
    let within = within(&held);
    let published = (base, ordinal, workload_sha256);
    let writer: (Publish<'_>, Admission<'_>) = (&mut put, &mut || true);
    match ready_confirmed(&within, published, writer, &mut notes) {
        true => Ok(Deferred(notes)),
        false => Err(Deferred(notes)),
    }
}

/// `Admission` returns `true` while the ready record's writer may confirm its record.
pub(crate) type Admission<'a> = &'a mut dyn FnMut() -> bool;

pub(crate) const WITHDRAWN: &str =
    "the ready record's writer was withdrawn behind its pending publication";

pub(crate) const UNWRITTEN: &str =
    "the ready record's writer was withdrawn ahead of its pending publication";

/// `Withdrawn` is the payload of [`withdrawal`], so [`ready_confirmed`] tells that refusal from a failed write.
#[derive(Debug)]
struct Withdrawn;

impl std::fmt::Display for Withdrawn {
    fn fmt(&self, text: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(text, "the ready record's writer was withdrawn")
    }
}

impl std::error::Error for Withdrawn {}

/// `withdrawal` is the error a withdrawn writer's publisher returns ahead of a write.
#[cfg(test)]
pub(crate) fn withdrawal() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Interrupted, Withdrawn)
}

fn withdrew(error: &std::io::Error) -> bool {
    (error.get_ref()).is_some_and(|payload| payload.is::<Withdrawn>())
}

pub(crate) fn ready_confirmed(
    within: &Path,
    (base, ordinal, workload_sha256): (&Base, u64, &str),
    (publish, admitted): (Publish<'_>, Admission<'_>),
    notes: &mut Vec<String>,
) -> bool {
    let name = ready_name(ordinal);
    let pending = super::units::pending_ready_record(base, ordinal, workload_sha256);
    let line = ready_record(base, ordinal, workload_sha256);
    if let Err(error) = publish(within, &name, pending.as_bytes(), Put::Replacing) {
        if withdrew(&error) {
            notes.push(UNWRITTEN.to_owned());
            return false;
        }
        // A failed `publish` can leave another writer's entry at `name`.
        let claimed = |bytes: &[u8]| bytes == pending.as_bytes() || bytes == line.as_bytes();
        let limit = pending.len().max(line.len());
        let removed = state::remove_read(within, &name, limit, claimed);
        notes.push(format!("the ready record: {:?}", error.kind()));
        if let Err(kept) = removed {
            notes.push(format!("the ready record's removal: {:?}", kept.kind()));
        }
        return false;
    }
    if !admitted() {
        notes.push(WITHDRAWN.to_owned());
        return false;
    }
    let lines = (pending.as_str(), line.as_str(), None);
    let read = confirmed(within, &name, lines, publish, notes);
    match read {
        Held::Confirmed => true,
        Held::Pending | Held::Other | Held::Absent | Held::Unread(_) => false,
    }
}

pub(crate) fn tended<'s, 'a, R: super::owner::CellRig<'a>>(
    rig: &mut R,
    tenure: Option<super::owner::Tenure<'s, 'a, R::Disk>>,
    announced: bool,
    serve: impl FnOnce(&mut R, super::owner::Tenure<'s, 'a, R::Disk>) -> bool,
) -> bool {
    match (tenure, announced) {
        (Some(tenure), true) => serve(rig, tenure),
        (Some(tenure), false) => {
            let _ = super::owner::stop(rig, tenure);
            false
        }
        (None, _) => false,
    }
}

pub(crate) fn last_open(exercise: &Exercise, workload: &[u8]) -> Result<(u64, Opening), String> {
    last_open_line(exercise, workload).map(|(last, opening, _)| (last, opening))
}

/// [`last_open`] with the line of the open record that it accepted.
pub(crate) fn last_open_line(
    exercise: &Exercise,
    workload: &[u8],
) -> Result<(u64, Opening, String), String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    serial_held(dir, base)?;
    let last =
        last_start(dir).map_err(|error| format!("the state directory: {:?}", error.kind()))?;
    none_above(dir, last)?;
    started(dir, last, base)?;
    let (opening, line) = opening(dir, last, base)?.ok_or_else(|| unopened(dir, last, base))?;
    let given = (exercise.peer.is_some(), exercise.boundary.is_some());
    super::boundary::given(opening.composition, exercise.event, given)?;
    let opening = composed(dir, last, opening, base, (exercise.seed, exercise.keys))?;
    if !super::exercise::entered(dir, last, base)? {
        return Err(format!(
            "start {last} holds an open record and no tenure record"
        ));
    }
    match super::units::ready_state(dir, last, base)? {
        Some((loaded, _)) if loaded != sha256_of(workload) => Err(loaded_another(last)),
        Some((_, true)) => Ok((last, opening, line)),
        _ if opening.open != Opened::Refused => Err(format!(
            "the owner of start {last} left no ready record behind its open"
        )),
        _ => Ok((last, opening, line)),
    }
}

/// `answering` dials `dir/owner.sock` once without blocking. A nonblocking Unix socket connect can report
/// `WouldBlock` when the listener's accept queue is full, so that result counts as a listening owner.
pub(crate) fn answering(dir: &Path) -> Result<bool, String> {
    use std::os::unix::fs::FileTypeExt;
    match std::fs::symlink_metadata(dir.join(SOCKET)) {
        Ok(entry) if entry.file_type().is_socket() => {}
        Ok(_) => return Err("the owner's socket: its entry is no socket".to_owned()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("the owner's socket: {:?}", error.kind())),
    }
    match dial(&dir.join(SOCKET)) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(true),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(format!("the owner's socket: {:?}", error.kind())),
    }
}

pub(crate) fn remote(
    exercise: &Exercise,
    pattern: &Pattern,
    opening: &Opening,
) -> Result<impl Call + use<>, String> {
    let base = &exercise.base;
    let largest = (pattern.classes().iter())
        .map(|class| class.metadata.saturating_add(class.body))
        .max()
        .unwrap_or(0);
    let clock = (
        clock_us as fn() -> Option<u64>,
        Duration::from_secs(base.limit_s),
    );
    if opening.open == Opened::Refused {
        return Remote::adopt(&base.state, (&base.run, base.cycle), largest, clock);
    }
    let session = opening.session.ok_or("the open record names no session")?;
    Remote::connect(
        &base.state,
        (&base.run, base.cycle, session),
        largest,
        clock,
    )
}

/// The pattern record binds the run and cycle to a seed, key count, and SHA-256 digest of the workload bytes.
pub(crate) const PATTERN: &str = "cell-pattern";

/// The refusal of a fill of a cycle whose pattern record stands, which the cell's fill and the crash exercise's
/// fill tell. A fill writes that record behind its connection and ahead of its first act, and a row only
/// behind an acknowledgment: where the record stands, an earlier fill connected, whichever fill it was, and
/// its owner may have acknowledged an act of which that fill wrote no row.
pub(crate) const PATTERN_STANDS: &str = "the cycle's pattern record stands: an earlier fill connected, and the \
     owner may count one acknowledgment more than the ledger holds rows";

/// `patterned` returns the pattern record of `exercise` with the SHA-256 digest of `workload`, and whether that
/// record stands in the state directory.
pub(crate) fn patterned(exercise: &Exercise, workload: &[u8]) -> Result<(String, bool), String> {
    let value = serde_json::json!({
        "form": FORM,
        "run": exercise.base.run,
        "cycle": exercise.base.cycle,
        "seed": exercise.seed,
        "keys": exercise.keys,
        "workload_sha256": sha256_of(workload),
    });
    let line = format!("{value}\n");
    match state::read(&exercise.base.state, PATTERN) {
        Ok(None) => Ok((line, false)),
        Ok(Some(standing)) if standing == line => Ok((line, true)),
        Ok(Some(_)) => Err(format!(
            "{}: the cycle's pattern record names another workload, seed or key count",
            Reader::name("WORKLOAD")
        )),
        Err(error) => Err(format!("the pattern record: {:?}", error.kind())),
    }
}

pub(crate) fn fill_command(var: Var<'_>) -> i32 {
    fill_as(var, (0, (own_euid(), &Host::system())), remote)
}

pub(crate) fn fill_as<C: Call>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
) -> i32 {
    commanded(var, (owner, caller), |exercise| {
        let mut out = super::holds::Lined(exercise.base.limit_s);
        super::holds::filled(var, (&exercise, owner), connect, (&mut out, &mut clock_us))
    })
}

pub(crate) fn inputs(exercise: &Exercise) -> Vec<(&'static str, &Path)> {
    let mut inputs = vec![("WORKLOAD", exercise.workload.as_path())];
    if let Some((open, ledger)) = &exercise.peer {
        inputs.push(("PEER_OPEN", open.as_path()));
        inputs.push(("PEER_LEDGER", ledger.as_path()));
    }
    if let Some(record) = &exercise.boundary {
        inputs.push((super::boundary::BOUNDARY, record.as_path()));
    }
    inputs
}

fn beside((open, ledger): &(Opening, Ledger)) -> Peer<'_> {
    Peer {
        open,
        ledger,
        base: 1,
    }
}

fn historied(
    pattern: &Pattern,
    ledger: &Ledger,
    open: &Opening,
    event: Event,
    (peer, boundary): (Option<Peer<'_>>, Option<Boundary<'_>>),
) -> Result<(), String> {
    let case = Case {
        pattern,
        ledger,
        open,
        clean: false,
        answers: &[],
        event,
        peer,
        boundary,
    };
    case.history()
}

#[cfg(test)]
pub(crate) fn filled<C: Call>(
    exercise: &Exercise,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
) -> i32 {
    filled_to(exercise, connect, &mut Printed)
}

#[cfg(test)]
pub(crate) fn filled_to<C: Call>(
    exercise: &Exercise,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    out: &mut impl std::io::Write,
) -> i32 {
    filled_by(exercise, connect, |call, book, (_, _, session), pattern| {
        filled_line(call, book, session, pattern, out)
    })
}

pub(crate) fn filled_line<C: Call>(
    call: &mut C,
    book: &mut Book,
    session: u64,
    pattern: &Pattern,
    out: &mut impl std::io::Write,
) -> Result<(), String> {
    super::exercise::filled(call, book, session, pattern)?;
    let line = serde_json::json!({"acts": pattern.acts().len(), "session": session});
    tagged(out, "FILLED", &line.to_string()).map_err(|error| {
        format!(
            "standard output: {:?}; the fill's acts stand in the ledger",
            error.kind()
        )
    })
}

/// `acts` receives the last start's open record, its ordinal and that record's session as `(open, last, session)`.
///
/// Where the cycle's pattern record stands, `filled_by` exits 2 with [`PATTERN_STANDS`] and sends no act of the
/// pattern: at
/// its read of the record ahead of its connection, behind its refusal of a ledger that holds acts, and once
/// more under the book that it holds, which finds a record that another fill wrote behind the first look.
/// The second pattern of a returned host, for which [`super::returned::second`] hands the book, is sent over
/// the standing record.
pub(crate) fn filled_by<C: Call>(
    exercise: &Exercise,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    acts: impl FnOnce(&mut C, &mut Book, (&Opening, u64, u64), &Pattern) -> Result<(), String>,
) -> i32 {
    let read = outside_state(&exercise.base.state, &inputs(exercise)).and_then(|()| {
        reserved(&exercise.base.state, "fill", FILL_RESERVE)?;
        super::replace::unfinished(&exercise.base)?;
        let workload = exercise.snapshot()?;
        let (pattern, _) = exercise.shaped(&workload, None)?;
        let (last, opening) = last_open(exercise, &workload)?;
        clean(&exercise.base.state, last, &opening, &exercise.base)?;
        let peer = peer(exercise)?.map(|(peer, _)| peer);
        let marked = super::boundary::read(exercise)?;
        if marked.is_some_and(|record| !record.taken_over()) {
            let name = Reader::name(super::boundary::BOUNDARY);
            return Err(format!(
                "{name}: fill takes no record of a refused successor"
            ));
        }
        let peered = peer.as_ref().map(beside);
        let pattern = successor_pattern(pattern, &opening, peered)?;
        let (pattern, follows) = super::returned::second(exercise, &opening, pattern)?;
        let header = exercise.header();
        if peered.is_some() {
            let empty = Ledger {
                header,
                lines: Vec::new(),
            };
            historied(&pattern, &empty, &opening, exercise.event, (peered, None))?;
        }
        let (_, stands) = patterned(exercise, &workload)?;
        Ok((pattern, last, opening, workload, (follows, stands)))
    });
    let (pattern, last, opening, workload, (follows, stands)) = match read {
        Ok(read) => read,
        Err(reason) => return usage(&reason),
    };
    if opening.open == Opened::Refused {
        return failed("the last start's open was refused");
    }
    if let Err(why) = unended(&exercise.base, last) {
        return failed(&why);
    }
    let first = follows.is_none();
    if first && let Err(reason) = blank(&exercise.base.state, &exercise.header()) {
        return usage(&reason);
    }
    if first && stands {
        return usage(PATTERN_STANDS);
    }
    let dir = exercise.base.state.as_path();
    let filled = connect(exercise, &pattern, &opening).map_err(|error| (1, error));
    let filled = filled.and_then(|mut call| {
        let said = super::said::Deferred::begin();
        let admitted = roomed(&exercise.base, "fill", FILL_RESERVE)?;
        let held = follows.map_or_else(|| blank_book(dir, &exercise.header()), Ok);
        let written = held.map_err(|error| (1, error)).and_then(|book| {
            let (record, standing) = patterned(exercise, &workload).map_err(|error| (1, error))?;
            if standing && first {
                return Err((2, PATTERN_STANDS.to_owned()));
            }
            if !standing {
                state::publish(dir, PATTERN, record.as_bytes())
                    .map_err(|error| (1, format!("the pattern record: {:?}", error.kind())))?;
            }
            Ok(book)
        });
        drop(admitted);
        drop(said);
        let mut book = written?;
        let session = opening.session.ok_or("the open record names no session");
        session
            .map_err(str::to_owned)
            .and_then(|session| acts(&mut call, &mut book, (&opening, last, session), &pattern))
            .map_err(|error| (1, error))
    });
    match filled {
        Ok(()) => 0,
        Err((2, reason)) => usage(&reason),
        Err((_, error)) => failed(&error),
    }
}

/// `roomed` takes the state directory's lifecycle lock without waiting and counts `reserve` under it. The caller
/// holds the returned lock until it finishes adding the reserved entries.
pub(crate) fn roomed(
    base: &Base,
    command: &str,
    reserve: usize,
) -> Result<std::fs::File, (i32, String)> {
    let cycle = lifecycle(&base.state).map_err(|error| match error.kind() {
        std::io::ErrorKind::WouldBlock => (2, BUSY.to_owned()),
        kind => (1, format!("{LIFECYCLE}: {kind:?}")),
    })?;
    match reserved(&base.state, command, reserve) {
        Ok(()) => Ok(cycle),
        Err(reason) => Err((2, reason)),
    }
}

struct Sealing<R> {
    inner: R,
    bytes: u64,
    digest: sha2::Sha256,
}

impl<R: std::io::Read> std::io::Read for Sealing<R> {
    fn read(&mut self, block: &mut [u8]) -> std::io::Result<usize> {
        use sha2::Digest;
        let read = self.inner.read(block)?;
        self.digest.update(&block[..read]);
        self.bytes = self.bytes.saturating_add(read as u64);
        Ok(read)
    }
}

type Rows = std::io::BufReader<Sealing<std::fs::File>>;

fn identified(path: &Path) -> std::io::Result<(Rows, (u64, u64))> {
    use sha2::Digest;
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    if meta.len() > MAX_LEDGER {
        return Err(std::io::ErrorKind::FileTooLarge.into());
    }
    let sealing = Sealing {
        inner: file,
        bytes: 0,
        digest: sha2::Sha256::new(),
    };
    Ok((std::io::BufReader::new(sealing), (meta.dev(), meta.ino())))
}

/// The second pair gives the byte count and SHA-256 digest for the same read that produced the peer ledger.
pub(crate) type Peered = ((Opening, Ledger), (u64, String));

pub(crate) fn peer(exercise: &Exercise) -> Result<Option<Peered>, String> {
    let Some((open, ledger)) = &exercise.peer else {
        return Ok(None);
    };
    let unread = |short: &str| format!("{} is unreadable", Reader::name(short));
    let bytes = |path: &Path, short: &str, limit: usize| {
        let name = path.file_name().and_then(|name| name.to_str());
        let read =
            (path.parent().zip(name)).map(|(dir, name)| state::read_bounded(dir, name, limit));
        match read {
            Some(Ok(Some(bytes))) if bytes.len() <= limit => Ok(bytes),
            _ => Err(unread(short)),
        }
    };
    let open_bytes = bytes(open, "PEER_OPEN", state::TEXT_LIMIT)?;
    let open_text = String::from_utf8(open_bytes).map_err(|_| unread("PEER_OPEN"))?;
    let opening = Opening::parse(&open_text)
        .ok_or_else(|| format!("{}: the peer's open record", Reader::name("PEER_OPEN")))?;
    let own = exercise.header();
    let expected = Header::new(&opening.run, opening.cycle, own.seed, own.keys);
    let (mut rows, identity) = identified(ledger).map_err(|_| unread("PEER_LEDGER"))?;
    let local = std::fs::symlink_metadata(exercise.base.state.join(LEDGER));
    if local.is_ok_and(|local| (local.dev(), local.ino()) == identity) {
        let name = Reader::name("PEER_LEDGER");
        return Err(format!(
            "{name}: the peer's ledger is this cycle's own ledger"
        ));
    }
    let former = peer_rows(&mut rows, &expected)?;
    let Sealing { bytes, digest, .. } = rows.into_inner();
    let sha256 = super::tools::hex(&sha2::Digest::finalize(digest));
    Ok(Some(((opening, former), (bytes, sha256))))
}

pub(crate) fn peer_rows(rows: impl BufRead, expected: &Header) -> Result<Ledger, String> {
    let unread = || format!("{} is unreadable", Reader::name("PEER_LEDGER"));
    let named = |error: String| {
        let name = Reader::name("PEER_LEDGER");
        format!(
            "{name}: {error}; its header must name the peer open record's run and cycle and this seed and key count"
        )
    };
    let mut row = Vec::new();
    match streamed(rows, Some(expected), BOUNDS, &mut row) {
        Ok(read) => Ok(read.ledger),
        Err(Unread::Row(error)) => Err(named(error)),
        Err(Unread::Header) => Err(named(HEADER_BOUND.to_owned())),
        Err(Unread::Io(_) | Unread::Cap | Unread::Text) => Err(unread()),
    }
}

/// `Seen` holds check's boot id and whether check reads the host's `CLOCK_MONOTONIC`.
pub(crate) struct Seen {
    pub(crate) boot: Option<String>,
    pub(crate) host_time: bool,
}

pub(crate) fn check_command(var: Var<'_>) -> i32 {
    let caller = (own_euid(), &Host::system());
    check_as(
        var,
        (0, caller),
        (answering, remote),
        &mut clock_us,
        &mut Printed,
    )
}

pub(crate) fn check_as<C: Call>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    seams: (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    clock: &mut dyn FnMut() -> Option<u64>,
    out: &mut impl Write,
) -> i32 {
    check_with(var, (owner, caller), seams, clock, out, (None, None))
}

pub(crate) fn check_with<'p, C: Call>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    seams: (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    clock: &mut dyn FnMut() -> Option<u64>,
    out: &mut impl Write,
    (seam, pin): (impl Into<Seam<'p>>, Option<&mut Option<std::fs::File>>),
) -> i32 {
    commanded(var, (owner, caller), |exercise| {
        let seen = Seen {
            boot: boot_id(),
            host_time: in_host_time(Path::new("/proc")).unwrap_or(false),
        };
        let held = (owner, &seen);
        match super::holds::checked_ahead(var, &exercise) {
            Ok(None) => super::holds::plain_check(var, seams, |seams| {
                checked_held_with(exercise, owner, &seen, seams, clock, out, (seam, pin))
            }),
            Ok(Some(instant)) => {
                super::holds::held_check(var, exercise, held, seams, clock, out, instant)
            }
            Err(reason) => usage(&reason),
        }
    })
}

#[cfg(test)]
pub(crate) fn checked_held<C: Call>(
    exercise: Exercise,
    owner: u32,
    seen: &Seen,
    seams: (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    clock: &mut dyn FnMut() -> Option<u64>,
    out: &mut impl Write,
) -> i32 {
    checked_held_with(exercise, owner, seen, seams, clock, out, (None, None))
}

fn checked_held_with<'p, C: Call>(
    mut exercise: Exercise,
    owner: u32,
    seen: &Seen,
    seams: (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    clock: &mut dyn FnMut() -> Option<u64>,
    out: &mut impl Write,
    (seam, pin): (impl Into<Seam<'p>>, Option<&mut Option<std::fs::File>>),
) -> i32 {
    let configured = outside_state(&exercise.base.state, &inputs(&exercise));
    let held = match configured.and_then(|()| state_held(&exercise.base.state, owner)) {
        Ok(held) => held,
        Err(reason) => return usage(&reason),
    };
    exercise.base.state = pinned(&held);
    let exit = checked(&exercise, seen, seams, clock, out, seam);
    if let (0, Some(pin)) = (exit, pin) {
        *pin = Some(held);
    }
    exit
}

const LEDGER_TAKEN: &str = "the ledger's name was taken behind check's read of its absence";

fn unknown_creation() -> String {
    format!(
        "the creation's outcome is unknown: the entry {LEDGER} may stand in the state directory"
    )
}

#[cfg(test)]
thread_local! {
    pub(crate) static UNLEDGERED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

/// `ledgered` opens the ledger as a check that may append to it does ([`Book::open`], which mends a torn
/// tail) and holds the history to it ([`booked`]).
pub(crate) fn ledgered(
    exercise: &Exercise,
    pattern: &Pattern,
    opening: &Opening,
    peered: (Option<Peer<'_>>, Option<Boundary<'_>>),
) -> Result<(Ledger, Book, Option<String>), (i32, String)> {
    let held = Book::open(&exercise.base.state, &exercise.header());
    let held = held.map_err(|reason| (2, reason))?;
    booked(exercise, pattern, opening, peered, held, false)
}

/// `booked` holds the history of `pattern` to `held`, a check's one read of the ledger: the ledger with the
/// book that holds its lock, or `None` where that read found no ledger. It judges over that book and opens
/// the ledger's name no second time. Where the read found none it makes the ledger with no row, and a name
/// that an entry took behind that read ends the check with [`LEDGER_TAKEN`] and status 2.
///
/// For `actless`, a check that judges a cycle that sent no act, it confirms that no pattern record stands
/// ([`unpatterned`]), and ends the check with status 2 where one stands or does not read. Over a ledger
/// that stood it confirms under that ledger's book. Where it makes the ledger it confirms under the
/// lifecycle lock it holds for the creation, ahead of the link of the ledger's name: a `fill` publishes its
/// pattern record under that lock and its book, so none is published between the confirmation and this
/// check's hold of the new book, and a check that ends with 2 here has made no ledger.
fn booked(
    exercise: &Exercise,
    pattern: &Pattern,
    opening: &Opening,
    peered: (Option<Peer<'_>>, Option<Boundary<'_>>),
    held: Option<(Ledger, Book)>,
    actless: bool,
) -> Result<(Ledger, Book, Option<String>), (i32, String)> {
    let (dir, header) = (exercise.base.state.as_path(), exercise.header());
    let refused = |reason: String| (2, reason);
    #[cfg(test)]
    if let (None, Some(between)) = (&held, UNLEDGERED.take()) {
        between();
    }
    let empty = Ledger {
        header: header.clone(),
        lines: Vec::new(),
    };
    let lines = held.as_ref().map_or(&empty, |(ledger, _)| ledger);
    // The empty-ledger retry distinguishes an input error (`usage`) from a ledger-dependent cycle failure
    // (`failed`).
    let strayed = match historied(pattern, lines, opening, exercise.event, peered) {
        Ok(()) => None,
        Err(why) => {
            let apart = peered.1.map(|boundary| boundary.unmarked_where_held(lines));
            historied(pattern, &empty, opening, exercise.event, (peered.0, apart))
                .map_err(refused)?;
            Some(why)
        }
    };
    let confirmed = || match actless {
        true => unpatterned(dir).map_err(refused),
        false => Ok(()),
    };
    let (ledger, book) = match held {
        Some(held) => {
            confirmed()?;
            held
        }
        None => {
            let admitted = roomed(&exercise.base, "check", CHECK_RESERVE)?;
            let created = match std::fs::symlink_metadata(dir.join(LEDGER)) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    confirmed().and_then(|()| {
                        Book::created(dir, &header).map_err(|(link, reason)| match link {
                            Link::Ahead => (2, reason),
                            Link::Behind => (1, format!("{reason}; {}", unknown_creation())),
                        })
                    })
                }
                Err(error) => Err((1, format!("the ledger: {:?}", error.kind()))),
                Ok(_) => Err((2, LEDGER_TAKEN.to_owned())),
            };
            drop(admitted);
            (empty, created?)
        }
    };
    Ok((ledger, book, strayed))
}

/// `formless` is `Ok` where the directory lists no record of a takeover's cycle: no `cell-takeover.<start>`, which a gated
/// owner that enters a start under a takeover's form leaves, and no pending, fence, overwrite, readback or late record of
/// that owner's recording disk ([`DISK`]). A disk's record with no form record beside it is of a takeover's cycle that lost
/// its form's record, since only a tenure that was given a form leaves one. The crash exercise's check judges such a
/// cycle. A record counts by its name, whatever it holds, also above the last start. One listing of a kind answers for
/// every start, whose ordinals can lie far apart.
///
/// # Errors
///
/// `formless` names the record of the first kind that stands, by its lowest start, and that check. It returns the words of
/// [`ordinals`]' error: the listing's failure, an entry at such a name that is no regular file, and a name under the
/// prefix with no ordinal.
pub(crate) fn formless(dir: &Path) -> Result<(), String> {
    for kind in ["takeover"].into_iter().chain(DISK) {
        let starts = ordinals(dir, kind);
        let starts = starts.map_err(|error| format!("the {kind} records: {error}"))?;
        if let Some(start) = starts.into_iter().min() {
            return Err(format!(
                "{} stands: the crash exercise's check judges the cycle of a takeover",
                record_name(kind, start)
            ));
        }
    }
    Ok(())
}

const CHECK_FORM: u64 = 1;

/// The refusal of a warm or cold open of the start `last` with no pattern record.
fn patternless(last: u64) -> String {
    format!("the owner of start {last} opened and no pattern record stands")
}

/// `unsent` is whether a check judges the warm or cold open of the start `last`, where no pattern record
/// stands and no takeover boundary inherits a former owner's ledger, as the open of a cycle that sent no act:
/// by its pattern with no act ([`Pattern::unsent`]). It does where two readings hold. The check runs under no
/// event, whose rules would read a generation from a ledger's rows. And `held`, the caller's witness, reads
/// that the cycle's first tenure was held ahead of its open, so that the judged open is the cycle's first
/// ([`Unfilled`]). Behind them the check reads the end record of `last`, then the ledger, once, for a row
/// ([`rowless`]), and confirms that no pattern record stands ([`unpatterned`]), under the ledger's lock or,
/// where it found no ledger, under the lifecycle lock ahead of the ledger it makes ([`booked`]). The
/// exercise's steps send no `fill` behind that open, and these readings do not show that none was sent: a
/// `fill` sent there against the steps is told by the pattern record it publishes under the ledger's lock
/// ahead of its first act, by a row of the ledger, or by a hit, which rule 1 fails for any key under the
/// pattern with no act.
///
/// # Errors
///
/// The refusal of an open with no pattern record ([`patternless`]), for a cycle under an event and for one
/// with no witness or whose witness reads false.
fn unsent(exercise: &Exercise, last: u64, held: Option<Unfilled<'_>>) -> Result<(), String> {
    match exercise.event == Event::Plain && held.is_some_and(|held| held(exercise, last)) {
        true => Ok(()),
        false => Err(patternless(last)),
    }
}

const UNTERMINATED: &str = "the ledger ends in an unterminated row, and no pattern record stands";

/// `rowless` is the one read of the ledger by a check that judges a cycle that sent no act ([`unsent`]),
/// under the ledger's lock and with no write ([`Book::whole`]): the ledger with its header alone and the book
/// that holds its lock, or `None` where no ledger stands. [`booked`] judges over what it gives. [`Book::open`]
/// cuts an unterminated tail and writes the last whole row again; this read leaves the file's bytes and its
/// time of change as they stand, so a check that ends behind it leaves the ledger as it stood. The book it
/// gives takes no append, and the check of such a cycle makes none: it refills only a key whose last row is
/// a fill, and the ledger holds no row.
///
/// # Errors
///
/// Each with status 2: the refusal of an open with no pattern record ([`patternless`]) for a ledger that
/// holds a row; [`UNTERMINATED`] for one that holds bytes with no line feed behind its last whole row; and the
/// refusals of [`Book::whole`], for a ledger that another command holds, for one that does not read or whose
/// rows the reader refuses, and for an entry at the ledger's name that is no regular file.
fn rowless(exercise: &Exercise, last: u64) -> Result<Option<(Ledger, Book)>, (i32, String)> {
    let held = Book::whole(&exercise.base.state, &exercise.header());
    let held = held.map_err(|reason| match reason.as_str() {
        UNENDED => (2, UNTERMINATED.to_owned()),
        _ => (2, reason),
    })?;
    match &held {
        Some((ledger, _)) if !ledger.lines.is_empty() => Err((2, patternless(last))),
        _ => Ok(held),
    }
}

const PATTERN_PUBLISHED: &str =
    "the pattern record was published behind check's read of its absence";

/// `unpatterned` confirms that no pattern record stands in `dir`, for a check that judges a cycle that sent
/// no act ([`unsent`]) and holds the ledger's lock, or the lifecycle lock where it is about to make the
/// ledger. A `fill` publishes the pattern record under the lifecycle lock and the book it holds, ahead of
/// its first act, so none publishes one while the check holds either, and a `fill` that
/// came between the check's first read of the record and its hold has published it by now.
///
/// # Errors
///
/// [`PATTERN_PUBLISHED`] where a record stands, and the kind of the read's error where it does not read.
fn unpatterned(dir: &Path) -> Result<(), String> {
    match state::read(dir, PATTERN) {
        Ok(None) => Ok(()),
        Ok(Some(_)) => Err(PATTERN_PUBLISHED.to_owned()),
        Err(error) => Err(format!("the pattern record: {:?}", error.kind())),
    }
}

const UNREPLACED: &str = "no reconciler and no provider runs on the cell, so nothing on the cell could start a \
                          replacement; the crate's case over the loss decision is the evidence that a host loss \
                          starts none";

pub(crate) fn check_report(
    exercise: &Exercise,
    ordinal: u64,
    result: &serde_json::Value,
    missed_fills: u64,
) -> String {
    let mut value = serde_json::json!({
        "form": CHECK_FORM,
        "run": exercise.base.run,
        "cycle": exercise.base.cycle,
        "ordinal": ordinal,
        "arm": exercise.arm.word(),
        "result": result,
        "missed_fills": missed_fills,
    });
    if exercise.event == Event::Cut {
        value["replacement"] = UNREPLACED.into();
    }
    format!("{value}\n")
}

/// `checked` judges the last start of the exercise's state directory and prints `RESULT` and `CLOCK`.
///
/// Where its judgment ends it publishes the report `cell-check.<ordinal>` once, ahead of `RESULT`. With no
/// `publisher` it writes the report under that name in the state directory. A caller whose own rules judge the
/// cycle further hands a `publisher`: `checked` then writes no entry under that name and hands the publisher
/// the state directory, the record's name and the same bytes at that place, as a replacing write, so the caller
/// holds the one copy of this check's report and decides what stands under the final name. `RESULT` and `CLOCK`
/// go to `out` behind the publication's answer, so such a caller holds `out` back until its own judgment ends.
/// A publication that fails, the check's own or the publisher's, exits 1 with the refusal `the check report:`
/// and no `RESULT`. A publisher serves the one call it is handed to.
///
/// With no `publisher` it refuses the cycle of a takeover ([`formless`]) with exit 2, ahead of the ledger, the
/// connection and the report: this check knows no rule of a takeover, and its report would take the place of the
/// crash exercise's.
///
/// Behind a warm or cold open with no pattern record it exits 2, but for two cycles: one whose takeover boundary
/// inherits a former owner's ledger, and one whose first tenure its caller's witness reads as held ahead of its
/// open, over a ledger with no row, which it judges by the pattern with no act ([`unsent`]). For that cycle it
/// reads the end record of the judged start ahead of the ledger, reads the ledger once,
/// under its lock and with no write ([`rowless`]), judges over the book of that read, and confirms that no
/// pattern record stands ([`unpatterned`]): under that lock, or under the lifecycle lock ahead of the ledger
/// it makes where it found none, so that its exit of 2 there has added no ledger ([`booked`]).
///
/// The check holds the ledger's lock from its read of the ledger to its return, so its own publication runs
/// under that lock. A caller that publishes a report behind the check's return hands a [`Seam::keeping`] and
/// takes the lock over with the ledger, so that its publication runs under the same hold.
pub(crate) fn checked<'p, C: Call>(
    exercise: &Exercise,
    seen: &Seen,
    (listening, connect): (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    clock: &mut dyn FnMut() -> Option<u64>,
    out: &mut impl Write,
    publisher: impl Into<Seam<'p>>,
) -> i32 {
    let _said = super::said::Deferred::begin();
    let Seam {
        publisher,
        kept,
        marked: stated,
        unfilled,
    } = publisher.into();
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let taken = outside_state(&base.state, &inputs(exercise)).and_then(|()| {
        reserved(&base.state, "check", CHECK_RESERVE)?;
        super::replace::unfinished(base)?;
        let workload = exercise.snapshot()?;
        let (pattern, _) = exercise.shaped(&workload, None)?;
        let (last, opening) = last_open(exercise, &workload)?;
        if publisher.is_none() {
            formless(dir)?;
        }
        let start = started(dir, last, base)?;
        let clean = clean(dir, last, &opening, base)?;
        let (_, stands) = patterned(exercise, &workload)?;
        let (peer, pair) = peer(exercise)?.unzip();
        let marked = super::boundary::read(exercise)?;
        // With a takeover boundary, `check` judges a successor by the peer's ledger before the successor's own fill writes a pattern record.
        let inherits = marked.as_ref().is_some_and(|record| record.taken_over());
        // A cycle with no pattern record behind a warm or cold open, beside no inherited ledger, is judged by
        // the pattern with no act, or refused.
        let actless = !(stands || opening.open == Opened::Refused || inherits);
        let pattern = match actless {
            true => unsent(exercise, last, unfilled).map(|()| pattern.unsent())?,
            false => pattern,
        };
        let pattern = successor_pattern(pattern, &opening, peer.as_ref().map(beside))?;
        let (pattern, changed) = super::returned::patterned(exercise, pattern)?;
        let returned = super::returned::recorded(exercise, last, &opening, changed.as_ref());
        let opening = super::returned::tenured(exercise, opening, changed.as_ref());
        Ok((
            pattern,
            opening,
            start,
            clean,
            (peer, pair, marked),
            (last, actless),
            returned,
        ))
    });
    let (pattern, opening, start, clean, (peer, pair, marked), (last, actless), returned) =
        match taken {
            Ok(taken) => taken,
            Err(reason) => return usage(&reason),
        };
    let former = peer.as_ref().map(|(_, ledger)| ledger).zip(pair.as_ref());
    let judged = (last, &opening);
    let boundary = marked
        .as_ref()
        .map(|record| super::boundary::boundary(record, base, judged, former));
    let boundary = match boundary.transpose() {
        Ok(boundary) => boundary,
        Err(reason) => return usage(&reason),
    };
    match (opening.open, super::exercise::ending(dir, last, base)) {
        (_, Err(error)) => return failed(&error),
        (Opened::Refused, Ok(Some((_, true)))) => return failed(&beside_refused(last)),
        (Opened::Warm | Opened::Cold, Ok(Some((status, _)))) => {
            return failed(&format!(
                "the owner of start {last} has ended with status {status}"
            ));
        }
        (Opened::Refused, Ok(Some((_, false)))) | (_, Ok(None)) => {}
    }
    let peered = peer.as_ref().map(beside);
    let changed = match super::replace::recorded(exercise, last, &opening) {
        Ok(changed) => changed,
        Err(reason) => return usage(&reason),
    };
    // The book of the one read takes no append, and this judgment makes none over it: a ledger with no row
    // leaves no key whose last line is a fill, and a check refills no other key.
    let read = match actless {
        true => rowless(exercise, last)
            .and_then(|held| booked(exercise, &pattern, &opening, (peered, boundary), held, true)),
        false => ledgered(exercise, &pattern, &opening, (peered, boundary)),
    };
    let (ledger, mut book, strayed) = match read {
        Ok(read) => read,
        Err((2, reason)) => return usage(&reason),
        Err((_, reason)) => return failed(&reason),
    };
    if let Some(why) = strayed {
        return failed(&why);
    }
    if let Err(reason) = super::replace::witnessed(exercise, last, &pattern, &ledger) {
        return usage(&reason);
    }
    let start_us = start_reading(&start, seen.boot.as_deref(), seen.host_time);
    let scene = Scene {
        pattern: &pattern,
        open: &opening,
        clean,
        event: exercise.event,
        peer: peered,
        start_us,
    };
    let mut call = match opening.open {
        Opened::Refused => match listening(&exercise.base.state) {
            Ok(false) => None,
            Ok(true) => match connect(exercise, &pattern, &opening) {
                Ok(call) => Some(call),
                Err(error) => return failed(&error),
            },
            Err(error) => return failed(&error),
        },
        Opened::Warm | Opened::Cold => match connect(exercise, &pattern, &opening) {
            Ok(call) => Some(call),
            Err(error) => return failed(&error),
        },
    };
    let call = call.as_mut().map(|call| call as &mut dyn Call);
    let read = kept.is_some().then(|| ledger.clone());
    let held = (ledger, &mut book);
    match super::exercise::judged_under(&scene, boundary, held, call, clock, exercise.arm) {
        Ok((result, unanswered, invalidated)) => {
            let result = super::returned::ruled(result, returned);
            let result = super::replace::ruled(result, changed);
            let report = check_report(exercise, last, &result, unanswered);
            let published = match publisher {
                Some(publish) => {
                    let name = record_name("check", last);
                    publish(dir, &name, report.as_bytes(), Put::Replacing)
                }
                None => state::publish(dir, &record_name("check", last), report.as_bytes()),
            };
            if let Err(error) = published {
                return failed(&format!("the check report: {:?}", error.kind()));
            }
            let clock = serde_json::json!({
                "source": if start_us.is_some() { "monotonic" } else { "none" },
                "boot_id": seen.boot,
                "start_boot_id": start.boot_id,
            });
            let written = tagged(out, "RESULT", &result.to_string())
                .and_then(|()| tagged(out, "CLOCK", &clock.to_string()))
                .and_then(|()| super::boundary::answered(out, &invalidated));
            match written {
                Ok(()) => {
                    if let (Some(kept), Some(read)) = (kept, read) {
                        *kept = Some((read, book));
                    }
                    if let Some(stated) = stated {
                        *stated = marked;
                    }
                    0
                }
                Err(error) => failed(&format!("standard output: {:?}", error.kind())),
            }
        }
        Err(error) => failed(&error),
    }
}

/// If `limits_as_errors` or `children_awaited` fails to set its signal disposition, `run` exits with the usage status. Otherwise, `run` passes `command` a lookup for process environment variables and exits with the status `command` returns.
pub(crate) fn run(command: fn(Var<'_>) -> i32) -> ! {
    super::said::entered();
    let status = match limits_as_errors().and_then(|()| children_awaited()) {
        Ok(()) => command(&|name| std::env::var_os(name)),
        Err(reason) => usage(&reason),
    };
    std::process::exit(status)
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that start bound and the KESTRIKE_CELL_* variables of the usage text; start runs it as a unit"]
pub(super) fn owner() {
    run(owner_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that is bound or bindable and the KESTRIKE_CELL_* variables of the usage text"]
fn start() {
    run(start_command);
}

#[test]
#[ignore = "needs a cell: root, a bound or bindable EBS volume and the KESTRIKE_CELL_* variables of the usage text"]
fn stop() {
    run(stop_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume, local NVMe disk or st1 volume that start bound, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn fill() {
    run(fill_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume, local NVMe disk or st1 volume that start bound, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn check() {
    run(check_command);
}
